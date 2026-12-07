"""Register a subnet, perform authenticated work and verify its first payouts on one local runtime."""

import argparse
from contextlib import ExitStack
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import tempfile
import time
from unittest.mock import patch

from sdk_docker import ROOT, docker, wait
from sdk_graded_work import Chain, wait_for
from pq_finality_mesh import FinalityMesh, local_rpc
from siltcli_checks.common import save_report

IMAGE = "sha256:9f05df601fc9ef2c92ea034426c8491035f9b5df58a1d2ff33f428d7d0f4b64d"
CODE = "0x0d71bb6c8867b614efd610f17d24dec23c0520d3a2e97fa304afffdc7489c119"
ASSET = list(b"JOURNEY")
TEMPO = 12


def first_payout_summary(settlements, scored_block):
    scored = next(row for row in settlements if row["block"] == scored_block)
    first_miner = next(row for row in settlements if row["miner"]["mining"] > 0)
    first_validator = next(row for row in settlements if row["validator"]["rewardCredit"] > 0)
    first_dividend = next(row for row in settlements if row["validator"]["dividend"] > 0)
    return {
        "owner": next(row["block"] for row in settlements if row["ownerReward"] > 0),
        "miner": first_miner["block"],
        "validator": first_validator["block"],
        "validatorDividend": first_dividend["block"],
        "firstSettlementPayingScoredMiner": scored_block,
        "minerCreditPredatesJobPayout": first_miner["height"] < scored["height"],
        "validatorDividendPredatesJobPayout": first_dividend["height"] < scored["height"],
    }


def run(home, wallet, spec_copy=None, input_spec=None, diagnostic=None, export_db=None, *,
        image=IMAGE, expected_code=CODE, runtime_version=36, multi=False, browser_sign=False,
        grade_upgrade=None, delegated=False):
    from sdk_embedded_rpc import start_pq_rpc
    from lifecycle_worker import protected_grade

    if export_db:
        export_db.mkdir(mode=0o700)
    name = "silt-journey-" + secrets.token_hex(5)
    report = {
        "scenario": "multi-validator PQ subnet lifecycle" if multi else "one-build PQ subnet lifecycle",
        "started": datetime.now(timezone.utc).isoformat(),
        "nodeImage": image,
        "walletBinarySha256": hashlib.sha256(wallet.read_bytes()).hexdigest(),
        "commands": [],
    }
    wallets = home / "wallets"
    cli_path = Path(os.environ.get("SILT_LIFECYCLE_CLI", ROOT / "siltcli")).resolve()
    report["cli"] = {"entryPoint": cli_path.name, "sha256": hashlib.sha256(cli_path.read_bytes()).hexdigest(),
                     "source": "installed CLI" if "SILT_LIFECYCLE_CLI" in os.environ else "checkout"}
    endpoint = None
    genesis = None

    def cli(role, *words, expect_error=None):
        cmd = [cli_path, "--json", "--home", wallets, "--wallet-bin", wallet, "--account", role]
        if endpoint:
            cmd.extend(["--rpc", endpoint, "--genesis", genesis])
        proc = subprocess.run([*cmd, *map(str, words)], capture_output=True, text=True, timeout=240, cwd=home)
        if expect_error:
            message = proc.stderr + proc.stdout
            if not proc.returncode or expect_error.lower() not in message.lower():
                raise RuntimeError(f"{role} {words[:2]}: expected {expect_error!r}, got {message}")
            return message.strip()
        if proc.returncode:
            raise RuntimeError(f"{role} {' '.join(map(str, words[:2]))}: {proc.stderr}")
        v = json.loads(proc.stdout)
        if isinstance(v, dict) and v.get("receipt"):
            assert v["receipt"]["error"] is None, v
            data = {k: v[k] for k in ("block", "height", "extrinsic_hash", "finalized") if k in v}
            report["commands"].append(dict(role=role, command=" ".join(words[:2]), **data))
            print(role, *words[:2], data.get("height"), flush=True)
        return v

    finality_roles = ["operator", "finality-1", "finality-2", "finality-3"] if multi else ["operator"]
    delegate_roles = ["delegate-a", "delegate-b"] if delegated else []
    actors = {
        who: cli(who, "wallet", "create", "--unencrypted")
        for who in [*finality_roles, "owner", "miner", "validator", *delegate_roles]
    }
    hot = {who: cli(who + "/default", "wallet", "show") for who in ("owner", "miner", "validator", *delegate_roles)}

    def key(who):
        return wallets / "accounts" / who / "hotkeys" / "default" / "wallet.key"

    config = json.loads((ROOT / "packages/silt-testnet/sdk-testnet-spec.json").read_text())
    config.update(
        seats=1,
        min_signers=1,
        min_signing_stake=config["min_self_bond"],
        difficulty=600_000,
        mining_start_ms=int(time.time() * 1000),
    )
    if multi:
        config.update(seats=4, min_signers=3, min_launch_validators=4, min_signing_stake=3*config["min_self_bond"])
    raw = home / "raw.json"
    if input_spec:
        raw.write_bytes(input_spec.read_bytes())
    else:
        raw.write_text(
            docker(
                "run",
                "--rm",
                "--pull=never",
                "--network",
                "none",
                "-i",
                image,
                "silt-sdk-node",
                "build-spec",
                "--parameters",
                "/dev/stdin",
                "--runtime-wasm",
                "/usr/local/share/silt/runtime.wasm",
                input_text=json.dumps(config),
            )
        )
    if spec_copy is not None:
        spec_copy.write_bytes(raw.read_bytes())
    (home / "data").mkdir(mode=0o700)
    with ExitStack() as clean:
        docker("network", "create", "--internal", name)
        clean.callback(docker, "network", "rm", name)

        def start(label, net, opts, *cmd):
            container = name + "-" + label
            docker("run", "-d", "--pull=never", "--network", net, "--name", container, *opts, image, *cmd)
            clean.callback(docker, "rm", "-f", container)
            return container

        ns = start("ns", "none", [], "sleep", "infinity")

        mesh = FinalityMesh(home, name, name, clean, image, ns) if multi else None
        def node(label, *options, index=0):
            node_ns = mesh.ns[index] if mesh else ns
            datadir = home / (f"data-{index}" if index else "data")
            datadir.mkdir(mode=0o700, exist_ok=True)
            signer = wallets / "accounts" / finality_roles[index] / "wallet.key"

            return start(
                label,
                "container:" + node_ns,
                [
                    "-v",
                    f"{raw}:/raw:ro",
                    "-v",
                    f"{datadir}:/data",
                    "-v",
                    f"{signer}:/operator:ro",
                ],
                "silt-sdk-node",
                "--chain",
                "/raw",
                "--base-path",
                "/data",
                "--database",
                "paritydb",
                "--blocks-pruning",
                "archive",
                "--state-pruning",
                "archive",
                "--no-telemetry",
                "--no-prometheus",
                "--no-mdns",
                "--reserved-only",
                "--listen-addr",
                "/ip4/127.0.0.1/tcp/30333",
                "--rpc-methods",
                "safe",
                *(mesh.reserved(index) if mesh and mesh.peer_ids else []),
                *options,
            )

        warm = [node(f"prepare-{i}", index=i) for i in range(1,4)] if mesh else []
        first = node("bootstrap", "--mine-to", actors["operator"]["address"], "--mine-until", "4")
        wait(
            "node loopback ready",
            lambda: docker(
                "exec",
                ns,
                "python3",
                "-c",
                "import socket;socket.create_connection(('127.0.0.1',9944),1).close();print('ready')",
            ),
            45,
        )
        if mesh:
            mesh.collect_ids()
            for container in warm:
                docker("stop", "-t", "15", container)
        fixture = start_pq_rpc(clean, home, name, name, ns)
        genesis = fixture["genesis"]
        endpoint = fixture["endpoint"]
        clean.enter_context(patch.dict(os.environ, fixture["env"]))
        chain = Chain(str(wallet), endpoint, genesis)
        spec = chain.call("state_getRuntimeVersion", genesis)
        code = chain.call("state_getStorageHash", "0x3a636f6465", genesis)
        assert (spec["specName"], spec["specVersion"], code) == ("silt-pq", runtime_version, expected_code)
        report.update(
            genesis=genesis, runtime=spec["specName"], spec=spec["specVersion"], runtimeCodeHash=code
        )
        wait_for(lambda: chain.head(False)[0], lambda h: h == 4, "four mining blocks")
        docker("stop", "-t", "30", first)
        mining = node("mining", "--mine-to", actors["operator"]["address"])
        wait(
            "miner after launch",
            lambda: docker(
                "exec",
                ns,
                "python3",
                "-c",
                "import socket;socket.create_connection(('127.0.0.1',9944),1).close();print(1)",
            ),
            45,
        )
        bonds = {}
        for role in finality_roles:
            if role != "operator":
                cli("operator", "transfer", "0.19", "--to", actors[role]["address"])
            bonds[role] = cli(role, "bond", "0.15", "--yes")["block"]
        manifest = wait_for(lambda: chain.call("silt_electionManifest"), bool, "funded NPoS election")
        committee = sorted(bytes(row[0]).hex() for row in manifest["committee"])
        assert committee == sorted(actors[r]["account"] for r in finality_roles)
        manifest = cli("operator", "election")
        docker("stop", "-t", "30", mining)
        if mesh:
            for i in range(1,4):
                node(f"signer-{i}", "--election-anchor", manifest["anchor"], "--validator-key", "/operator", index=i)
        validator_node = node(
            "validator",
            "--mine-to",
            actors["operator"]["address"],
            "--election-anchor",
            manifest["anchor"],
            "--validator-key",
            "/operator",
        )
        wait(
            "validator startup",
            lambda: docker(
                "exec",
                ns,
                "python3",
                "-c",
                "import socket;socket.create_connection(('127.0.0.1',9944),1).close();print(1)",
            ),
            45,
        )
        wait("NPoS finality", lambda: chain.head()[0] > int(manifest["anchor"].split(":")[0]) + 13, 300)
        report["bootstrap"] = {
            "nodeNamespace": "network none",
            "soloNPoS": not multi,
            "committeeAccounts": committee,
            "finalityBonds": bonds,
            "anchor": manifest["anchor"],
            "bond": bonds["operator"],
        }
        if mesh:
            report["finalityMesh"] = mesh.identity_controls()
            neighbors = {}
            for peer, node_ns in zip(mesh.peer_ids, mesh.ns):
                assert local_rpc(node_ns, "system_localPeerId") == peer
                wait("three reserved neighbors", lambda: local_rpc(node_ns, "system_health")["peers"] == 3, 75)
                neighbors[peer] = 3
            report["finalityMesh"]["connectedReservedPeers"] = neighbors
        if browser_sign:
            from sdk_embedded_rpc import browser_transfer
            report["browser"] = browser_transfer(fixture, chain,
                lambda address: cli("operator", "transfer", "0.03", "--to", address, "--yes"),
                actors["owner"]["address"], runtime_version)
        else:
            report["browser"] = fixture["browser"](genesis)
        report["rpc"] = {
            "endpoint": endpoint,
            "client": "packaged native Go TLS client",
            "wrongPinRejected": True,
            "remoteProtocol": "TLS 1.3 / X25519MLKEM768 / pinned ML-DSA-65",
            "browserOperation": "signed transfer" if browser_sign else "onboarding and chain read",
        }

        def at(height):
            return chain.call("chain_getBlockHash", height)

        def q(tag, args, block=None):
            return chain.query({tag: args}, block)

        def epoch(block=None):
            return q("SubnetEpoch", {"asset": ASSET}, block)

        def account(actor):
            return list(bytes.fromhex(actor["account"]))

        for who, amount in (("owner", "1.5"), ("miner", "0.05"), ("validator", "0.05")):
            cli("operator", "transfer", amount, "--to", actors[who]["address"])
        for who in ("miner", "validator", *delegate_roles):
            cli("operator", "transfer", "0.04", "--to", hot[who]["address"])
        quote = cli("owner", "subnet", "create-cost")
        creation = cli(
            "owner",
            "subnet",
            "create",
            "JOURNEY",
            "--mode",
            "Yuma",
            "--tempo",
            str(TEMPO),
            "--permits",
            "2",
            "--yes",
        )
        netuid = creation["registration"]["netuid"]

        def schedule(block=None):
            return q("SubnetStartSchedule", {"netuid": netuid}, block)

        def neurons(block):
            return q("Neurons", {"asset": ASSET}, block)

        registered = creation["block"]
        roster = neurons(registered)
        assert len(roster) == 1 and roster[0]["uid"] == 0 and roster[0]["hotkey"] == account(hot["owner"])
        assert roster[0]["coldkey"] == account(actors["owner"])
        rule = q("Subnet", {"asset": ASSET}, registered)["subnet"]
        assert rule["registration_burn"] == quote["burn_grains"]
        for uid, who in enumerate(("miner", "validator"), 1):
            receipt = cli(who, "subnet", "register", "--netuid", netuid, "--yes")
            row = neurons(receipt["block"])[uid]
            assert (
                receipt["participant"]["uid"] == uid
                and row["coldkey"] == account(actors[who])
                and row["hotkey"] == account(hot[who])
            )
        start = cli("owner", "sudo", "start", "--netuid", netuid, "--yes")
        dormant = schedule(at(start["height"] - 1))
        assert dormant["first_emission_block"] is None and dormant["gross_emission"] == 0
        wait_for(lambda: chain.head()[0], lambda h: h > start["height"], "first eligible block")
        accrual = schedule(at(start["height"] + 1))
        assert (
            accrual["first_emission_block"] == start["height"] + 1
            and accrual["gross_emission"] == 250_000_000
        )
        report["owner"] = {
            "netuid": netuid,
            "registered": creation["height"],
            "start": start["height"],
            "burnGrains": rule["registration_burn"],
            "registrationFee": creation["receipt"]["fee"],
            "firstEligibleBlock": start["height"] + 1,
            "firstAccrualGrains": accrual["gross_emission"],
            "dormantGrossGrains": dormant["gross_emission"],
        }
        if delegated:
            cli("owner", "subnet", "set-mechanisms", "JOURNEY", "50,50", "--yes")
        else:
            cli("owner", "subnet", "schedule-commit-reveal", "JOURNEY", "--period", "1")
        owner_holding = {"asset": ASSET, "account": account(actors["owner"])}
        wait_for(
            lambda: q("Holding", owner_holding)["balance"],
            lambda b: b >= 100_000_000,
            "first owner settlement",
        )
        funding = cli(
            "owner",
            "subnet",
            "transfer-alpha",
            "JOURNEY",
            "0.1",
            "--to",
            actors["validator"]["address"],
            "--yes",
        )
        stake = cli("validator", "subnet", "stake", "JOURNEY", hot["validator"]["address"], "0.1")
        wait_for(lambda: epoch()["members"][2]["permitted"], bool, "ordinary validator permit")
        if grade_upgrade:
            return grade_upgrade(chain, ASSET, netuid, account(hot["validator"]), key("validator"), key("miner"))

        def publish_axon(ip, port, certificate_hex):
            receipt = cli(
                "miner",
                "axon",
                "set",
                "--netuid",
                netuid,
                "-H",
                "default",
                "--ip",
                ip,
                "--port",
                port,
                "--tls",
                "--certificate",
                certificate_hex,
                "--yes",
            )
            assert receipt["finalized"] and receipt["receipt"]["account"] == account(hot["miner"])
            return receipt["block"]

        if delegated:
            from sdk_delegated_grading import exercise
            with patch.dict(os.environ, {"SILT_WORKER_IMAGE": image}):
                report["delegation"] = exercise(chain, home, ASSET, netuid, cli, actors, hot, key, publish_axon,
                                                fixture["workerRpc"])
            report["payoutFinalityCertificates"] = [
                mesh.certificate(chain, report["delegation"][field]["height"], committee)
                for field in ("firstDelegatedPayout", "payout")
            ]
            report.update(scenario="delegated grading on a four-finalizer PQ subnet", passed=True)
            return report
        with patch.dict(os.environ, {"SILT_WORKER_IMAGE": image}):
            work = protected_grade(
                chain, home, ASSET, key("validator"), key("miner"), publish_axon=publish_axon
            )
        assert work["weights"] == [[1, 65535]] and work["graderUid"] == 2 and work["minerUid"] == 1
        if runtime_version >= 37:
            from grade_v37_probe import probe_new_timed
            report["newDrandGradeRejections"] = probe_new_timed(chain, key("validator"), ASSET, netuid)
        private = home / "reveal.json"
        uids = ",".join(str(u) for u, _ in work["weights"])
        weights = ",".join(str(w) for _, w in work["weights"])
        committed = cli(
            "validator",
            "weights",
            "set",
            "--netuid",
            netuid,
            "--uids",
            uids,
            "--weights",
            weights,
            "--save-reveal",
            str(private),
            "--yes",
        )
        graph = cli("owner", "subnet", "show", "--netuid", netuid, "--keys")
        by_uid = {n["uid"]: n for n in graph["neurons"]}

        def operator(uid):
            return chain.account(by_uid[uid]["staking_address"])

        def commitments(block=None):
            return q("WeightCommitments", {"asset": ASSET, "validator": operator(2)}, block)

        c = commitments(committed["block"])
        assert len(c["commits"]) == 1 and set(c["commits"][0]) == {"epoch", "hash", "height"}
        wait_for(
            commitments,
            lambda r: r["policy"]["epoch"] == c["commits"][0]["epoch"] + 1,
            "manual reveal window",
        )
        reveal = cli(
            "validator/default", "subnet", "reveal-weights", "JOURNEY", "--reveal-file", str(private), "--yes"
        )
        assert (
            epoch(reveal["block"])["members"][2]["weights"] == work["weights"]
            and not commitments(reveal["block"])["commits"]
        )
        report["work"] = work
        report["grading"] = {
            "method": "salted manual commit/reveal",
            "stakeBlock": stake["block"],
            "commit": committed["block"],
            "publicCommitFields": sorted(c["commits"][0]),
            "reveal": reveal["block"],
            "row": work["weights"],
        }
        target = operator(1)

        def paid():
            _, block = chain.head()
            p = epoch(block)["last"]
            return (
                block
                if p
                and p["through"] > reveal["height"]
                and any(who == target and m > 0 for who, m, _ in p["payouts"])
                else None
            )

        block = wait_for(paid, bool, "first scored miner payout")

        # Walk the actual settlement boundaries; multiple heads may have finalized between polls.
        def backward_until_changed(block, through):
            while True:
                parent = chain.call("chain_getHeader", block)["parentHash"]
                old = epoch(parent)["last"]
                if not old or old["through"] != through:
                    return block, parent, old
                block = parent

        settlements = []
        report["chronologicalSettlements"] = settlements
        while True:
            e = epoch(block)["last"]
            if not e:
                break
            block, parent, prev = backward_until_changed(block, e["through"])
            h = int(chain.call("chain_getHeader", block)["number"], 16)
            assert at(h) == block

            def holdings(uid, role, at_block):
                holder = account(actors[role])
                pos = q("SubnetPosition", dict(asset=ASSET, holder=holder, validator=operator(uid)), at_block)
                liquid = q("Holding", dict(asset=ASSET, account=holder), at_block)["balance"]
                return {
                    "liquid": liquid,
                    "stake": pos["stake"],
                    "deposited": int(pos["deposited"]),
                    "earned": int(pos["earned"]),
                }

            entry = {
                "block": block,
                "parent": parent,
                "height": h,
                "through": e["through"],
                "issued": e["issued"],
                "ownerReward": e["owner_reward"],
                "ownerBefore": q("Holding", owner_holding, parent)["balance"],
                "ownerAfter": q("Holding", owner_holding, block)["balance"],
            }
            owner_funding = 100_000_000 if block == funding["block"] else 0
            entry["ownerTransferOut"] = owner_funding
            parent_epoch = epoch(parent)
            entry["parentValidatorGrade"] = (
                parent_epoch["members"][2]["weights"] if len(parent_epoch["members"]) > 2 else []
            )
            for uid, role in ((1, "miner"), (2, "validator")):
                who = operator(uid)
                mining_reward, dividend = next(
                    ((m, d) for address, m, d in e["payouts"] if address == who), (0, 0)
                )
                before, after = holdings(uid, role, parent), holdings(uid, role, block)
                # Moving one's principal from liquid alpha to stake has zero net effect.
                # Exclude any transfer *into* the account in this same block before comparing to rewards.
                transfer = owner_funding if role == "validator" else 0
                credit = after["stake"] + after["liquid"] - before["stake"] - before["liquid"] - transfer
                entry[role] = {
                    "mining": mining_reward,
                    "dividend": dividend,
                    "parentBalance": before,
                    "inclusionBalance": after,
                    "externalPrincipalIn": transfer,
                    "rewardCredit": credit,
                }
            entry["totalParticipantGross"] = sum(m + d for _, m, d in e["payouts"])
            settlements.append(entry)
            if diagnostic:
                save_report(diagnostic, report)
            if prev is None:
                break
            block = parent
        settlements.reverse()
        for e in settlements:
            assert e["issued"] == e["ownerReward"] + e["totalParticipantGross"], e
            assert e["ownerAfter"] - e["ownerBefore"] + e["ownerTransferOut"] == e["ownerReward"], e
            for role in ("miner", "validator"):
                rec = e[role]
                assert rec["rewardCredit"] == rec["mining"] + rec["dividend"], (role, e)
        miner_first = next(e for e in settlements if e["miner"]["mining"] > 0)
        scored = next(
            e
            for e in settlements
            if e["through"] > reveal["height"]
            and e["parentValidatorGrade"] == work["weights"]
            and e["miner"]["mining"] > 0
        )
        report["firstPayouts"] = first_payout_summary(settlements, scored["block"])
        report["chronologicalSettlements"] = settlements
        assert chain.call("state_getStorageHash", "0x3a636f6465", miner_first["block"]) == code
        if mesh:
            first_blocks = {block for block in report["firstPayouts"].values() if isinstance(block, str)}
            report["payoutFinalityCertificates"] = [
                mesh.certificate(chain, settlement["height"], committee)
                for settlement in settlements if settlement["block"] in first_blocks
            ]
        if export_db:
            docker("stop", "-t", "45", validator_node)
            source = home / "data" / "chains" / "silt-sdk-testnet" / "paritydb"
            # Export public chain history only. The keystore and vote journal are sibling paths.
            shutil.copytree(source, export_db / "chains" / "silt-sdk-testnet" / "paritydb")
    report["passed"] = True
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wallet", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument(
        "--save-spec", type=Path, help="save the public genesis spec for an independent peer rehearsal"
    )
    parser.add_argument("--spec", type=Path, help="reuse a public practice spec from this rehearsal")
    parser.add_argument(
        "--diagnostic", type=Path, help="save observed public balances while checking settlement history"
    )
    parser.add_argument(
        "--export-observer-db", type=Path, help="export only ParityDB from the cleanly stopped practice node"
    )
    parser.add_argument("--image", default=IMAGE, help="immutable v36 or v37 operator image ID")
    parser.add_argument("--runtime-code-hash", default=CODE)
    parser.add_argument("--version", choices=(36,37), type=int, default=36)
    parser.add_argument("--multi-finality", action="store_true", help="use four independent elected validators and pairwise mTLS")
    parser.add_argument("--browser-sign", action="store_true", help="fund the installed browser wallet and verify a signed transfer")
    parser.add_argument("--delegated", action="store_true", help="exercise scoped delegated work and verify the resulting payout")
    args = parser.parse_args()
    if not args.image.startswith("sha256:") or args.version == 37 and args.runtime_code_hash == CODE:
        parser.error("provide the immutable image and matching runtime code hash")
    if args.delegated and (args.version != 37 or not args.multi_finality or args.export_observer_db):
        parser.error("--delegated requires v37 with --multi-finality and does not export a database")
    with tempfile.TemporaryDirectory(prefix="silt-journey-") as tmp:
        report = run(
            Path(tmp).resolve(),
            args.wallet.resolve(),
            args.save_spec,
            args.spec,
            args.diagnostic,
            args.export_observer_db,
            image=args.image, expected_code=args.runtime_code_hash, runtime_version=args.version,
            multi=args.multi_finality, browser_sign=args.browser_sign or args.version == 37, delegated=args.delegated,
        )
    save_report(args.output, report)
    print(json.dumps({"passed": True, "genesis": report["genesis"], "receipt": str(args.output)}))
