"""Mine the exact last block and import quorum-certified successors on an isolated SDK node."""

import argparse
import base64
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import time
from archive_block import encode_block as encode_block  # historical import for local replay tools
from roster_commitment import commitment, opening

ROOT = Path(__file__).resolve().parents[3]
RPC = """import json,sys,urllib.request
method=sys.argv[1]; d=json.dumps({'jsonrpc':'2.0','id':1,'method':method,'params':json.load(sys.stdin)}).encode()
r=urllib.request.urlopen(urllib.request.Request('http://127.0.0.1:9944/',d,{'Content-Type':'application/json'}),timeout=30)
print(r.read().decode())
"""


def call(args, **kwargs):
    result = subprocess.run(
        list(map(str, args)), capture_output=True, text=True, **kwargs
    )
    if result.returncode:
        raise RuntimeError(
            f"{args[:3]} exited {result.returncode}: {result.stderr[-700:]} {result.stdout[-300:]}"
        )
    return result.stdout.strip()


def save(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n")


def wait(check, name, timeout=40):
    end = time.monotonic() + timeout
    last = None
    while time.monotonic() < end:
        try:
            last = check()
            if last:
                return last
        except (ValueError, RuntimeError) as exc:
            last = exc
        time.sleep(0.25)
    raise RuntimeError(f"timeout waiting for {name}: {last}")


def private_run(args, work):
    out = args.output.resolve()
    out.mkdir(mode=0o700, exist_ok=False, parents=True)
    node = "silt-scp-sdk-" + secrets.token_hex(5)

    observers = None

    def inside(*cmd, input=None):
        return call(["docker", "exec", "-i", node, *cmd], input=input)

    def rpc(method, *params, reject=False):
        if method == "silt_privateScpCandidate" and args.distributed_production and observers is not None and not reject:
            return observers.propose(*params, rpc("author_pendingExtrinsics"))
        answer = json.loads(
            inside("python3", "-c", RPC, method, input=json.dumps(params))
        )
        if method == "silt_privateScpCandidate" and not reject:
            deadline = time.monotonic() + 8
            while (
                answer.get("error", {}).get("message") == "waiting for next SCP slot"
                and time.monotonic() < deadline
            ):
                time.sleep(0.2)
                answer = json.loads(
                    inside("python3", "-c", RPC, method, input=json.dumps(params))
                )
        if reject:
            if "error" not in answer:
                raise AssertionError(f"accepted unexpected {method}")
            return answer["error"]["message"]
        if "error" in answer:
            raise RuntimeError(json.dumps(answer["error"]))
        result = answer["result"]
        if method == "silt_privateScpImport" and observers is not None:
            observers.commit(params[0], params[1], result)
        return result

    def fixture(*cmd):
        return json.loads(inside("/testbin/seed_private_scp_fixture", *cmd))

    def start(*extra):
        cmd = [
            "/testbin/silt-sdk-node",
            "--base-path",
            "/lab/node",
            "--chain",
            "/lab/raw.json",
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
            *extra,
        ]
        launch = 'import os,sys; f=open("/lab/service.log","ab",buffering=0); os.dup2(f.fileno(),1);os.dup2(f.fileno(),2);open("/lab/service.pid","w").write(str(os.getpid()));os.execv(sys.argv[1],sys.argv[1:])'
        call(["docker", "exec", "-d", node, "python3", "-c", launch, *cmd])
        wait(lambda: rpc("system_health"), "private service RPC")

    def stop():
        inside(
            "python3",
            "-c",
            'import os,signal,time; p=int(open("/lab/service.pid").read());os.kill(p,signal.SIGINT); t=time.monotonic()+20\nwhile os.path.exists(f"/proc/{p}/cmdline") and open(f"/proc/{p}/cmdline","rb").read() and time.monotonic()<t:time.sleep(.1)\nassert time.monotonic()<t',
        )

    private_seed = work / "wallet.seed"
    private_seed.write_bytes(os.urandom(32))
    private_seed.chmod(0o600)
    signer_seed = work / "founder.seed"
    signer_pk = json.loads(call([args.signer, "-handoff-new-seed", signer_seed]))[
        "publicKey"
    ]
    if args.bonded_sdk_host or args.unattended_founder_engine:
        private_seed.write_bytes(bytes.fromhex(signer_seed.read_text().strip()))
    authority = {"threshold": 1, "publicKeys": {"founder": signer_pk}}
    rosters = {}
    if args.mesh_binary:
        outgoing = authority
        rotations = [(400002,4,3)]
        if args.repeat_rotations:
            rotations.extend([(400003,3,2),(400004,4,3)])
        for height, count, threshold in rotations:
            seeds = work / f"mesh-seeds-{height}"
            seeds.mkdir(mode=0o700)
            keys = {}
            for i in range(count):
                name = f"v{i}"
                keys[name] = json.loads(call([args.signer, "-handoff-new-seed", seeds / name]))["publicKey"]
            generation = {"startHeight":height,"threshold":threshold,"publicKeys":keys}
            outgoing["successor"] = generation
            outgoing = generation
            rosters[height] = (seeds, ["v3"] if count == 4 else [])
    if args.autonomous or args.paged_attendance:
        authority = {k: v for k, v in authority["successor"].items() if k != "startHeight"}
    cleanup = ExitStack()
    mesh = None
    generations = []
    prior = []

    def certify(anchor_file, height, parent, value, header=None, block=None):
        nonlocal mesh
        if observers is not None:
            if block is None:
                raise ValueError("independent validation requires the whole block")
            observers.validate(height, block, value)
        if (
            block is not None
            and rpc("silt_privateScpValidateCandidate", block) != value
        ):
            raise RuntimeError("private validator did not reproduce the candidate")
        header64 = (
            base64.b64encode(bytes.fromhex(header[2:])).decode() if header else None
        )
        if args.mesh_binary and not header64:
            raise ValueError("scheduled quorum requires the SCALE header")
        if args.mesh_binary and height >= authority["successor"]["startHeight"]:
            cert = mesh.certify(height, parent[2:], value[2:], header=header64, block=block)
            if args.repeat_rotations:
                prior.append({"header":header64,"certificate":cert})
            return cert

        go = subprocess.Popen(
            [
                args.signer,
                "-handoff-config",
                anchor_file,
                "-handoff-id",
                "founder",
                "-handoff-seed",
                signer_seed,
                "-handoff-state",
                work / "founder-state.json",
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        try:
            assert json.loads(go.stdout.readline())["event"] == "ready"

            def send(m):
                go.stdin.write(json.dumps(m) + "\n")
                go.stdin.flush()

            command = {
                "op": "start",
                "height": height,
                "parent": parent[2:],
                "value": value[2:],
            }
            if header64:
                command["header"] = header64
            send(command)
            for raw in go.stdout:
                event = json.loads(raw)
                if event.get("event") == "error":
                    raise RuntimeError(event)
                if event.get("event") == "envelope" and event["phase"] == "externalize":
                    cert = {
                        "slot": height,
                        "value": value[2:],
                        "envelopes": [event["envelope"]],
                    }
                    advance = {"op": "advance", "certificate": cert}
                    if header64:
                        advance["header"] = header64
                    send(advance)
                    for raw in go.stdout:
                        advanced = json.loads(raw)
                        if advanced.get("event") == "error":
                            raise RuntimeError(advanced)
                        if advanced.get("event") == "advanced":
                            if args.mesh_binary:
                                prior.append({"header": header64, "certificate": cert})
                            return cert
            raise RuntimeError("Go signer failed to externalize or advance")
        finally:
            go.terminate()
            go.wait(timeout=5)

    common = [
        "docker",
        "run",
        "-d",
        "--rm",
        "--network",
        "none",
        "--name",
        node,
        "--mount",
        f"type=bind,src={args.bin.resolve()},dst=/testbin,readonly",
        "--mount",
        f"type=bind,src={args.wasm.resolve()},dst=/test-runtime.wasm,readonly",
        "--mount",
        f"type=bind,src={work},dst=/lab",
        "--entrypoint",
        "sleep",
        args.image,
        "infinity",
    ]
    call(common)
    try:
        identity = fixture("sign", "identity", "/lab/wallet.seed")
        params = json.loads(
            (ROOT / "packages/silt-testnet/sdk-testnet-spec.json").read_bytes()
        )
        params.update(
            pow_blocks=400000,
            bootstrap_height=371200,
            snapshot_height=385600,
            difficulty=1,
            mining_start_ms=int(time.time() * 1000) + 25_000,
            private_scp=True,
        )
        params["private_scp_roster"] = commitment(authority)
        save(work / "parameters.json", params)
        spec = inside(
            "/testbin/silt-sdk-node",
            "build-spec",
            "--parameters",
            "/lab/parameters.json",
            "--runtime-wasm",
            "/test-runtime.wasm",
        )
        (work / "raw.json").write_text(spec)
        if args.paged_attendance:
            call(["node", Path(__file__).with_name("paged_fixture.mjs"), "setup", work / "page-accounts"])
        if args.bonded_sdk_host:
            call(["node", Path(__file__).with_name("bonded_keys.mjs"), "setup", work])
        seeded = fixture(
            "/lab/raw.json",
            "/lab/node/chains/silt-sdk-testnet/paritydb/full",
            identity["account"],
            *(["/lab/page-accounts/accounts.json"] if args.paged_attendance or args.bonded_sdk_host else []),
        )
        genesis = seeded["genesis"]
        save(out / "checkpoint.json", seeded)
        start("--mine-to", identity["address"])
        assert rpc("chain_getFinalizedHead") == seeded["checkpoint"]
        order = fixture("sign", "bond", "/lab/wallet.seed", genesis)["extrinsic"]
        submitted = (
            None if args.late_enrollment else rpc("author_submitExtrinsic", order)
        )
        terminal = wait(
            lambda: rpc("chain_getBlockHash", 400000), "final mined block", 60
        )
        mined = rpc("chain_getBlock", terminal)["block"]
        assert (order in mined["extrinsics"]) == (not args.late_enrollment)
        assert any(
            x.startswith("0x0553494c54") for x in mined["header"]["digest"]["logs"]
        ), "missing real PoW seal"
        started = time.monotonic()
        time.sleep(6.2)
        assert rpc("chain_getBlockHash", 400001) is None
        waited = time.monotonic() - started
        rpc_version = rpc("state_getRuntimeVersion", terminal)["specVersion"]
        anchor = {"genesis": genesis[2:], "terminal": terminal[2:], **authority}
        save(out / "anchor.json", anchor)
        if args.unattended_founder_engine:
            from terminal_checkpoint import resolve
            assert resolve(rpc, genesis, authority, work / "anchor.json") == anchor
        else:
            save(work / "anchor.json", anchor)
        stop()
        if args.bonded_replica:
            from bonded_sdk import prepare_replica
            prepare_replica(args,work,cleanup)
        if args.independent_clients:
            from native_observers import PrivateObservers

            observers = PrivateObservers(node, work, args, cleanup, RPC, call, wait)
        if args.autonomous:
            from unattended_rehearsal import run_operators
            empty = fixture("sign", "attendance", "/lab/wallet.seed", genesis, "400000", terminal)["extrinsic"]
            accounts = None
            if args.paged_attendance:
                from paged_rehearsal import BOND_JOBS
                accounts = json.loads(inside("python3", "-c", BOND_JOBS, genesis))
            run_operators(out, work, args, observers, rosters[400002][0], empty, rpc_version, accounts)
            return
        start(
            "--private-scp-anchor", "/lab/anchor.json", "--mine-to", identity["address"]
        )
        if args.unattended_founder_engine:
            from founder_rehearsal import exercise
            exercise(args, node, work, out, rpc, start, stop)
            return
        if args.bonded_cutoff:
            from bonded_cutoff_sdk import run
            run(args, work, out, genesis, terminal, rpc, inside, authority, observers)
            return
        if args.bonded_sdk_host:
            from bonded_sdk import run_bonded_sdk
            run_bonded_sdk(args,work,out,genesis,terminal,rpc,inside,authority,identity)
            return
        if args.paged_attendance:
            from paged_rehearsal import run_paged
            run_paged(args, out, work, rosters[400002][0], genesis, terminal, start, stop, inside, rpc, observers)
            return
        if args.proof_wallet:
            key = json.loads(call([args.proof_wallet, "scp-anchor-key"]))
            save(
                out / "genesis-proof.json",
                dict(
                    header=rpc("chain_getHeader", genesis),
                    state=rpc("state_getReadProof", [key], genesis),
                ),
            )
        parent = terminal
        balances = {}
        rejected = {}
        unassigned = {}
        # FRAME storage alias ScpUnassigned: twox_128(prefix) ++ twox_128(item).
        unassigned_key = (
            "0x334a18c2955378167476826898e2ca7c334a18c2955378167476826898e2ca7c"
        )
        last = (
            400004
            if args.missed_attendance
            else 400003
            if args.late_enrollment
            else 400002
        )
        for height in range(400001, last + 1):
            if height in rosters:
                seeds, offline = rosters[height]
                from persistent_ballots import PersistentBallots

                mesh = cleanup.enter_context(
                    PersistentBallots(
                        binary=args.mesh_binary,
                        anchor=out / "anchor.json",
                        seeds=seeds,
                        prior_checkpoints=prior,
                        offline=offline,
                        sdk_links=observers.socket_volumes if observers else None,
                    )
                )
                generations.append(mesh)
            if args.late_enrollment and height == 400002:
                submitted = rpc("author_submitExtrinsic", order)
            if args.missed_attendance and height == 400002:
                receiver_seed = work / "recipient.seed"
                receiver_seed.write_bytes(secrets.token_bytes(32))
                receiver_seed.chmod(0o600)
                receiver = fixture("sign", "identity", "/lab/recipient.seed")
                transfer = fixture(
                    "sign",
                    "transfer",
                    "/lab/wallet.seed",
                    genesis,
                    "1",
                    receiver["account"],
                    "1000000",
                )["extrinsic"]
                rpc("author_submitExtrinsic", transfer)
            # At this point no key was enrolled in the first SCP parent. The empty
            # vector has the same encoding as the terminal's empty attendance.
            receipt_parent = (
                400000 if args.late_enrollment and height == 400002 else height - 1
            )
            if args.missed_attendance and height == 400003:
                receipt_parent = 400000  # The fixture emits an empty receipt vector.
            if rpc_version == 42:
                parent_height = height - 1
                inherent = call(["node", Path(__file__).with_name("scheduled_attendance.mjs"), work,
                                 genesis, str(parent_height), parent,
                                 "yes" if receipt_parent == parent_height else "no",
                                 json.dumps(opening(authority, parent_height))]).strip()
            else:
                inherent = fixture("sign", "attendance", "/lab/wallet.seed", genesis,
                                   str(receipt_parent), parent)["extrinsic"]
            candidate = rpc("silt_privateScpCandidate", parent, inherent)
            assert candidate["height"] == height
            save(out / f"candidate-{height}.json", candidate)
            assert (
                rpc("silt_privateScpValidateCandidate", candidate["block"])
                == candidate["hash"]
            )
            if height == 400001:
                before = rpc("chain_getFinalizedHead")
                modified = bytearray.fromhex(candidate["block"][2:])
                assert modified[32] & 3 == 2, "expected SCALE four-byte height"
                modified[36] ^= 1
                rejected["invalidStateRoot"] = rpc(
                    "silt_privateScpValidateCandidate",
                    "0x" + modified.hex(),
                    reject=True,
                )
                assert rpc("chain_getFinalizedHead") == before
                # Transplant the actual last PoW digest, including its nonce, into a
                # post-terminal candidate. The import path rejects the mining stage.
                raw = bytes.fromhex(candidate["block"][2:])
                old_header = bytes.fromhex(candidate["header"][2:])
                # v39 uses an empty digest payload. v40 carries a SCALE u64 slot.
                digest_size = (
                    7
                    if rpc("state_getRuntimeVersion", parent)["specVersion"] == 39
                    else 15
                )
                assert old_header[-digest_size:][:6] == bytes.fromhex("040653534350")
                mined_digest = b"".join(
                    bytes.fromhex(log[2:]) for log in mined["header"]["digest"]["logs"]
                )
                altered = (
                    old_header[:-digest_size]
                    + bytes([len(mined["header"]["digest"]["logs"]) * 4])
                    + mined_digest
                    + raw[len(old_header) :]
                )
                rejected["postTerminalMining"] = rpc(
                    "silt_privateScpImport", "0x" + altered.hex(), "0x", reject=True
                )
                rejected["emptyCertificate"] = rpc(
                    "silt_privateScpImport",
                    candidate["block"],
                    "0x" + b'{"slot":400001,"value":"","envelopes":[]}'.hex(),
                    reject=True,
                )
                assert rpc("chain_getBlockHash", 400001) is None
            cert = certify(
                out / "anchor.json",
                height,
                parent,
                candidate["hash"],
                header=candidate["header"],
                block=candidate["block"],
            )
            save(out / f"certificate-{height}.json", cert)
            if height == 400001 and args.test_retries:
                from concurrent.futures import ThreadPoolExecutor

                payload = json.dumps(
                    [candidate["block"], "0x" + json.dumps(cert).encode().hex()]
                )

                def deliver(_):
                    return json.loads(
                        inside(
                            "python3", "-c", RPC, "silt_privateScpImport", input=payload
                        )
                    )

                with ThreadPoolExecutor(max_workers=2) as workers:
                    deliveries = list(workers.map(deliver, range(2)))
                assert all(d.get("result") == candidate["hash"] for d in deliveries), (
                    deliveries
                )
            assert (
                rpc(
                    "silt_privateScpImport",
                    candidate["block"],
                    "0x" + json.dumps(cert, separators=(",", ":")).encode().hex(),
                )
                == candidate["hash"]
            )
            parent = candidate["hash"]
            assert rpc("chain_getFinalizedHead") == parent
            state = rpc("state_getStorage", identity["freeStorage"], parent)
            proof_keys = [identity["freeStorage"]]
            if args.proof_wallet:
                proof_keys = json.loads(
                    call(
                        [
                            args.proof_wallet,
                            "scp-participation-keys",
                            identity["account"],
                        ]
                    )
                )
                assert identity["freeStorage"] in proof_keys
                save(
                    out / f"block-{height}.json", rpc("chain_getBlock", parent)["block"]
                )
            proof = rpc("state_getReadProof", proof_keys, parent)
            save(out / f"proof-{height}.json", proof)
            balances[str(height)] = int.from_bytes(bytes.fromhex(state[2:]), "little")
            if args.late_enrollment or args.missed_attendance:
                withheld = rpc("state_getStorage", unassigned_key, parent)
                unassigned[str(height)] = (
                    int.from_bytes(bytes.fromhex(withheld[2:]), "little")
                    if withheld
                    else 0
                )
                if args.late_enrollment and height == 400002:
                    assert order in rpc("chain_getBlock", parent)["block"]["extrinsics"]
                if args.missed_attendance and height == 400002:
                    assert (
                        transfer in rpc("chain_getBlock", parent)["block"]["extrinsics"]
                    )

            if height == 400001:
                stop()
                start()
                assert rpc("chain_getFinalizedHead") == parent
        if args.late_enrollment:
            assert unassigned == {"400001": 0, "400002": 250000000, "400003": 250000000}
            assert balances["400001"] - balances["400002"] == 10_000_000_000 + 100_000
            assert balances["400003"] - balances["400002"] == 250_000_000 + 100_000
        elif args.missed_attendance:
            assert unassigned == {
                "400001": 0,
                "400002": 0,
                "400003": 250100000,
                "400004": 250100000,
            }
            assert (
                balances["400002"] - balances["400001"] == 250000000 - 1000000 - 100000
            )
            assert balances["400003"] == balances["400002"]
            assert balances["400004"] - balances["400003"] == 250000000
        else:
            assert balances["400002"] - balances["400001"] == 250000000
        if args.capture_metadata:
            import gzip
            wire = bytes.fromhex(rpc("state_call", "Metadata_metadata_at_version", "0x0f000000", parent)[2:])
            (out / "metadata-v15.scale.gz").write_bytes(gzip.compress(wire, mtime=0))
            save(out / "metadata-anchor.json", dict(genesis=genesis, block=parent,
                 runtime=rpc("state_getRuntimeVersion", parent), wrappedMetadataSha256=hashlib.sha256(wire).hexdigest()))
        summary = {
            "scope": "Synthetic finalized #399999 checkpoint, genuine private PoW #400000; Wasm vote-backed SDK imports and a native attendance payout.",
            "seeded": seeded,
            "genesis": genesis,
            "terminal": terminal,
            "minedHeader": mined["header"],
            "runtimeWasmSha256": hashlib.sha256(args.wasm.read_bytes()).hexdigest(),
            "nodeSha256": hashlib.sha256(
                (args.bin / "silt-sdk-node").read_bytes()
            ).hexdigest(),
            "wasmVersion": rpc("state_getRuntimeVersion", terminal)["specVersion"],
            "nativeAccount": identity,
            "bondTransaction": submitted,
            "freeBalanceGrains": balances,
            "rejected": rejected,
            "withoutQuorumAtTerminalSeconds": round(waited, 2),
            "restoredPrivateAnchorAfterRestart": True,
            "verifiedConcurrentRedelivery": args.test_retries,
            "finalized": parent,
            "passed": True,
        }
        if args.late_enrollment:
            summary["unassignedGrains"] = unassigned
            summary["bondIncludedAt"] = 400002
        if args.missed_attendance:
            summary.update(
                unassignedGrains=unassigned,
                missedParent=400002,
                includedFeeGrains=100000,
                resumedParent=400003,
                resumedCreditGrains=250000000,
            )
        save(out / "result.json", summary)
        if args.subnet_wallet:
            from subnet_flow import run as run_subnet

            subnet = run_subnet(
                rpc,
                fixture,
                certify,
                out / "anchor.json",
                genesis,
                parent,
                work,
                args.subnet_wallet,
                (node, args.wallet_extension.resolve(), args.browser_tools.resolve(), args.cli_wallet)
                if args.wallet_extension
                else None,
                (node, args.stocktensor_tools) if args.stocktensor_tools else None,
            )
            save(out / "subnet-payout.json", subnet)
        if observers:
            save(
                out / "independent-execution.json",
                {
                    "topology": "three isolated SDK processes with separate copies of the checkpoint database; orchestration via local Docker control",
                    "observers": observers.nodes,
                    "blocks": observers.records,
                    "returningFollower": observers.recovery,
                },
            )
        print(json.dumps(summary))
    finally:
        try:
            cleanup.close()
            if mesh is not None and mesh.receipt:
                save(out / "multi-validator-mesh.json", mesh.receipt)
            if args.repeat_rotations and all(g.receipt for g in generations) and len(generations)==len(rosters):
                save(out/"rotation-generations.json", [g.receipt for g in generations])
        finally:
            subprocess.run(
                ["docker", "stop", "-t", "1", node],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
        if (work / "service.log").exists():
            (out / "service.log").write_bytes((work / "service.log").read_bytes())


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument(
        "--missed-attendance",
        action="store_true",
        help="omit the bonded signer's receipt for a fee-bearing parent and resume in the next slot",
    )
    p.add_argument(
        "--late-enrollment",
        action="store_true",
        help="test the first native bond arriving after the registry was empty at handoff",
    )
    p.add_argument(
        "--test-retries",
        action="store_true",
        help="deliver the first certificate concurrently and replay it a third time",
    )
    p.add_argument(
        "--independent-clients",
        action="store_true",
        help="execute the whole candidate in three isolated SDK clients before requesting votes",
    )
    p.add_argument(
        "--mesh-binary",
        type=Path,
        help="Linux SCP binary for the preauthorized three-of-four successor",
    )
    p.add_argument(
        "--subnet-wallet",
        type=Path,
        help="exercise the whole subnet flow with PQ wallets and finalized state proofs",
    )
    p.add_argument(
        "--proof-wallet",
        type=Path,
        help="private native wallet for capturing participation trie witnesses",
    )
    p.add_argument(
        "--wallet-extension",
        type=Path,
        help="exercise an installed private Chromium extension after payout",
    )
    p.add_argument(
        "--browser-tools",
        type=Path,
        help="directory of the private Linux RPC origin and client",
    )
    for flag in ("bin", "wasm", "signer", "output"):
        p.add_argument("--" + flag, type=Path, required=True)
    p.add_argument("--bonded-sdk-host",type=Path,help="disposable v43 SCP signer for this host")
    p.add_argument("--unattended-founder-engine",type=Path,help="run a separately supervised private singleton validator")
    p.add_argument("--rotation-wallet",type=Path,help="v45 wallet for a private founding key replacement")
    p.add_argument("--founder-recovery-signer", type=Path, help="Linux signer for a mid-slot founding recovery on private v44")
    p.add_argument("--bonded-cutoff", nargs="?", const="wide", choices=("wide", "founding"), help="exercise private v44 reward and roster rules")
    p.add_argument("--bonded-replica",action="store_true",help="run the private SDK replica next to the remote signer")
    p.add_argument("--bonded-peer",help="optional remote SSH alias and private signer path (alias:/absolute/path)")
    p.add_argument("--paged-attendance", action="store_true", help="exercise the private v42 65-wallet attendance protocol")
    p.add_argument("--autonomous", action="store_true", help="exercise four autonomous private operators and a local outage")
    p.add_argument("--repeat-rotations", action="store_true", help="change quorums and replace all signing keys across three consecutive heights")
    p.add_argument("--distributed-production", action="store_true", help="rotate SDK authors and reconnect a fourth archived follower")
    p.add_argument("--cli-wallet", type=Path, help="Linux signer for exercising the v41 CLI")
    p.add_argument("--stocktensor-tools", type=Path, help="run real Stocktensor workers using this private RPC client directory")
    p.add_argument("--cli-partials", nargs="?", const="all", choices=("all", "handoff", "balances", "admission", "child-controls", "final-controls", "broader", "shared-outcomes", "market-routes", "operator-routes", "economic-routes", "wallet-and-epoch"), help="select the private v42 partial comparison suite")
    p.add_argument("--cli-aliases", action="store_true", help="execute plural subnet and underscore transaction spellings on the same private fixture")
    p.add_argument("--cli-parity-tools", type=Path, help="exercise the private v42 CLI using the Linux PQ RPC origin and client in this directory")
    p.add_argument("--grade-recovery", action="store_true", help="interrupt quorum at 400066 with two committed grades and recover on the same databases")
    p.add_argument("--keep-work", type=Path, help="retain private keys and databases in this new owner-only directory for diagnosis")
    p.add_argument("--attendance-load", action="store_true", help="measure sustained attendance and backlog clearance on private v42")
    p.add_argument("--capture-metadata", action="store_true", help="capture SCALE v15 metadata at the certified tip")
    p.add_argument("--image", default="silt-sdk:private-pq-v37")
    args = p.parse_args()
    if args.founder_recovery_signer and args.bonded_cutoff != "founding":
        p.error("--founder-recovery-signer requires --bonded-cutoff founding")
    if args.bonded_cutoff and (not args.bonded_sdk_host or not args.independent_clients or args.bonded_peer or args.mesh_binary):
        p.error("the cutoff fixture uses a local bonded signer and independent SDK clients")
    if args.bonded_replica and not (args.bonded_peer and args.bonded_sdk_host):
        p.error("a distributed SDK rehearsal requires both signer paths")
    if args.attendance_load and (not args.paged_attendance or args.autonomous):
        p.error("--attendance-load requires the controlled --paged-attendance fixture")
    if (args.autonomous or args.paged_attendance) and (not args.independent_clients or not args.mesh_binary or args.distributed_production or args.subnet_wallet or args.repeat_rotations):
        p.error("unattended rehearsal requires its own four SDK clients and a mesh signer")
    if args.grade_recovery and not (args.cli_partials == "all" and args.cli_aliases and args.cli_parity_tools):
        p.error("grade recovery requires --cli-partials all --cli-aliases --cli-parity-tools")
    if args.cli_partials and not args.cli_parity_tools:
        p.error("--cli-partials requires --cli-parity-tools")
    if args.cli_parity_tools and not (args.autonomous and args.cli_wallet and not args.paged_attendance):
        p.error("command parity requires --autonomous and --cli-wallet")
    if args.stocktensor_tools and not args.subnet_wallet:
        p.error("Stocktensor requires the private native subnet wallet")
    if args.repeat_rotations and not (args.mesh_binary and args.missed_attendance and args.independent_clients):
        p.error("repeated rotations need the four-slot missed-attendance run and independent mesh")
    if args.distributed_production and not args.independent_clients:
        p.error("distributed production requires independent clients")
    if args.missed_attendance and args.late_enrollment:
        p.error("use a separate chain for the already-bonded and late-enrollment cases")
    if bool(args.wallet_extension) != bool(args.browser_tools) or (
        args.wallet_extension and not args.subnet_wallet
    ):
        p.error(
            "the browser exercise requires --wallet-extension, --browser-tools and --subnet-wallet"
        )
    if args.proof_wallet is None:
        args.proof_wallet = args.subnet_wallet
    if args.keep_work:
        args.keep_work.mkdir(mode=0o700)
        private_run(args, args.keep_work.resolve())
    else:
        with tempfile.TemporaryDirectory(prefix="silt-sdk-native-handoff-") as d:
            private_run(args, Path(d).resolve())
