"""Rehearse the coordinated upgrade on a copy of a stopped PoW database, offline."""

import argparse
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time

from check_archive import batch, check


def wait_for(check_state, timeout=300):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        try:
            if value := check_state():
                return value
        except (OSError, KeyError):
            pass
        time.sleep(0.25)
    raise TimeoutError("private node did not reach the expected state")


def run_nodes():
    lab = Path("/lab")
    build = Path("/build")
    expected_version = int((lab / "successor-version").read_text())
    plan = (build / "transition.scale").read_bytes()
    if len(plan) != 132:
        raise ValueError("invalid fork record length")
    genesis = "0x" + plan[:32].hex()
    height = int.from_bytes(plan[32:36], "little")
    parent = "0x" + plan[36:68].hex()

    def rpc(port, m, *args):
        return batch(port, m, [list(args)])[0]

    def tip(port):
        return int(rpc(port, "chain_getHeader")["number"], 16)

    def stop(p):
        if p.poll() is None:
            p.terminate()
            try:
                p.wait(15)
            except subprocess.TimeoutExpired:
                p.kill()
                p.wait()

    with ExitStack() as cleanup:

        def node(name, port, spec, archive, flags=()):
            log = cleanup.enter_context((lab / (name + ".log")).open("ab"))
            args = [
                build / "silt-sdk-node",
                "--chain",
                lab / spec,
                "--base-path",
                lab / name,
                "--database",
                "paritydb",
                "--no-telemetry",
                "--no-mdns",
                "--no-prometheus",
                "--sync",
                "full",
                "--rpc-port",
                str(port),
                "--port",
                str(port + 10000),
            ]
            if archive:
                args += ["--state-pruning", "archive", "--blocks-pruning", "archive"]
            p = subprocess.Popen(args + list(flags), stdout=log, stderr=log)
            cleanup.callback(stop, p)

            def ready():
                if p.poll() is not None:
                    raise RuntimeError(
                        f"{name} exited: {(lab / (name + '.log')).read_text()[-600:]}"
                    )
                return rpc(port, "system_localPeerId")

            return p, wait_for(ready)

        def address(port, peer):
            return f"/ip4/127.0.0.1/tcp/{port + 10000}/p2p/{peer}"

        _, src = node("backup", 9944, "original.json", False)
        if (
            rpc(9944, "chain_getBlockHash", 0) != genesis
            or tip(9944) != height
            or rpc(9944, "chain_getBlockHash", height) != parent
        ):
            raise ValueError("backup differs from the agreed checkpoint")
        restored, _ = node(
            "archive",
            9955,
            "original.json",
            True,
            ["--reserved-nodes", address(9944, src)],
        )
        wait_for(lambda: tip(9955) == height, timeout=max(300, height // 10))
        original = check(9944, 9955, genesis, parent)
        approved = lab / "approved-history.json"
        if approved.exists():
            expected = json.loads(approved.read_bytes())
            if any(original[key] != expected[key] for key in
                   ("genesis", "through", "bestPowHash", "blocksChecked", "canonicalHashSequenceSha256")):
                raise ValueError("replayed history differs from the operator-approved checkpoint")
        stop(restored)
        archive_info = None
        if (lab / "retain-original").exists():
            db = Path("chains/silt-sdk-testnet/paritydb")
            archive = lab / "original-history.tar.gz"
            (lab / "history.json").write_text(json.dumps(original, indent=2) + "\n")
            with tarfile.open(archive, "w:gz", compresslevel=4) as tar:
                tar.add(lab / "archive" / db, arcname=str(db))
                for name in ("original.json", "history.json"):
                    tar.add(lab / name, arcname=name)
            with tarfile.open(archive, "r:gz") as tar:
                tar.extractall(lab / "readback", filter="data")
            reopened, _ = node(
                "readback", 9977, "readback/original.json", True, ["--reserved-only"]
            )
            if tip(9977) != height or check(9944, 9977, genesis, parent) != original:
                raise ValueError("retained original archive failed offline restore")
            stop(reopened)
            with archive.open("rb") as f:
                digest = hashlib.file_digest(f, "sha256").hexdigest()
            archive_info = dict(
                sha256=digest,
                bytes=archive.stat().st_size,
                restoredThrough=height,
                isolatedReadback=True,
            )
        key = lab / "disposable.seed"
        key.write_bytes(secrets.token_bytes(32))
        key.chmod(0o600)
        identity = json.loads(
            subprocess.check_output(
                [build / "seed_private_scp_fixture", "sign", "identity", key]
            )
        )
        _, miner = node(
            "archive",
            9955,
            "fork.json",
            True,
            [
                "--mine-to",
                identity["address"],
                "--mine-until",
                str(height + 2),
                "--reserved-only",
            ],
        )
        _, replica = node(
            "observer",
            9966,
            "fork.json",
            True,
            ["--reserved-only", "--reserved-nodes", address(9955, miner)],
        )
        rpc(9955, "system_addReservedPeer", address(9966, replica))
        wait_for(lambda: tip(9955) == height + 2 and tip(9966) == height + 2, timeout=max(300, height // 10))
        end = rpc(9955, "chain_getBlockHash", height + 2)
        result = check(9955, 9966, genesis, end)
        marker = "0x" + b"silt/private-scp/pow-transition/v1".hex()
        first = rpc(9955, "chain_getBlockHash", height + 1)
        successor = (build / "successor.wasm").read_bytes()
        for port in (9955, 9966):
            if expected_version in (44,45):
                from operator_storage import key as storage_key
                if rpc(port,"state_getStorage",storage_key("ScpRosterCommitment"),first) != "0x"+plan[-32:].hex():
                    raise ValueError("missing bonded founding roster at the upgrade block")
            if (
                rpc(port, "chain_getBlockHash", height) != parent
                or rpc(port, "state_getRuntimeVersion", parent)["specVersion"] != 33
                or rpc(port, "state_getRuntimeVersion", first)["specVersion"] != expected_version
                or rpc(port, "state_getStorage", marker, parent) is not None
                or rpc(port, "state_getStorage", marker, first) != "0x" + plan.hex()
                or rpc(port, "state_getStorage", "0x3a636f6465", first)
                != "0x" + successor.hex()
            ):
                raise ValueError(
                    "fork history, roster record or successor code differs"
                )
        result.update(
            sourceBackup=original,
            transitionHeight=height + 1,
            transitionBlock=first,
            runtimeVersions=[33, expected_version],
            nextBlockMinedUnderVersion=expected_version,
            privateRosterCommitment=plan[-32:].hex(),
            artifacts={
                n: hashlib.sha256((build / n).read_bytes()).hexdigest()
                for n in ("bridge.wasm", "successor.wasm", "silt-sdk-node")
            },
        )
        if archive_info is not None:
            result["retainedOriginalArchive"] = archive_info
        (lab / "receipt.json").write_text(json.dumps(result, indent=2) + "\n")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("raw-spec", "stopped-paritydb", "build", "output"):
        p.add_argument("--" + name, required=True, type=Path)
    p.add_argument(
        "--save-original",
        type=Path,
        help="retain and restore-check an archive of the original block history before the private fork",
    )
    p.add_argument("--successor-version", type=int, choices=(40, 41, 42, 44, 45), default=40)
    p.add_argument("--founding-roster", type=Path, help="public founding keys and any scheduled rotations")
    p.add_argument("--operator-authority", type=Path, help="independently pinned ML-DSA operator quorum")
    p.add_argument("--operator-approvals", type=Path, help="detached signatures and the approved plan")
    p.add_argument("--approved-history", type=Path, help="archived source checkpoint covered by the signatures")
    args = p.parse_args()
    if args.output.exists():
        p.error("use a new receipt path")
    if args.save_original and args.save_original.exists():
        p.error("use a new path for the stopped archive")
    with tempfile.TemporaryDirectory(prefix="silt-private-history-") as temp:
        lab = Path(temp)
        authorization = None
        if args.successor_version in (42, 44, 45) and not all((args.founding_roster, args.operator_authority, args.operator_approvals, args.approved_history)):
            p.error("this archive rehearsal requires the founding roster, independent operator authority, approvals and history")
        if any((args.operator_authority, args.operator_approvals, args.approved_history, args.founding_roster)):
            if not all((args.operator_authority, args.operator_approvals, args.approved_history)) or args.successor_version not in (41, 42, 44, 45):
                p.error("signed rehearsal requires all three operator inputs and a supported private successor")
            from activation import ARTIFACTS, verify
            frozen = lab / "authorized-build"
            frozen.mkdir()
            for name in ARTIFACTS:
                shutil.copy2(args.build / name, frozen / name)
            args.build = frozen
            history = json.loads(args.approved_history.read_bytes())
            authorization = verify(frozen, history, json.loads(args.operator_authority.read_bytes()),
                                   json.loads(args.operator_approvals.read_bytes()), args.successor_version)
            if args.founding_roster:
                from roster_commitment import bonded_founder, commitment
                founding = json.loads(args.founding_roster.read_bytes())
                if set(founding) - {"threshold","publicKeys","successor"}:
                    raise ValueError("provide a founding roster without future block hashes")
                charter = bonded_founder if args.successor_version in (44,45) else commitment
                if charter(founding) != (frozen/"transition.scale").read_bytes()[100:].hex():
                    raise ValueError("public founding roster differs from the authorized bridge")
            (lab / "approved-history.json").write_text(json.dumps(history))
        (lab / "successor-version").write_text(str(args.successor_version))
        if args.save_original:
            (lab / "retain-original").touch()
        shutil.copytree(
            args.stopped_paritydb, lab / "backup/chains/silt-sdk-testnet/paritydb"
        )
        raw = json.loads(args.raw_spec.read_bytes())
        if raw.get("codeSubstitutes"):
            raise ValueError(
                "this rehearsal expects the original v33 chain specification"
            )
        raw.update(
            name="Private history rehearsal",
            id="silt-sdk-testnet",
            chainType="Local",
            bootNodes=[],
            telemetryEndpoints=[],
            protocolId="silt-history-private",
        )
        (lab / "original.json").write_text(json.dumps(raw))
        plan = (args.build / "transition.scale").read_bytes()
        raw["codeSubstitutes"] = {
            str(int.from_bytes(plan[32:36], "little")): "0x"
            + (args.build / "bridge.wasm").read_bytes().hex()
        }
        (lab / "fork.json").write_text(json.dumps(raw))
        for file in ("rehearse_pow_bridge.py", "check_archive.py", "operator_storage.py"):
            shutil.copy(Path(__file__).with_name(file), lab / file)
        subprocess.run(
            [
                "docker",
                "run",
                "--rm",
                "--pull=never",
                "--network",
                "none",
                "--mount",
                f"type=bind,src={lab},dst=/lab",
                "--mount",
                f"type=bind,src={args.build.resolve()},dst=/build,readonly",
                "python:3.12-slim-bookworm",
                "python3",
                "/lab/rehearse_pow_bridge.py",
                "--inside",
            ],
            check=True,
        )
        if args.save_original:
            args.save_original.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
            with (
                tempfile.NamedTemporaryFile(dir=args.save_original.parent) as staged,
                (lab / "original-history.tar.gz").open("rb") as source,
            ):
                shutil.copyfileobj(source, staged)
                staged.flush()
                os.fsync(staged.fileno())
                os.link(staged.name, args.save_original)
        with args.output.open("x") as f:
            receipt = json.loads((lab / "receipt.json").read_bytes())
            if authorization:
                receipt["privateOperatorApproval"] = authorization
            f.write(json.dumps(receipt, indent=2) + "\n")


if __name__ == "__main__":
    if sys.argv[1:] == ["--inside"]:
        run_nodes()
    else:
        main()
