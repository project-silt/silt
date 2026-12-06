"""Execute candidates on three independent private SDK databases before starting an SCP slot."""

from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import shutil
import subprocess
import time


class PrivateObservers:
    def __init__(self, run, work, args, cleanup, rpc_program, call, wait):
        self.call = call
        self.rpc_program = rpc_program
        self.nodes = []
        self.socket_volumes = {}
        self.records = []
        self.pending = None
        source = Path("node/chains/silt-sdk-testnet/paritydb/full")
        self.authors = {}
        self.recovery = None
        self.follower = None
        self.wait = wait
        for i in range(4 if args.distributed_production or getattr(args, "autonomous", False) else 3):
            name = f"{run}-verify-v{i}"
            volume = name + "-proposal"
            if i < 3 or getattr(args, "autonomous", False):
                self.socket_volumes[f"v{i}"] = volume
            call(["docker", "volume", "create", volume])
            cleanup.callback(self.release_socket_volume, volume)
            directory = work / f"verify-v{i}"
            if getattr(args, "resume_grades", False):
                if not (directory / source).is_dir() or any(
                    (directory / f).read_bytes() != (work / f).read_bytes() for f in ("raw.json", "anchor.json")
                ):
                    raise ValueError("missing or different retained SDK checkpoint")
            else:
                directory.mkdir(mode=0o700)
                # Copy a closed public-state database. Generate a fresh p2p identity on
                # first startup in each namespace, with no validator or account signer.
                shutil.copytree(work / source, directory / source)
                for filename in ("raw.json", "anchor.json"):
                    shutil.copyfile(work / filename, directory / filename)
            call(
                [
                    "docker",
                    "run",
                    "-d",
                    "--rm",
                    "--network",
                    "none",
                    "--name",
                    name,
                    "-v",
                    f"{volume}:/ipc",
                    "-v",
                    f"{Path(__file__).with_name('proposal_relay.py')}:/proposal_relay.py:ro",
                    *([v for file in ("operator_storage.py","archive_block.py") for v in ("-v",f"{Path(__file__).with_name(file)}:/{file}:ro")] if getattr(args,"autonomous",False) else []),
                    "--mount",
                    f"type=bind,src={directory},dst=/verify",
                    "--mount",
                    f"type=bind,src={args.bin.resolve()},dst=/testbin,readonly",
                    "--entrypoint",
                    "/testbin/silt-sdk-node",
                    args.image,
                    "--base-path",
                    "/verify/node",
                    "--chain",
                    "/verify/raw.json",
                    "--private-scp-anchor",
                    "/verify/anchor.json",
                    "--database",
                    "paritydb",
                    "--state-pruning",
                    "archive",
                    "--blocks-pruning",
                    "archive",
                    "--no-telemetry",
                    "--no-mdns",
                    "--no-prometheus",
                    "--rpc-port",
                    "9944",
                    "--port",
                    "30333",
                ]
            )
            cleanup.callback(
                subprocess.run,
                ["docker", "stop", "-t", "1", name],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            if getattr(args, "keep_work", None) or getattr(args, "resume_grades", False):
                from retained_logs import capture_container
                cleanup.callback(capture_container, work, name)
            self.nodes.append(name)
            call(
                [
                    "docker",
                    "exec",
                    "-d",
                    name,
                    "python3",
                    "-B",
                    "/proposal_relay.py",
                    "/ipc/verifier.sock",
                    *(["--operator"] if getattr(args, "autonomous", False) else []),
                ]
            )
        for name in self.nodes:
            wait(lambda: self.rpc(name, "system_health"), f"{name} started")
        if args.distributed_production:
            self.follower = self.nodes.pop()
            call(["docker","pause",self.follower])

    def propose(self, parent, inherent, transactions):
        height = int(self.rpc(self.nodes[0],"chain_getHeader",parent)["number"],16) + 1
        node = self.nodes[(height - 400001) % len(self.nodes)]
        pool = self.rpc(node,"author_pendingExtrinsics")
        for tx in transactions:
            if tx not in pool:
                self.rpc(node,"author_submitExtrinsic",tx)
        candidate = self.wait(lambda: self.rpc(node,"silt_privateScpCandidate",parent,inherent), "local producer slot", 20)
        self.authors[height] = node
        return candidate

    def catch_up(self, height):
        # Obtain bodies and quorum certificates from the producing side's archived RPC.
        # The returning SDK verifies them on its own original database.
        from archive_block import encode_block
        if self.recovery is None:
            if height < 400004:
                return
            self.call(["docker","unpause",self.follower])
            old = self.rpc(self.follower,"chain_getHeader")
            self.recovery = {"initialBest":int(old["number"],16), "resumedAt":height, "replayed":[]}
        start = (self.recovery["replayed"][-1]["height"] if self.recovery["replayed"] else 400000) + 1
        for h in range(start,height+1):
            source = self.nodes[h % len(self.nodes)]
            block_hash = self.rpc(source,"chain_getBlockHash",h)
            archived = self.rpc(source,"chain_getBlock",block_hash)
            def as_bytes(value):
                return bytes.fromhex(value.removeprefix("0x")) if isinstance(value,str) else bytes(value)
            certificates = [data for engine,data in archived["justifications"] if as_bytes(engine) == b"SSCP"]
            if len(certificates) != 1:
                raise ValueError("archive needs exactly one SCP certificate")
            cert = certificates[0]
            imported = self.rpc(self.follower,"silt_privateScpImport",encode_block(archived["block"]),
                                cert if isinstance(cert,str) else "0x"+bytes(cert).hex())
            if imported != block_hash or self.rpc(self.follower,"chain_getFinalizedHead") != block_hash:
                raise ValueError("returning SDK did not reach the certified block")
            self.recovery["replayed"].append(dict(height=h,hash=block_hash,source=source))


    @staticmethod
    def release_socket_volume(volume):
        # Docker may still be removing an --rm container after stop returns.
        for _ in range(40):
            removed = subprocess.run(
                ["docker", "volume", "rm", volume], capture_output=True
            )
            if removed.returncode == 0 or b"no such volume" in removed.stderr.lower():
                return
            if b"in use" not in removed.stderr:
                break
            time.sleep(0.25)
        raise RuntimeError(f"could not release private SDK socket volume {volume}")

    def rpc(self, node, method, *params):
        output = self.call(
            ["docker", "exec", "-i", node, "python3", "-c", self.rpc_program, method],
            input=json.dumps(params),
        )
        reply = json.loads(output)
        if "error" in reply:
            raise RuntimeError(f"{node}: {reply['error']}")
        return reply["result"]

    def everywhere(self, method, *params):
        with ThreadPoolExecutor(max_workers=len(self.nodes)) as pool:
            return list(pool.map(lambda n: self.rpc(n, method, *params), self.nodes))

    def validate(self, height, block, expected):
        if self.pending:
            raise RuntimeError("unsettled previous candidate")
        hashes = self.everywhere("silt_privateScpValidateCandidate", block)
        if hashes != [expected] * len(self.nodes):
            raise ValueError("independent executives disagree on the candidate")
        self.pending = {
            "height": height,
            "candidate": expected,
            "executedBeforeBallots": hashes,
        }

    def commit(self, block, cert, expected):
        if not self.pending or self.pending["candidate"] != expected:
            raise ValueError(
                "certificate was not validated by the independent executives"
            )
        hashes = self.everywhere("silt_privateScpImport", block, cert)
        finalized = self.everywhere("chain_getFinalizedHead")
        if hashes != finalized or finalized != [expected] * len(self.nodes):
            raise ValueError(
                "private observers failed to import the same finalized block"
            )
        self.pending["finalizedAfterCertificate"] = finalized
        if self.follower:
            self.pending["authoredBy"] = self.authors[self.pending["height"]]
            self.catch_up(self.pending["height"])
        self.records.append(self.pending)
        self.pending = None
