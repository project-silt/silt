"""Exercise private testnet management and wallet forwarding on five disposable nodes."""
import hashlib
import json
import os
from pathlib import Path
import secrets
import shutil
import socket
import subprocess
import tempfile

from common import CLI, RESULTS, command_path, save_report


def cleanup(home, prefix):
    state = home / "network.json"
    if not state.exists():
        return
    instance = json.loads(state.read_text())["instance"]
    label = f"label=org.silt.private.instance={instance}"
    for kind, listing, remove in (("container", ["ps", "-a"], ["rm", "-f"]),
                                  ("volume", ["volume", "ls"], ["volume", "rm"]),
                                  ("network", ["network", "ls"], ["network", "rm"])):
        field = "{{.Names}}" if kind == "container" else "{{.Name}}"
        names = subprocess.check_output(["docker", *listing, "--filter", label, "--format", field], text=True).splitlines()
        if any(not n.startswith(prefix) for n in names):
            raise ValueError(f"Refusing to clean up {kind} outside this run's testnet prefix")
        if names:
            subprocess.run(["docker", *remove, *names], check=True, stdout=subprocess.DEVNULL)


def exercise():
    report = {"scenario": "testnet", "passed": False, "commands": [], "checks": {}}
    with tempfile.TemporaryDirectory(prefix="silt-cli-five-") as scratch:
        home = Path(scratch).resolve() / "network"
        prefix = "silt-private-" + hashlib.sha256(os.fsencode(home)).hexdigest()[:12] + "-"
        with socket.socket() as port:
            port.bind(("127.0.0.1", 0))
            rpc_port = str(port.getsockname()[1])
        base_env = {k: v for k, v in os.environ.items() if not k.startswith("SILT")}

        def cli(*words, password=None, descriptor=None, expect_error=None, testnet_home=home):
            env = dict(base_env, SILT_TESTNET_HOME=str(testnet_home), SILT_TESTNET_PORT=rpc_port)
            with tempfile.TemporaryFile() as secret:
                if password is not None:
                    secret.write((password + "\n").encode())
                    secret.seek(0)
                    descriptor = secret.fileno()
                if descriptor is not None:
                    env["SILT_WALLET_PASSWORD_FD"] = str(descriptor)
                result = subprocess.run([CLI, "testnet", *words], cwd=scratch, env=env, capture_output=True,
                                        text=True, timeout=600, pass_fds=(descriptor,) if descriptor is not None else ())
            entry = {"command": "testnet " + words[0]}
            if words[0] == "cli" and "--" in words:
                forwarded = words[words.index("--") + 1:]
                entry["forwarded"] = command_path(forwarded)
            if expect_error is not None:
                if result.returncode == 0 or expect_error not in result.stderr:
                    raise AssertionError(f"testnet {words[0]} expected {expect_error!r}, got {result.returncode}: {result.stderr}")
                entry["expectedError"] = expect_error
            elif result.returncode:
                raise RuntimeError(f"testnet {words[0]} failed: {result.stderr}")
            report["commands"].append(entry)
            return result.stdout

        def wallet(*words, password=None, node="observer", descriptor=None):
            return json.loads(cli("cli", "--node", node, "--", "wallet", *words, "--account", "audit-holder", "--json",
                                  password=password, descriptor=descriptor))

        try:
            assert "wallet actions" in cli("cli", "--", "wallet", "--help")
            assert "subnet actions" in cli("cli", "--", "subnets")
            assert "siltcli testnet up" in cli("cli", "--", "wallet")
            assert wallet() == [] and not home.exists()
            cli("up")
            before = json.loads(cli("status", "--json"))
            assert before["ready"] and len(before["nodes"]) == 5 and all(n["running"] for n in before["nodes"])
            # A copy of the real metadata cannot operate the original deployment.
            copied = home.parent / "copied"
            copied.mkdir()
            for file in ("network.json", "chain.json"):
                shutil.copyfile(home / file, copied / file)
            for words in (("stop", "observer"), ("cli", "--", "wallet"), ("up",)):
                cli(*words, testnet_home=copied, expect_error="different testnet home")
            assert all(n["running"] for n in json.loads(cli("status", "--json"))["nodes"])

            cli("stop", "observer")
            stopped = json.loads(cli("status", "--json"))
            assert [n["role"] for n in stopped["nodes"] if not n["running"]] == ["observer"]
            cli("start", "observer")
            public = json.loads(cli("cli", "--", "status", "--json"))
            assert public["genesis"] == before["genesis"]
            for flag, value, reason in (("--rpc", "http://127.0.0.1:1", "pinned RPC"),
                                        ("--genesis", "0x" + "00" * 32, "pinned RPC"),
                                        ("--home", "/other", "wallet directory")):
                cli("cli", "--", "status", flag, value, expect_error=reason)
            password = secrets.token_urlsafe(28)
            identity = wallet("create", password=password)
            assert identity["scheme"] == "ML-DSA-65" and identity["name"] == "audit-holder"
            assert wallet("show") == identity
            assert wallet("verify-backup", password=password)["account"] == identity["account"]
            assert wallet("list") == wallet() == [identity]
            overview = cli("cli", "--", "wallet", "--account", "audit-holder")
            assert identity["address"] in overview and "siltcli testnet cli --node observer -- --account audit-holder wallet show" in overview
            assert [w["name"] for w in wallet("list", node="v1")] == ["operator"]
            report["checks"].update(encryptedWallet=identity["address"], isolatedPeerVaults=True,
                                    copiedMetadataRejected=True, conflictingPinsRejected=True)

            validator = next(n["address"] for n in before["nodes"] if n["role"] == "v1")
            deposited = json.loads(cli("cli", "--node", "v1", "--", "transfer", "0.02", "--to", identity["address"], "--json"))
            assert deposited["state"] == "finalized"
            with tempfile.TemporaryFile() as stream:
                stream.write((password + "\n").encode())
                stream.seek(0)
                fd = stream.fileno()
                assert wallet("show", descriptor=fd) == identity and wallet("list", descriptor=fd) == [identity]
                bare = json.loads(cli("cli", "--", "wallet", "create", "--unencrypted", "--account", "plain", "--json",
                                      descriptor=fd))
                assert bare["name"] == "plain"
                funds = json.loads(cli("cli", "--", "status", "--account", "audit-holder", "--json", descriptor=fd))
                assert funds["account"]["freeGrains"] == 20_000_000 and stream.tell() == 0
                signed = json.loads(cli("cli", "--", "transfer", "0.004", "--to", validator, "--account", "audit-holder",
                                        "--json", descriptor=fd))
                assert signed["state"] == "finalized" and stream.tell() == len((password + "\n").encode())
            remaining = json.loads(cli("cli", "--", "status", "--account", "audit-holder", "--json"))["account"]["freeGrains"]
            assert remaining == funds["account"]["freeGrains"] - 4_000_000 - signed["fee_grains"]
            report["checks"]["readThenSign"] = {"block": signed["block"], "transferGrains": 4_000_000,
                                               "feeGrains": signed["fee_grains"], "remainingGrains": remaining}

            filename = "archived backup.key"
            backup_path = "/silt/cli/" + filename
            exported = cli("cli", "--", "wallet", "encrypt-backup", "--output", filename, "--account", "plain", password=password)
            assert backup_path in exported
            peer = prefix + "observer"
            data = subprocess.check_output(["docker", "exec", peer, "cat", backup_path])
            assert len(data) == 116 and data.startswith(b"SILTML31")
            host_backup = home.parent / "host backup.key"
            host_backup.write_bytes(data)
            for source in (filename, backup_path, str(host_backup)):
                proof = json.loads(cli("cli", "--", "wallet", "verify-backup", source, "--account", "plain", "--json",
                                       password=password))
                assert proof["account"] == bare["account"]
            for value, error in (("/tmp/ephemeral.key", "write Docker wallet backups"), ("../escape.key", "without '..'")):
                cli("cli", "--", "wallet", "encrypt-backup", "--output", value, "--account", "plain", expect_error=error)
            operator = json.loads(cli("cli", "--node", "v1", "--", "wallet", "show", "--json"))
            members = sorted(list(bytes.fromhex(w["account"])) for w in (operator, identity, bare))
            proposal = {"genesis": before["genesis"], "intent": {"spec_version":33,"generation":1,"nonce":7,
                        "change":{"Rotate":{"members":members,"earliest_height":200}}}}
            request = home.parent / "reviewed request.json"
            request.write_text(json.dumps(proposal))
            approval = wallet("approve-release", request.name, password=password)
            accepted = wallet("accept-steward", str(request), password=password)
            assert approval["account"] == accepted["account"] == identity["account"]
            assert approval["proposal_hash"] == accepted["proposal_hash"] and accepted["extrinsic"].startswith("0x")
            report["checks"]["persistentBackup"] = {"sha256":hashlib.sha256(data).hexdigest(), "bytes":len(data),
                                                    "reviewedProposal":approval["proposal_hash"]}
            path = home.parent / "restart.json"
            cli("restart-check", "--output", path)
            restart = json.loads(path.read_text())
            assert restart["genesis"] == before["genesis"] and restart["stoppedContainers"] == 5
            assert restart["successorHeight"] > restart["priorHeight"]
            assert subprocess.check_output(["docker", "exec", peer, "cat", backup_path]) == data
            assert wallet("verify-backup", password=password)["account"] == identity["account"]
            cli("up")
            after = json.loads(cli("status", "--json"))
            assert after["genesis"] == before["genesis"] and all(n["running"] for n in after["nodes"])
            cli("stop")
            assert all(not n["running"] for n in json.loads(cli("status", "--json"))["nodes"])
            report["genesis"] = before["genesis"]
            report["checks"].update({k: restart[k] for k in ("stoppedContainers", "priorHeight", "successorHeight",
                                                             "successorHashOnAllRecoveredPeers")})
            report["passed"] = True
        finally:
            try:
                cleanup(home, prefix)
                report["checks"]["cleanup"] = True
            except Exception:
                report["passed"] = False
                report["checks"]["cleanup"] = False
                raise
            finally:
                save_report(RESULTS / "testnet.json", report)
    print("Five-node management, wallet forwarding, shutdown and restart checks passed.", flush=True)


if __name__ == "__main__":
    exercise()
