"""Run the Silt payout, authenticated cold sync, and two Bittensor reference scenarios."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
FILES = {
    "silt": "verified-pq-subnet-lifecycle.json",
    "peer": "verified-v36-pq-enrolled-sync.json",
    "rpc": "verified-embedded-pq-rpc.json",
    "bittensor": "verified-bittensor-owner-miner-validator-payout.json",
    "bootstrap": "verified-bittensor-preactivation-bootstrap.json",
}


def comparison(directory):
    records = {name: json.loads((directory / path).read_bytes()) for name, path in FILES.items()}
    silt, peer, rpc = (records[key] for key in ("silt", "peer", "rpc"))
    upstream, control = records["bittensor"], records["bootstrap"]
    work = silt["work"]
    tls = work["transport"]
    assert silt["passed"] and silt["spec"] == 36
    assert silt["nodeImage"] == peer["image"] == rpc["nodeImage"] == tls["workerImage"]
    assert silt["genesis"] == peer["genesis"] == silt["browser"]["genesis"] == work["genesis"]
    assert silt["runtimeCodeHash"] == peer["runtimeCodeHash"]
    assert silt["browser"]["builtinTlsSha256"] == rpc["builtinTlsSha256"]
    assert silt["browser"]["wrongIdentityRejected"] and silt["rpc"]["wrongPinRejected"]
    for option in ("classic-key-exchange", "classic-identity"):
        assert rpc["nativeClientDowngrades"][option] == {"refused": True, "receivedApplicationBytes": 0}
    assert tls["keyAgreement"] == "X25519MLKEM768" and tls["peerCertificates"] == "ML-DSA-65"
    assert tls["enrollment"]["publishedAt"] in {call["block"] for call in silt["commands"] if call["command"] == "axon set"}
    assert tls["enrollment"]["staleEndpointAndWrongCaRejected"] and tls["plaintextWorkerPortBlocked"]
    assert work["replayRejectedAfterReopen"] and tls["wrongJobSignerRejected"]
    assert silt["grading"]["row"] == work["weights"] == [[work["minerUid"], 65535]]
    assert peer["peerAndRelayMutualTLS"] and peer["reconnected"]
    epoch = {e["block"]: e for e in silt["chronologicalSettlements"]}
    scored_hash = silt["firstPayouts"]["firstSettlementPayingScoredMiner"]
    scored = epoch[scored_hash]
    observer = peer["coldObserverPayout"]
    assert (observer["block"], observer["height"], observer["issued"]) == (scored_hash, scored["height"], scored["issued"])
    assert scored["miner"]["mining"] > 0 and scored["validator"]["dividend"] > 0
    assert observer["ownerReward"] == scored["ownerReward"]
    assert sum(m for _, m, _ in observer["payouts"]) == scored["miner"]["mining"]
    assert sum(v for _, _, v in observer["payouts"]) == scored["validator"]["dividend"]
    assert scored["parentValidatorGrade"] == work["weights"]
    assert upstream["image"] == control["image"] and upstream["chain"]["runtimeCodeHash"] == control["runtimeCodeHash"]
    assert control["noStakeOrWeightTransactionsSubmitted"]
    assert upstream["first"] == upstream["start"] + 1 and silt["owner"]["firstEligibleBlock"] == silt["owner"]["start"] + 1
    assert silt["owner"]["dormantGrossGrains"] == 0 and silt["owner"]["firstAccrualGrains"] == 250_000_000
    first = epoch[silt["firstPayouts"]["owner"]]
    assert first["miner"]["rewardCredit"] > 0 and first["validator"]["rewardCredit"] > 0
    assert control["creditedAlphaAtomic"]["owner"] > 0 and control["creditedAlphaAtomic"]["miner"] == control["creditedAlphaAtomic"]["validator"] == 0
    funded = upstream["payouts"]["validatorDeposit"]
    assert funded["after"]["block"] == upstream["participants"]["validator"]["stake"]["block_hash"]
    for role in ("owner", "miner", "validator"):
        payment = upstream["payouts"][role]
        assert payment["after"]["height"] == payment["before"]["height"] + 1
        assert payment["after"]["stake"] - payment["before"]["stake"] == payment["creditedAlphaAtomic"] > 0
    return {
        "scope": "Disposable v36 Silt owner, miner and subnet validator, compared with the pinned Subtensor localnet.",
        "siltNodeImage": silt["nodeImage"], "siltGenesis": silt["genesis"], "siltRuntimeCodeHash": silt["runtimeCodeHash"],
        "scoredSettlement": {"height": scored["height"], "block": scored_hash, "issuedAtomicAlpha": scored["issued"],
                             "ownerCut": scored["ownerReward"], "minerIncome": scored["miner"]["mining"],
                             "validatorDividend": scored["validator"]["dividend"]},
        "coldObserverFinalizedPayout": True,
        "siltFirstCreditHeights": {key: epoch[silt["firstPayouts"][key]]["height"]
                                   for key in ("owner", "miner", "validator", "validatorDividend")},
        "bittensorRuntime": upstream["chain"], "bittensorPreactivationControlCredits": control["creditedAlphaAtomic"],
        "firstSettlementDifference": "With all three UIDs enrolled and no initial stake or grades, Silt paid the enrolled UIDs. The reference credited only the owner.",
        "evidence": {path: hashlib.sha256((directory / path).read_bytes()).hexdigest() for path in FILES.values()},
    }


def candidate_comparison(directory):
    """Cross-check the v37 payout with independently collected local-chain receipts."""
    def load(name):
        return json.loads((directory / name).read_bytes())

    silt = load("verified-pq-subnet-lifecycle-v37-multi.json")
    peer = load("verified-v37-pq-enrolled-sync.json")
    old_wallet = load("verified-v36-browser-signing.json")
    migration = load("verified-v37-grade-upgrade.json")
    upstream = load("verified-bittensor-miner-credit-and-grade.json")
    control = load("verified-bittensor-preactivation-bootstrap.json")
    assert silt["passed"] and silt["spec"] == 37 and old_wallet["spec"] == 36
    assert silt["genesis"] == peer["genesis"] == silt["work"]["genesis"]
    assert silt["runtimeCodeHash"] == peer["runtimeCodeHash"] == migration["v37Code"]
    assert silt["nodeImage"] == peer["image"] == migration["v37Image"] == silt["work"]["transport"]["workerImage"]
    for run in (old_wallet, silt):
        wallet = run["browser"]
        tx = wallet["transfer"]
        assert wallet["genesis"] == run["genesis"] and wallet["wrongIdentityRejected"]
        assert wallet["assetInventorySha256"] and wallet["inventoriedAssets"] > 0
        assert (tx["specName"], tx["specVersion"], tx["transactionVersion"]) == ("silt-pq", run["spec"], 1)
        before, after = tx["senderBalances"]
        assert after["nonce"] == before["nonce"] + 1 and before["free"] - after["free"] == tx["amount"] + int(tx["fee"])
        before, after = tx["recipientBalances"]
        assert after["free"] - before["free"] == tx["amount"] > 0 and tx["error"] is None
    assert migration["pendingUnchangedAtUpgrade"] and migration["pendingCleared"]
    assert migration["legacyCommit"]["height"] < migration["upgrade"]["height"] < migration["relay"]["height"]
    rejected = silt["newDrandGradeRejections"]
    assert rejected["genesis"] == silt["genesis"] and rejected["futureSaltedCommitAdmissible"]
    assert len(rejected["checks"]) == 8
    assert all(v["taggedQueueResult"] == "0x010000" and v["poolRejected"] for v in rejected["checks"].values())

    committee = set(silt["bootstrap"]["committeeAccounts"])
    assert len(committee) == 4
    mesh = silt["finalityMesh"]
    directions = {tuple(route) for route in mesh["authenticatedDirectedRoutes"]}
    endpoints = {src for src, dest in directions}
    assert len(endpoints) == 4 and directions == {(src, dest) for src in endpoints for dest in endpoints if src != dest}
    assert mesh["classicalKeyExchangeRejected"] and mesh["classicalSignatureRejected"] and mesh["wrongPeerLeafRejected"]
    worker = silt["work"]["transport"]
    assert (worker["keyAgreement"], worker["peerCertificates"]) == ("X25519MLKEM768", "ML-DSA-65")
    assert worker["wrongJobSignerRejected"] and worker["plaintextWorkerPortBlocked"] and silt["rpc"]["wrongPinRejected"]
    first = silt["firstPayouts"]
    heights = {}
    for proof in silt["payoutFinalityCertificates"]:
        block = proof["block"]
        wire = base64.b64decode(proof["scaleCertificateBase64"], validate=True)
        assert hashlib.sha256(wire).hexdigest() == proof["certificateSha256"]
        for votes in (proof["preparers"], proof["committers"]):
            assert 3 <= len(set(votes)) and set(votes) <= committee
        witnesses = proof["independentFinalizedObservations"]
        assert len({n["peer"] for n in witnesses}) == 4 and all(n["finalizedBlock"] == block for n in witnesses)
        assert proof["alteredSignatureRejected"] and proof["wrongPhaseRejected"]
        heights[block] = proof["height"]
    scored = first["firstSettlementPayingScoredMiner"]
    cold = peer["coldObserverPayout"]
    assert all(first[role] in heights for role in ("owner", "miner", "validator", "validatorDividend"))
    assert heights[first["miner"]] < heights[scored] == cold["height"] and cold["block"] == scored
    assert peer["peerAndRelayMutualTLS"] and peer["directSshListenerUnavailable"] and peer["reconnected"]
    assert silt["grading"]["row"] == silt["work"]["weights"] == [[silt["work"]["minerUid"], 65535]]
    payment = next(row for row in silt["chronologicalSettlements"] if row["block"] == scored)
    assert payment["parentValidatorGrade"] == silt["grading"]["row"]
    assert payment["issued"] == cold["issued"] and payment["ownerReward"] == cold["ownerReward"]
    payouts = upstream["payouts"]
    row = payouts["gradeAtFirstMinerCredit"]
    miner = payouts["miner"]
    assert miner["after"]["block"] == row["rowFirstVisibleBlock"] == row["payoutBlock"]
    assert miner["before"]["stake"] == 0 and row["atParent"] == []
    assert row["atPayment"] == [[upstream["participants"]["miner"]["uid"], 65535]]
    for matched in (control, control["precedingIndependentRun"]):
        credit = matched["creditedAlphaAtomic"]
        assert credit["owner"] > 0 and credit["miner"] == credit["validator"] == 0
    return dict(siltGenesis=silt["genesis"], siltCode=silt["runtimeCodeHash"], siltImage=silt["nodeImage"],
                firstMinerCredit=heights[first["miner"]], firstGradedMinerPayout=heights[scored],
                finalizedPayout=scored, independentFinalityNodes=len(committee),
                bittensorSpec=upstream["chain"]["specVersion"], bittensorFirstMinerCredit=miner["after"]["height"],
                bittensorGradeFirstVisible=row["rowFirstVisibleAt"], bittensorMinerAlphaAtomic=miner["creditedAlphaAtomic"])


def delegated_comparison(directory):
    """Link the packaged node, worker grants, finalized grades and actual alpha credits."""
    def load(name):
        return json.loads((directory / name).read_bytes())

    node = load("verified-v37-packaged-node-isolation.json")
    wheel = load("verified-v37-installed-delegation-cli.json")["wheel"]
    bt = load("verified-bittensor-delegated-payout.json")
    operations = bt["operations"]
    assert node["passed"] and node["isolated"]["runtime"] == 37 and node["isolated"]["peers"] == 0
    assert set(node["rejected"]) == {"bridge", "peer-listen4", "peer-listen6", "public-address",
                                      "bootnode", "reserved", "rpc", "metrics"}
    assert all(test["exitCode"] != 0 for test in node["rejected"].values())
    assert bt["spec"] == 499
    assert bt["scope"]["referenceAccountSignatures"] == "sr25519" and bt["scope"]["mainnet"] is False
    a, b = (bt["accounts"][key]["hot"] for key in ("first", "second"))
    for name, old, new in (("grantPrimary", None, a), ("replacePrimary", a, b), ("revokeLane0", b, None),
                           ("grantSecondary", None, b), ("revokeLane1", b, None)):
        op = operations[name]
        assert (op["before"], op["after"]) == (old, new)
    for name in ("wrongLane", "replacedDelegateDenied", "revokedDeniedLane0", "revokedDeniedLane1"):
        assert operations[name]["transaction"]["error"]["name"] == "NotMechWeightDelegate"
    final = operations["settlementAfterRevocation"]
    assert all(operations[f"revokeLane{i}"]["height"] < final["after"]["height"] for i in (0, 1))
    expected = [[1, 65535]]
    assert final["after"]["rows"] == [expected, expected]
    for settlement in (operations["firstMinerReward"], final):
        before, after, credits = (settlement[k] for k in ("before", "after", "creditedAlphaAtomic"))
        assert after["height"] == before["height"] + 1 and after["epoch"] > before["epoch"]
        assert all(credits[k] == after["stake"][k] - before["stake"][k] for k in credits)
        assert all(credits[k] > 0 for k in ("owner", "miner", "validator")) and credits["first"] == credits["second"] == 0

    def check_work(work):
        tls = work["transport"]
        assert work["weights"] == expected
        assert (tls["protocol"], tls["keyAgreement"], tls["peerCertificates"]) == ("TLS 1.3", "X25519MLKEM768", "ML-DSA-65")
        assert all(tls[k] for k in ("classicalOnlyKeyAgreementRejected", "classicalOnlySignatureRejected",
                                    "wrongJobSignerRejected", "plaintextWorkerPortBlocked"))

    for key in ("primaryWork", "secondaryWork"):
        check_work(operations[key])
    results = {}
    for label, name in (("checkout", "verified-v37-delegated-grading.json"),
                        ("installed", "verified-v37-delegated-grading-wheel.json")):
        silt = load(name)
        assert silt["passed"] and silt["spec"] == 37 and silt["nodeImage"] == node["image"]
        assert silt["runtimeCodeHash"] == node["isolated"]["code"]
        committee = set(silt["bootstrap"]["committeeAccounts"])
        assert len(committee) == 4 and len(silt["finalityMesh"]["authenticatedDirectedRoutes"]) == 12
        assert silt["rpc"]["wrongPinRejected"] and silt["finalityMesh"]["classicalSignatureRejected"]
        d = silt["delegation"]
        for key in ("wrongMechanism", "replacedSigner", "revokedSigner"):
            denied = d[key]["chain"]
            assert "weight delegate" in denied["dispatchError"] and denied["feePaidBySigner"] > 0
        stale = d["stalePrimary"]
        assert stale["storedWeights"] == expected and stale["rowAge"] > stale["activityCutoff"]
        assert stale["minerIncentive"] == 0
        for work, lane, actor in ((d["firstWorker"], 0, "delegate-a"), (d["replacementWorker"], 1, "delegate-b")):
            check_work(work)
            grant = work["gradingGrant"]
            assert (grant["mechanism"], grant["grantorHotkey"], grant["delegateHotkey"]) == (lane, d["grantor"], d["delegates"][actor])
            assert work["staleGrantAnswerRejectedByGrader"]
            assert work["transport"]["workerImage"] == node["image"] and work["transport"]["staleGrantJobRejectedByMiner"]
        for key, actor in (("primaryGrant", "delegate-a"), ("replacement", "delegate-b"), ("secondaryGrant", "delegate-b")):
            assert d[key]["verified"]["delegate"] == d["delegates"][actor]
        for key in ("primaryRevoke", "secondaryRevoke"):
            assert d[key]["verified"]["delegate"] is None
        assert d["replacementReveal"]["effectiveRow"] == d["secondaryReveal"]["effectiveRow"] == expected
        proofs = {p["block"]: p for p in silt["payoutFinalityCertificates"]}
        for key in ("firstDelegatedPayout", "payout"):
            payout = d[key]
            proof = proofs[payout["block"]]
            assert proof["height"] == payout["height"] and proof["alteredSignatureRejected"]
            observations = proof["independentFinalizedObservations"]
            assert len({o["peer"] for o in observations}) == 4 and all(o["finalizedBlock"] == payout["block"] for o in observations)
            assert payout["owner"]["after"] - payout["owner"]["before"] == payout["owner"]["reward"] > 0
            assert all(p["after"] - p["before"] == p["mining"] + p["dividend"] > 0 for p in payout["participants"].values())
            assert all(p["reward"] == 0 for p in payout["delegates"].values())
            assert all(lane["rowAge"] <= lane["activityCutoff"] and lane["minerReward"] > 0 for lane in payout["lanes"].values())
        results[label] = dict(genesis=silt["genesis"], firstGradedPayout=d["firstDelegatedPayout"]["height"],
                              bothLanesPaid=d["payout"]["height"])
        if label == "installed":
            assert silt["cli"]["source"] == "installed CLI" and silt["walletBinarySha256"] == wheel["helperSha256"]["silt-wallet"]
        later = d["payoutAfterRevocation"]
        assert max(d[k]["height"] for k in ("primaryRevoke", "secondaryRevoke")) < later["height"]
        assert all(later["lanes"][str(i)]["grantorRow"] == expected for i in (0, 1))
        assert later["participants"]["miner"]["mining"] > 0 and later["participants"]["validator"]["dividend"] > 0
        assert all(p["reward"] == 0 for p in later["delegates"].values())
        certificate = later["certificate"]
        for phase in ("commit", "prepare"):
            signers = set(certificate[phase])
            assert len(signers) >= 3 and signers <= committee
        assert hashlib.sha256(base64.b64decode(certificate["scaleCertificateBase64"], validate=True)).hexdigest() == certificate["certificateSha256"]
        results[label]["payoutAfterRevocation"] = later["height"]
    return dict(image=node["image"], silt=results, bittensorSpec=bt["spec"], bittensorGenesis=bt["genesis"],
                bittensorFirstGradedPayout=operations["firstMinerReward"]["after"]["height"],
                bittensorPayoutAfterRevocation=final["after"]["height"])


def run_all(args):
    out = args.output_dir.resolve()
    out.mkdir(exist_ok=False)
    interpreter = sys.executable
    def run(script, *flags, stdout=None):
        subprocess.run([interpreter, HERE / script, *flags], check=True, stdout=stdout)
    with tempfile.TemporaryDirectory(prefix="silt-pq-parity-") as folder:
        tmp = Path(folder).resolve()
        raw = tmp / "chain.json"
        db = tmp / "observer"
        run("sdk_pq_lifecycle.py", "--wallet", args.wallet.resolve(), "--output", out / FILES["silt"],
            "--save-spec", raw, "--export-observer-db", db)
        run("sdk_pq_enrolled_sync.py", "--raw-spec", raw, "--lifecycle", out / FILES["silt"],
            "--seed-db", db / "chains/silt-sdk-testnet/paritydb", "--output", out / FILES["peer"])
        image = json.loads((out / FILES["silt"]).read_bytes())["nodeImage"]
        with (out / FILES["rpc"]).open("w") as stream:
            run("sdk_embedded_rpc.py", "--image", image, stdout=stream)
        for role, flag in (("bittensor", "--payout"), ("bootstrap", "--bootstrap-only")):
            run("siltcli_checks/bittensor_reference.py", "--btcli", args.btcli, "--sdk-python", args.sdk_python,
                flag, "--output", out / FILES[role])
    return out


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(dest="action", required=True)
    run = actions.add_parser("run", help="use a new output directory and disposable local chains")
    run.add_argument("--wallet", type=Path, required=True, help="native v36 Silt wallet binary")
    run.add_argument("--btcli", default="btcli")
    run.add_argument("--sdk-python", required=True, help="reference Bittensor SDK interpreter")
    run.add_argument("--output-dir", type=Path, required=True)
    check = actions.add_parser("check", help="verify the linkage of previously saved rehearsal results")
    check.add_argument("directory", type=Path, default=HERE, nargs="?")
    candidate = actions.add_parser("check-v37", help="verify the saved v37 quorum, cold relay, wallet and Bittensor results")
    candidate.add_argument("directory", type=Path, default=HERE, nargs="?")
    delegated = actions.add_parser("check-delegation", help="verify the packaged v37 node and both local-chain delegation receipts")
    delegated.add_argument("directory", type=Path, default=HERE, nargs="?")
    opts = parser.parse_args()
    directory = run_all(opts) if opts.action == "run" else opts.directory
    verify = {"check-v37": candidate_comparison, "check-delegation": delegated_comparison}.get(opts.action, comparison)
    print(json.dumps(verify(directory), indent=2))
