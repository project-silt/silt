"""Read the closed v44 rehearsal database and reconcile issuance, escrow and all voter balances."""
import argparse
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import struct

from bonded_audit import sdk, proof_rows
from bonded_wire import batch, vector
from bonded_cutoff_sdk import ROSTER, CREDITS, next_roster, credits

FREE = "0x0934b225d29c10c315cd2a2b1fea992b8706b3fd1947e099ac3e314b0d215d82"
DELAY = "0x" + "0d5ae719025db3675a23edc92e2a5c3f" * 2
KEYS = {
    "pow":"0x0934b225d29c10c315cd2a2b1fea992b39332779dcbc0da0a27c43b0d77b34d7",
    "pos":"0x0934b225d29c10c315cd2a2b1fea992b614683d28b2aea356603815a2875a31b",
    "totals":"0xb2e33f60c174ac12e7b4c0ddbb3d5f588cf23996a1fc0e14f9f3c78860361403",
    "escrow":"0x"+"bf45b86da5cf19163730bb4956b5249c"*2,
    "bonds":"0x"+"050bf48a5eb8beaeba57def0825971c4"*2,
    "unassigned":"0x"+"334a18c2955378167476826898e2ca7c"*2,
}

def query(rpc, keys, tip):
    response, = rpc("state_queryStorageAt", list(keys), tip)
    assert response["block"] == tip
    return {k: bytes.fromhex(v[2:]) if v else b"" for k,v in response["changes"]}

def audit(work, binary, receipt):
    result = []
    with ExitStack() as stack:
        rpc = sdk(stack, work.resolve(), binary.resolve())
        start = receipt["disagreementHeight"]
        state = rpc("chain_getBlockHash", start-1)
        names = sorted(next_roster(bytes.fromhex(rpc("state_getStorage",ROSTER,state)[2:])))
        assert len(names) == 100
        free_keys = {n:FREE+hashlib.blake2b(bytes.fromhex(n),digest_size=16).hexdigest()+n for n in names}
        for row in receipt["blocks"]:
            tip, h = row["hash"], row["height"]
            assert rpc("chain_getBlockHash", h) == tip
            delayed = rpc("state_getKeysPaged",DELAY,4,None,tip)
            assert len(delayed) == min(2,h-400001)
            values = query(rpc,[*KEYS.values(),*delayed,*free_keys.values()],tip)
            def number(wire):return int.from_bytes(wire,"little")
            def field(name):return number(values[KEYS[name]])
            held = sum(struct.unpack("<6Q",values[KEYS["totals"]])[2:]) + field("bonds") + field("unassigned")
            origin, current = struct.unpack("<IQ",values[KEYS["escrow"]])
            assert origin == h
            queued = sum(number(values[k]) for k in delayed)
            supply = field("pow")+field("pos")
            assert held+current+queued == supply
            free = {n:number(values[k]) for n,k in free_keys.items()}
            item = {"height":h,"supplyGrains":supply,"currentEscrowGrains":current,"delayedEscrowGrains":queued}
            if h >= start+3:
                paid = credits(bytes.fromhex(rpc("state_getStorage",CREDITS,tip)[2:]),h)
                assert all(free[n]-previous[n] == paid.get(n,0) for n in names)
                item.update(balancesChecked=100,recipients=len(paid),rewardGrains=sum(paid.values()),
                            supplementalVoterRewardGrains=paid.get(names[49],0))
            previous = free
            result.append(item)
        tip = receipt["blocks"][-1]["hash"]
        def certificate_at(offset):
            block = rpc("chain_getBlock", receipt["blocks"][offset]["hash"])
            wire = block["justifications"][0][1]
            data = bytes.fromhex(wire[2:]) if isinstance(wire,str) else bytes(wire)
            votes, end = proof_rows(data)
            assert end == len(data)
            return votes
        votes = vector(certificate_at(-1))
        valid = rpc("silt_privateScpCandidate", tip, batch(None,votes,vector([]),[]))
        assert valid["height"] == receipt["blocks"][-1]["height"] + 1
        assert rpc("silt_privateScpValidateCandidate", valid["block"]) == valid["hash"]
        # H+3 cannot admit a still-valid signature for H. Compare against a valid
        # candidate at the same parent; the sole change is the expired proof.
        expired = certificate_at(-3)[0]
        reason = rpc("silt_privateScpCandidate",tip,batch(None,votes,vector([expired]),[]),reject=True)
        assert "BadMandatory" in reason and rpc("chain_getFinalizedHead") == tip
    return {"heights":result,"expiredProofRejectedAtHPlus3":True}

if __name__ == "__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for n in ("work","bin","receipt"):p.add_argument("--"+n,required=True,type=Path)
    a=p.parse_args()
    print(json.dumps(audit(a.work,a.bin,json.loads(a.receipt.read_text())),indent=2))
