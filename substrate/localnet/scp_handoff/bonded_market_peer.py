"""Exchange one private v44 load run's candidates and signed ballots over the two SDK peers."""
import argparse
import json
import os
import subprocess
import sys
import time
from pathlib import Path

from bonded_native_peer import Link, ballot_id, compact_vote, rpc
from bonded_wire import vector


def serve(args):
    keys = json.loads(args.keys.read_bytes())
    roster = keys["publicKeys"]
    ids = sorted(roster)
    assert len(ids) == 100 and len(keys["seeds"]) == 50
    head = rpc("chain_getFinalizedHead")
    assert (head == keys["checkpoint"] or head == args.resume) and rpc("chain_getBlockHash",0)[2:] == keys["genesis"]
    link = Link(head,args.peer)

    def receive():
        end = time.monotonic()+180
        while time.monotonic() < end:
            packet = link.pull()
            if packet:
                return packet
            time.sleep(.03)
        raise TimeoutError("private SDK peer did not complete the exchange")

    while True:
        if args.proposer:
            line = sys.stdin.readline()
            if not line:
                link.send("end",head)
                return
            cand = json.loads(line)
            link.send("proposal",cand)
        else:
            tag,cand = receive()
            if tag == "end" and cand == head:
                return
            assert tag == "proposal"
        assert cand["parent"] == head and rpc("silt_privateScpValidateForVote",cand["block"]) == cand["hash"]
        # Each host runs its own SCP engines with only its half of the disposable keys.
        link.send("validated",cand["hash"])
        assert receive() == ["validated",cand["hash"]]
        env = dict(os.environ,SILT_V43_SIGNER="1",GOMAXPROCS="2",SILT_PRIVATE_BALLOT_TIMER=args.ballot_timer)
        proc = subprocess.Popen([args.signer,"-test.run=^TestSDKPrivateBondHost$"],stdin=subprocess.PIPE,
                                stdout=subprocess.PIPE,text=True,env=env)
        def step(obj):
            proc.stdin.write(json.dumps(obj,separators=(",",":"))+"\n")
            proc.stdin.flush()
            return json.loads(proc.stdout.readline())
        try:
            assert step(dict(Anchor=dict(genesis=keys["genesis"],terminal=head[2:],threshold=67,publicKeys=roster),
                             Seeds=keys["seeds"],Height=cand["height"],Value=cand["hash"][2:],GraceMS=300)) == "ready"
            finals,deliver = {},[]
            sent_ready = peer_ready = False
            end = time.monotonic()+240
            while not (sent_ready and peer_ready):
                if time.monotonic() > end:
                    raise TimeoutError(f"private ballot exchange reached {len(finals)} votes")
                # Every peer envelope, including final votes, is verified by the local SCP engine.
                outgoing = step({"Deliver":deliver})["Messages"] or []
                deliver = list(outgoing)
                if outgoing:
                    link.send("ballots",outgoing)
                for _ in range(6):
                    packet = link.pull()
                    if not packet:
                        break
                    tag,payload = packet
                    if tag == "ballots":
                        deliver.extend(payload)
                    elif tag == "complete" and payload == cand["hash"]:
                        peer_ready = True
                    else:
                        raise ValueError(f"unexpected {tag} in voting slot")
                for envelope in deliver:
                    m = ballot_id(envelope)
                    if m["phase"] == "externalize":
                        finals[m["sender"]] = envelope
                if len(finals) == len(ids) and not sent_ready:
                    step({"Deliver":deliver})
                    deliver = []
                    link.send("complete",cand["hash"])
                    sent_ready = True
                if not outgoing:
                    time.sleep(.02)
            votes = [compact_vote(finals[k],ids) for k in ids]
            proof = "0x"+vector(votes).hex()
            if rpc("chain_getFinalizedHead") != cand["hash"]:
                assert rpc("silt_privateScpImport",cand["block"],proof) == cand["hash"]
            head = rpc("chain_getFinalizedHead")
            assert head == cand["hash"]
            if args.proposer:
                assert receive() == ["imported",head]
                print(json.dumps(dict(votes=[v.hex() for v in votes],remoteHead=head)),flush=True)
            else:
                with args.ledger.open("a") as f:
                    f.write(json.dumps(dict(height=cand["height"],head=head,votes=len(votes)))+"\n")
                link.send("imported",head)
        finally:
            proc.stdin.close()
            try:
                proc.wait(5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--keys",required=True,type=Path)
    p.add_argument("--signer",required=True)
    p.add_argument("--peer",required=True)
    p.add_argument("--proposer",action="store_true")
    p.add_argument("--ledger",type=Path)
    p.add_argument("--resume",help="verified finalized checkpoint for a private recovery")
    p.add_argument("--ballot-timer",default="15s")
    args=p.parse_args()
    if not args.proposer and args.ledger is None:
        p.error("the follower needs an output ledger")
    serve(args)
