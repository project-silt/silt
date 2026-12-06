"""Replay the standard private payout command with its cached result and with only its original worker state."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time

LOCALNET = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(LOCALNET))
from private_worker_payout import connect, save
from sdk_wallet import Chain, require


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("network","home","wallet","output"):
        p.add_argument("--" + name, required=True, type=Path)
    p.add_argument("--private-fee-v38", type=Path, help="activate the precommitted private candidate before enrolling actors")
    args = p.parse_args()
    meta = json.loads((args.network / "network.json").read_bytes())
    require(meta["chain_id"].startswith("silt_private_") and meta["endpoint"].startswith("https://127.0.0.1:")
            and meta["transport"] == "pq-tls-v1", "loopback private launcher required")
    os.environ["SILT_RPC_CERT"] = str(args.network / meta["rpc_certificate"])
    os.environ.setdefault("SILT_PQ_RPC_BIN", str(args.wallet.with_name("silt-pq-rpc")))
    chain = Chain(str(args.wallet), meta["endpoint"], meta["genesis"])
    args.home.mkdir(mode=0o700, exist_ok=True, parents=True)
    if args.private_fee_v38:
        from worker_recovery.run import activate_candidate
        meta, chain = connect(args.network, args.wallet)
        activate_candidate(chain, meta, args.private_fee_v38, args.home)
    def run(name):
        output = args.home / name
        subprocess.run([sys.executable, "-B", LOCALNET / "private_worker_payout.py",
            "--network", args.network, "--home", args.home, "--wallet", args.wallet, "--output", output], check=True)
        return json.loads(output.read_bytes())
    first = run("first-run.json")
    def nonce_at_tip():
        return chain.query({"Account":{"account":list(bytes.fromhex(first["accounts"]["hot"]["validator"]))}})["nonce"]
    nonce = nonce_at_tip()
    again = run("retry.json")
    require(nonce_at_tip() == nonce and
            all(first[k] == again[k] for k in ("commit","reveal","commitment","work","payout")),
            "ordinary private payout rerun changed the work, economics or transaction count")
    # Simulate loss of the relay's completed output before its caller received it.
    # The original worker state, signed bundle outbox and submission journal survive.
    cached, = (args.home/"workers"/"journals").rglob("verified-worker-result.json")
    cached.rename(cached.with_name("original-verified-worker-result.json"))
    before = first["work"]["jobs"][-1]["request"]["message"]["expires"]
    while time.time() <= before:
        time.sleep(min(5, max(.1, before-time.time())))
    restored = run("restored.json")
    require(nonce_at_tip() == nonce and all(first[k] == restored[k] for k in ("commit","reveal","commitment","payout"))
            and all(first["work"][k] == restored["work"][k] for k in
                    ("bundle","jobs","verification","finalizedBeforeRound","weights"))
            and "priorRequest" in restored["work"]["restartedMiner"],
            "reconstructing the carrier output after expiry changed the signed grade or spent a nonce")
    save(args.output, dict(genesis=meta["genesis"], runtime=first["runtime"], runtimeCode=first["runtimeCode"],
        image=first["work"]["workerImage"], signedGradeSha256=hashlib.sha256(
            json.dumps(first["work"], sort_keys=True, separators=(",",":")).encode()).hexdigest(),
        bundleDigest=first["work"]["verification"], commit=first["commit"], reveal=first["reveal"],
        settlement=first["payout"]["height"], paid=first["payout"]["participants"], gradeUpdated=first["payout"]["gradeUpdated"],
        validatorNonceAfterFirst=nonce, validatorNonceAfterRetry=nonce, sameWork=True, samePayout=True,
        reconstructedAfterLostResult=True, originalExpiry=before, originalRoundCheckpoint=first["work"]["finalizedBeforeRound"],
        freshProbeCheckedAt=restored["work"]["restartedMiner"]["checkedAt"], sameJobsAndBundleAfterExpiry=True,
        matchedFinalityVotes={k:len(v) for k,v in first["payout"]["verifiedVotes"].items() if k in ("commit","prepare")}))


if __name__ == "__main__":
    main()
