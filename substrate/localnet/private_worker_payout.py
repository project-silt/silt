"""Run a Stocktensor miner and validator through settlement on the default private launcher."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
from urllib.parse import urlsplit

from personal_rehearsal import wait_for
from sdk_graded_work import ROOT, Chain
from sdk_wallet import extrinsic_bytes, local, require
from signature_rehearsal.run import verify_checkpoint_proof
from silt_cli_status import consensus

SYMBOL = "STOCK"
ASSET = list(SYMBOL.encode("ascii"))
V38_CODE = "0x71a71b69c0fe3d10e01426b54dd2e171ed142b4bb53eb42d936ea7941312e8b6"


def save(path, record):
    temporary = path.with_suffix(".new")
    temporary.write_text(json.dumps(record, indent=2) + "\n")
    temporary.replace(path)


def finalized(tx):
    assert tx["finalized"] and tx["receipt"]["error"] is None, tx
    return {k: tx[k] for k in ("height", "block", "extrinsic_hash")}


def cli(words, **kwargs):
    proc = subprocess.run([str(w) for w in words], capture_output=True, text=True, timeout=240, **kwargs)
    if proc.returncode:
        raise RuntimeError(proc.stderr.strip() or proc.stdout.strip())
    return json.loads(proc.stdout)


def setup(network, home, chain):
    """Retain the finalized setup so a worker implementation can be tested on the same roster."""
    cache = home / "participants.json"
    if cache.exists():
        data = json.loads(cache.read_bytes())
        require(data["genesis"] == chain.genesis, "wallet directory belongs to another private chain")
        return data
    require(chain.query({"Netuid": {"asset": ASSET}}, chain.head()[1]) is None,
            "use a fresh private chain or the wallet directory that registered STOCK")

    def siltcli(role, *args):
        return cli([os.environ.get("SILT_CHECK_CLIENT", ROOT / "siltcli"), "--json", "--home", home / "wallets", "--rpc", chain.endpoint,
                    "--genesis", chain.genesis, "--wallet-bin", chain.wallet, "-w", role, *args])

    actors, hot, operations = {}, {}, {}
    for role in ("owner", "miner", "validator"):
        actors[role] = siltcli(role, "wallet", "create", "--unencrypted")
        hot[role] = siltcli(role + "/default", "wallet", "show")
    meta = json.loads((network / "network.json").read_bytes())
    amount = int(siltcli("owner", "subnet", "create-cost")["burn_grains"]) + 150_000_000
    def balances():
        parent = chain.head()[1]
        return {name: chain.query({"Account": {"account": list(bytes.fromhex(meta["nodes"][name]["account"]))}}, parent)["free"]
                for name in ("v1", "v2", "v3", "v4")}

    candidates = wait_for(balances, lambda funds: max(funds.values()) >= amount + 200_000_000,
                          "private operator funding for subnet registration")
    sponsor = max(candidates, key=candidates.get)
    for who, wallet, grains in (("owner", actors, amount), ("miner", actors, 50_000_000),
                                ("validator", actors, 50_000_000), ("miner", hot, 40_000_000),
                                ("validator", hot, 40_000_000)):
        value = f"{grains // 10**9}.{grains % 10**9:09}"
        funded = cli([ROOT / "silt-testnet", "cli", "--node", sponsor, "--", "--json",
                      "transfer", value, "--to", wallet[who]["address"], "--yes"],
                     env={**os.environ, "SILT_TESTNET_HOME": str(network)})
        require(funded.get("state") == "finalized" or funded.get("finalized"), "funding did not finalize")

    created = siltcli("owner", "subnet", "create", SYMBOL, "--mode", "Yuma", "--tempo", "12", "--permits", "2", "--yes")
    operations["registerSubnet"] = finalized(created)
    netuid = created["registration"]["netuid"]
    for uid, role in enumerate(("miner", "validator"), 1):
        tx = siltcli(role, "subnet", "register", "--netuid", netuid, "--yes")
        assert tx["participant"]["uid"] == uid
        operations["register" + role.title()] = finalized(tx)
    operations["start"] = finalized(siltcli("owner", "sudo", "start", "--netuid", netuid, "--yes"))
    operations["protectGrades"] = finalized(siltcli("owner", "subnet", "schedule-commit-reveal", SYMBOL, "--period", "1", "--yes"))
    owner = list(bytes.fromhex(actors["owner"]["account"]))
    wait_for(lambda: chain.query({"Holding": {"asset": ASSET, "account": owner}})["balance"],
             lambda balance: balance >= 100_000_000, "first owner bootstrap credit")
    operations["fundValidator"] = finalized(siltcli("owner", "subnet", "transfer-alpha", SYMBOL, "0.1",
                                                     "--to", actors["validator"]["address"], "--yes"))
    operations["stake"] = finalized(siltcli("validator", "subnet", "stake", SYMBOL, hot["validator"]["address"], "0.1", "--yes"))
    wait_for(lambda: chain.query({"SubnetEpoch": {"asset": ASSET}})["members"][2]["permitted"], bool, "validator permit")
    data = dict(genesis=chain.genesis, netuid=netuid, operations=operations,
                cold={role: v["account"] for role, v in actors.items()}, hot={role: v["account"] for role, v in hot.items()})
    save(cache, data)
    return data


def settle(chain, participants, reveal, weights, home):
    def query(tag, block, **kwargs):
        return chain.query({tag: {"asset": ASSET, **kwargs}}, block)

    state = query("SubnetEpoch", reveal["block"])
    deadline = state["through"] + state["config"]["tempo"]
    wait_for(lambda: chain.head()[0], lambda h: h >= deadline, "first settlement after the grade")
    block = chain.call("chain_getBlockHash", deadline)
    body = chain.call("chain_getBlock", block)
    parent = body["block"]["header"]["parentHash"]
    settled = query("SubnetEpoch", block)["last"]
    member = query("SubnetEpoch", parent)["members"][2]
    assert settled["through"] == deadline and member["weights"] == weights
    roster = {n["uid"]: n for n in query("Neurons", parent)}
    rewards = {bytes(who).hex(): (mined, dividend) for who, mined, dividend in settled["payouts"]}
    records = {}
    for role, uid in (("owner", 0), ("miner", 1), ("validator", 2)):
        cold = list(bytes.fromhex(participants["cold"][role]))
        neuron = roster[uid]
        assert neuron["hotkey"] == list(bytes.fromhex(participants["hot"][role])) and neuron["coldkey"] == cold
        operator = neuron["account"]
        mining, dividend = rewards.get(bytes(operator).hex(), (0, 0))

        def balance(at):
            return (query("Holding", at, account=cold)["balance"]
                    + query("SubnetPosition", at, holder=cold, validator=operator)["stake"])

        before, after = balance(parent), balance(block)
        owner_reward = settled["owner_reward"] if role == "owner" else 0
        assert after - before == mining + dividend + owner_reward, role
        records[role] = dict(uid=uid, before=before, after=after, mining=mining, dividend=dividend, ownerReward=owner_reward)
    assert records["owner"]["ownerReward"] > 0 and records["miner"]["mining"] > 0 and records["validator"]["dividend"] > 0
    assert sum(r["after"] - r["before"] for r in records.values()) == settled["issued"]
    proof, = [extrinsic_bytes(data) for engine, data in body["justifications"] if extrinsic_bytes(engine) == b"SILT"]
    committee = consensus(chain, parent)
    assert len(committee["committee"]) == 4
    with tempfile.TemporaryDirectory(dir=home) as proofdir:
        votes = verify_checkpoint_proof(chain.genesis, deadline, block, parent, "0x" + proof.hex(), committee, Path(proofdir))
    assert all(len(votes[p]) >= 3 and set(votes[p].values()) == {65} for p in ("prepare", "commit"))
    return dict(block=block, parent=parent, height=deadline, issued=settled["issued"], participants=records,
                grade=weights, gradeUpdated=member["updated"], certificateSha256=hashlib.sha256(proof).hexdigest(),
                certificateBase64=base64.b64encode(proof).decode("ascii"), committee=committee, verifiedVotes=votes)


def connect(network, wallet):
    require(__debug__, "the rehearsal requires Python assertions enabled")
    meta = json.loads((network / "network.json").read_bytes())
    endpoint = urlsplit(meta["endpoint"])
    require(meta["ready"] and meta["chain_id"].startswith("silt_private_") and endpoint.scheme == "https"
            and endpoint.hostname in ("127.0.0.1", "localhost", "::1"), "use the default private launcher's local PQ RPC")
    raw = (network / "chain.json").read_bytes()
    require(hashlib.sha256(raw).hexdigest() == meta["raw_sha256"], "private genesis specification changed")
    require(meta.get("transport") == "pq-tls-v1", "expected the authenticated private network profile")
    certificate = network / meta["rpc_certificate"]
    require(hashlib.sha256(certificate.read_bytes()).hexdigest() == meta["transport_pins"]["observer:rpc"],
            "observer RPC certificate differs from the saved pin")
    os.environ["SILT_RPC_CERT"] = str(certificate)
    bundled_rpc = wallet.with_name("silt-pq-rpc")
    if bundled_rpc.is_file():
        os.environ.setdefault("SILT_PQ_RPC_BIN", str(bundled_rpc))
    return meta, Chain(str(wallet), meta["endpoint"], meta["genesis"])


def run(network, home, wallet, prepare_only=False):
    meta, chain = connect(network, wallet)
    at = chain.head()[1]
    version = chain.call("state_getRuntimeVersion", at)
    candidate = (version["specVersion"] == 38 and meta.get("private_fee_candidate") == V38_CODE
                 and chain.call("state_getStorageHash", "0x3a636f6465", at) == V38_CODE)
    require(version["specName"] == "silt-pq" and (version["specVersion"] == 37 or candidate),
            "expected private v37 or the launcher's hash-pinned v38 fee candidate")
    participants = setup(network, home, chain)
    if prepare_only:
        return participants

    from stocktensor_pq import attest_grade, run_round
    netuid = participants["netuid"]
    keys = {role: home / "wallets" / "accounts" / role / "hotkeys" / "default" / "wallet.key" for role in ("miner", "validator")}
    worker_rpc = dict(network=meta["docker_network"], endpoint=meta["docker_endpoint"], gateway_image=meta["transport_image"],
                      certificate=network / meta["rpc_certificate"])
    if os.environ.get("SILT_WORKER_PQ_RPC_BIN"):
        worker_rpc["client"] = os.environ["SILT_WORKER_PQ_RPC_BIN"]
    workers = home / "workers"
    workers.mkdir(mode=0o700, exist_ok=True)
    work = run_round(chain, workers, ASSET, keys["validator"], keys["miner"], worker_rpc=worker_rpc)
    weights = work["weights"]
    assert (work["minerUid"], work["graderUid"], weights) == (1, 2, [[1, 65535]])
    from stocktensor_grade_delivery import deliver_grade
    from stocktensor_pq import IMAGE
    from sdk_docker import docker
    verifier = docker("image", "inspect", "--format", "{{.Id}}", os.environ.get("SILT_STOCKTENSOR_IMAGE", IMAGE))
    delivery = deliver_grade(chain, keys["validator"], work, home / "grade-publication", verifier_image=verifier)
    commit, reveal = delivery["commit"], delivery["reveal"]
    attestation = attest_grade(chain, keys["validator"], work, reveal)
    payout = settle(chain, participants, reveal, weights, home)
    assert payout["gradeUpdated"] == commit["height"]
    return dict(scenario="Stocktensor authenticated miner and validator on default private launcher",
                genesis=chain.genesis, runtime=version["specVersion"], nodeImage=meta["image"],
                runtimeCode=chain.call("state_getStorageHash", "0x3a636f6465", reveal["block"]),
                launcherRoles=sorted(meta["nodes"]), launcherTransport=meta["transport"],
                cli="installed" if os.environ.get("SILT_CHECK_CLIENT") else "checkout",
                walletSha256=hashlib.sha256(wallet.read_bytes()).hexdigest(),
                accounts=participants, work=work, commit=commit,
                commitment=delivery["commitment"], reveal=reveal, gradeAttestation=attestation,
                payout=payout)


def verify_receipt(receipt, wallet):
    """Replay the worker signatures, scoring, finalized-grade attestation, and payout certificate offline."""
    require(__debug__, "the receipt verifier requires Python assertions enabled")
    from stocktensor_pq import IMAGE, verify_archive, verify_restart
    from docker_handoff import docker
    work = receipt["work"]
    image = docker("image", "inspect", "--format", "{{.Id}}", os.environ.get("SILT_STOCKTENSOR_IMAGE", IMAGE))
    require(image == work["workerImage"], "use the original locally built Stocktensor image for replay")
    assert verify_archive(work, image) == work["verification"]
    if "restartedMiner" in work:
        verify_restart(work, str(wallet))
    accounts, scope, reveal = receipt["accounts"], work["scope"], receipt["reveal"]
    statement = dict(domain="silt/stocktensor/finalized-grade/v1", genesis=receipt["genesis"],
                     netuid=accounts["netuid"], validator=accounts["hot"]["validator"], miner=accounts["hot"]["miner"],
                     weights=work["weights"], bundleHash=work["verification"], height=reveal["height"],
                     block=reveal["block"], extrinsic=reveal["extrinsic_hash"])
    attestation = receipt["gradeAttestation"]
    assert statement == attestation["statement"] and all(scope[k] == statement[k] for k in ("genesis","netuid","validator","miner"))
    canonical = json.dumps(statement, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()
    packet = attestation["packet"]
    assert packet["message"] == dict(genesis=scope["genesis"].removeprefix("0x"), netuid=scope["netuid"],
                                     validator=scope["validator"], miner=scope["miner"],
                                     challenge=hashlib.sha256(statement["domain"].encode()).hexdigest(), expires=1,
                                     job_sha256=hashlib.sha256(canonical).hexdigest(), result_sha256=None)
    assert local(str(wallet), "work-verify", data=packet)["account"] == scope["validator"]
    payout = receipt["payout"]
    proof = base64.b64decode(payout["certificateBase64"], validate=True)
    assert hashlib.sha256(proof).hexdigest() == payout["certificateSha256"] and payout["grade"] == work["weights"]
    assert receipt["commit"]["height"] < reveal["height"] < payout["height"] and len(payout["committee"]["committee"]) == 4
    assert payout["gradeUpdated"] == receipt["commit"]["height"]
    with tempfile.TemporaryDirectory() as temp:
        votes = verify_checkpoint_proof(receipt["genesis"], payout["height"], payout["block"], payout["parent"],
                                        "0x" + proof.hex(), payout["committee"], Path(temp))
    assert votes == payout["verifiedVotes"]
    actors = payout["participants"]
    assert actors["miner"]["mining"] > 0 and actors["validator"]["dividend"] > 0 and actors["owner"]["ownerReward"] > 0
    assert all(v["after"] - v["before"] == v["mining"] + v["dividend"] + v["ownerReward"] for v in actors.values())
    assert sum(v["after"] - v["before"] for v in actors.values()) == payout["issued"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--verify-receipt", type=Path, help="replay a saved public receipt with the local worker image")
    parser.add_argument("--network", type=Path, help="disposable private launcher's SILT_TESTNET_HOME")
    parser.add_argument("--home", type=Path, help="separate private directory for the rehearsal wallets")
    parser.add_argument("--wallet", type=Path, required=True)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--prepare-only", action="store_true", help="provision and verify the registered participants")
    args = parser.parse_args()
    os.umask(0o077)
    if args.verify_receipt:
        verify_receipt(json.loads(args.verify_receipt.read_bytes()), args.wallet)
        print("Verified the work and grade signatures, recorded payout arithmetic, and finality signatures against the recorded committee.")
        raise SystemExit(0)
    if not (args.home and args.network and args.output):
        parser.error("provide --network, --home and --output for a private network rehearsal")
    args.home.mkdir(mode=0o700, parents=True, exist_ok=True)
    result = run(args.network.resolve(), args.home.resolve(), args.wallet.resolve(), args.prepare_only)
    save(args.output, result)
    print(json.dumps({"genesis": result["genesis"], "receipt": str(args.output)}))
