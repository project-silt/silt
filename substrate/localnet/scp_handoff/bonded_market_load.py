"""Run mixed signed economic traffic on an isolated copy of the private v44 cutoff archive."""
import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import time

from bonded_audit import proof_rows, sdk
from bonded_cutoff_sdk import CREDITS, ROSTER, credits, next_roster
from bonded_cutoff_balances import query as storage
from bonded_sdk import ballot_mesh
from bonded_wire import batch, vector
from native_handoff import call, save

ASSET = list(b"LOAD")


def run(args):
    source, work = args.source.resolve(), args.work.resolve()
    work.mkdir(mode=0o700, exist_ok=False, parents=True)
    snapshot_root = args.snapshot.resolve() if args.snapshot else source
    if not args.paired_node:
        for name in ("raw.json", "anchor.json"):
            shutil.copyfile(snapshot_root / name, work / name)
        db = Path("node/chains/silt-sdk-testnet/paritydb/full")
        shutil.copytree(snapshot_root / db, work / db)
    receipt = json.loads(args.cutoff.read_text())
    genesis = receipt["genesis"]
    holder = lambda key: list(bytes.fromhex(key))
    packets = json.loads(call(["node", Path(__file__).with_name("bonded_keys.mjs"), "info", source]))[:100]
    founder = packets[0]["id"]
    keys = {p["id"]: source / ("wallet.seed" if p["i"] == -1 else f"page-accounts/wallet-{p['i']}")
            for p in packets}
    seeds = {k: base64.b64encode(path.read_bytes()).decode() for k, path in keys.items()}

    def wallet(*words, data=None):
        return json.loads(call([args.wallet, *words], input=json.dumps(data) if data is not None else None))

    with ExitStack() as stack:
        if args.paired_node:
            from native_handoff import RPC
            def rpc(method,*params):
                response = json.loads(call(["docker","exec","-i",args.paired_node,"python3","-c",RPC,method],
                                           input=json.dumps(params)))
                if "error" in response:
                    raise RuntimeError(response["error"]["message"])
                return response["result"]
            worker = subprocess.Popen(["docker","exec","-i",args.paired_node,"python3",
                "/lab/bonded_market_peer.py","--keys","/lab/host.json","--signer","/lab/signer-timed",
                "--resume",rpc("chain_getFinalizedHead"),"--proposer","--peer",args.peer],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
            def stop():
                worker.stdin.close()
                worker.wait(timeout=20)
            stack.callback(stop)
        else:
            rpc = sdk(stack, work, args.bin.resolve())
        tip = rpc("chain_getFinalizedHead")
        expected_tip = receipt["blocks"][-1]["hash"]
        if args.resume_candidate:
            saved_candidate = json.loads(args.resume_candidate.read_bytes())
            expected_tip = saved_candidate["parent"]
            assert rpc("chain_getBlockHash",receipt["blocks"][-1]["height"]) == receipt["blocks"][-1]["hash"]
        assert tip == expected_tip and rpc("chain_getBlockHash",0) == genesis
        assert rpc("state_getRuntimeVersion", tip)["specVersion"] == 44
        h = int(rpc("chain_getHeader", tip)["number"], 16)
        proof = rpc("chain_getBlock", tip)["justifications"][0][1]
        wire = bytes.fromhex(proof[2:]) if isinstance(proof, str) else bytes(proof)
        prior, end = proof_rows(wire)
        assert end == len(wire)
        rows = []

        def query(q, at=None):
            encoded = wallet("query-encode", data=q)
            reply = rpc("state_call", "SiltApi_holder_query", encoded, at or tip)
            return wallet("query-decode", data=reply)[q if isinstance(q,str) else next(iter(q))]

        def account(who):
            return query({"Account":{"account":holder(who)}})

        def holding(who):
            return query({"Holding":{"account":holder(who),"asset":ASSET}})["balance"]

        def sign(who, nonce, operation):
            action = {"Paid":{"fee":"Native","call":operation}}
            return wallet("sign", keys[who], data=dict(genesis=genesis, nonce=nonce, action=action))

        def submit(tx):
            assert rpc("author_submitExtrinsic", tx["extrinsic"]) == tx["extrinsic_hash"]

        def step(checkins=(), candidate=None):
            nonlocal tip, h, prior
            roster = next_roster(bytes.fromhex(rpc("state_getStorage",ROSTER,tip)[2:]))
            txpool = len(rpc("author_pendingExtrinsics"))
            inherent = batch(None,vector(prior),vector([]),list(checkins))
            started = time.monotonic()
            for _ in range(60):
                try:
                    cand = candidate or rpc("silt_privateScpCandidate",tip,inherent)
                    break
                except RuntimeError as exc:
                    if "waiting for next SCP slot" not in str(exc):
                        raise
                    time.sleep(.1)
            else:
                raise TimeoutError("next private slot")
            assert cand["height"] == h+1
            if args.paired_node:
                save(work/"pending.json",dict(cand,parent=tip))
                worker.stdin.write(json.dumps(dict(cand,parent=tip))+"\n")
                worker.stdin.flush()
                line = worker.stdout.readline()
                if not line:
                    raise RuntimeError(f"private signer stopped while voting for {cand['hash']}")
                message = json.loads(line)
                assert message["remoteHead"] == cand["hash"]
                votes = [bytes.fromhex(s) for s in message["votes"]]
                assert len(votes) == len(roster) == 100
            else:
                assert rpc("silt_privateScpValidateCandidate",cand["block"]) == cand["hash"]
                _, votes, _ = ballot_mesh(args,work,genesis,tip,cand,roster,seeds,None,False,
                                           active_ids=set(roster))
                assert len(votes) == len(roster)
                cert = "0x"+vector(votes).hex()
                assert rpc("silt_privateScpImport",cand["block"],cert) == cand["hash"]
            tip, h, prior = cand["hash"], cand["height"], votes
            assert rpc("chain_getFinalizedHead") == tip
            block = rpc("chain_getBlock",tip)["block"]
            paid = credits(bytes.fromhex(rpc("state_getStorage",CREDITS,tip)[2:]),h)
            rows.append(dict(height=h, hash=tip, eligible=len(roster), votes=len(votes), poolBefore=txpool,
                             transactions=len(block["extrinsics"])-1, recipients=len(paid),
                             paidGrains=sum(paid.values()), elapsedSeconds=round(time.monotonic()-started,3)))
            print(h,rows[-1]["transactions"],len(votes),flush=True)
            return set(block["extrinsics"][1:])

        def transact(who, op):
            tx = sign(who,account(who)["nonce"],op)
            submit(tx)
            assert tx["extrinsic"] in step()
            r = query({"Receipt":{"tx":holder(tx["tx_id"])}})
            if r["error"] is not None:
                raise RuntimeError(f"{next(iter(op))} failed: {r['error']}")
            return r

        if args.paired_node or args.snapshot:
            uid = query({"Netuid":{"asset":ASSET}})
            assert uid and holding(founder) >= 1_000_000
        else:
            old = next_roster(bytes.fromhex(rpc("state_getStorage",ROSTER,tip)[2:]))
            check = json.loads(call(["node",Path(__file__).with_name("bonded_keys.mjs"),"checkin",source,
                                     genesis,str(h),tip]))
            step([p for p in check if p["id"] in keys and p["id"] not in old])
            assert len(next_roster(bytes.fromhex(rpc("state_getStorage",ROSTER,tip)[2:]))) == 100
            supply = query("Supply")
            config = dict(mode="Yuma",tempo=4,permits=2,activity_cutoff=40,bonds_moving_average=975000,
                          kappa=16384,bonds_penalty=0)
            rules = dict(policy={"Epoch":{"config":config}},split=dict(miner=4100,reviewers=4100,owner=1800),
                         admission="Open")
            transact(founder,{"Subnet":{"RegisterNamedNetwork":dict(hotkey=holder(founder),id=ASSET,rules=rules,
                        fixed=False,lot_size=1,max_burn=supply["next_registration"])}})
            uid = query({"Netuid":{"asset":ASSET}})
            transact(founder,{"Subnet":{"StartCall":{"netuid":uid}}})
            for _ in range(12):
                if holding(founder) >= 1_000_000:
                    break
                step()
            assert holding(founder) >= 1_000_000
        if args.roles:
            from bonded_roles import exercise
            def snapshot():
                paid = credits(bytes.fromhex(rpc("state_getStorage",CREDITS,tip)[2:]),h)
                return h, tip, paid
            roles = exercise(ASSET, uid, founder, sorted(set(keys)-{founder}), keys, genesis,
                             wallet, query, transact, step, snapshot)
            save(work/"roles.json",roles)
            return
        def order(side, qty, price):
            return {"Market":{"Place":dict(asset=ASSET,side=side,quantity=qty,price=price)}}
        def maker_orders():
            return query({"OwnOrdersPage":dict(asset=ASSET,account=holder(founder),after=None,limit=12)})["orders"]
        if args.resume_candidate:
            step(candidate=saved_candidate)
            for _ in range(5):
                if not rpc("author_pendingExtrinsics"):
                    break
                step()
            for _,remaining_order in maker_orders():
                transact(founder,{"Market":{"Cancel":dict(asset=ASSET,id=remaining_order["id"])}})
        transact(founder,order("Sell",1_000_000,3))
        (_, ask), = maker_orders()
        assert ask["remaining"] == 1_000_000
        participants = sorted(set(keys)-{founder})
        buyers = set(participants[:20])
        sink = hashlib.sha256(b"private v44 mixed transaction recipient").hexdigest()
        def mapkey(prefix,k):
            return prefix+hashlib.blake2b(bytes.fromhex(k),digest_size=16).hexdigest()+k
        from command_balances import NONCE
        ns = storage(rpc,[mapkey(NONCE,w) for w in participants],tip)
        def prepare(w):
            nonce = int.from_bytes(ns[mapkey(NONCE,w)],"little")
            op = order("Buy",20_000,3) if w in buyers else {"Transfer":dict(to=holder(sink),amount=17)}
            return w,sign(w,nonce,op)
        with ThreadPoolExecutor(max_workers=4) as pool:
            jobs = list(pool.map(prepare,participants))
        submitted = {}
        for w,tx in jobs:
            submit(tx)
            submitted[tx["extrinsic"]] = time.monotonic()
        initial_sink = account(sink)["free"]
        initial_buyer = holding(participants[0])
        before = h
        inclusion = {}
        pending = set(submitted)
        while pending and h < before+5:
            block = step()
            completed = time.monotonic()
            for x in block & pending:
                inclusion[x] = (tip, completed-submitted[x])
            pending -= block
        assert not pending and len(inclusion) == len(jobs)
        drained_at = h
        assert all(r["transactions"] <= 64 for r in rows) and h > before+1
        assert not rpc("author_pendingExtrinsics")
        assert account(sink)["free"] == initial_sink+17*(len(participants)-len(buyers))
        for w,tx in jobs:
            at,_ = inclusion[tx["extrinsic"]]
            r = query({"Receipt":{"tx":holder(tx["tx_id"])}},at)
            assert r and r["error"] is None and r["account"] == holder(w)
        assert all(holding(b) == initial_buyer+20_000 for b in buyers)
        (_, remaining), = maker_orders()
        assert remaining["id"] == ask["id"] and remaining["remaining"] == 600_000
        transact(founder,{"Market":{"Cancel":dict(asset=ASSET,id=ask["id"])}})
        assert not maker_orders()
        for _ in range(3):
            step()
        assert all(r["recipients"] == 100 for r in rows if r["height"] >= before+3)
        buyer = sorted(buyers)[0]
        latencies = sorted(lat for _,lat in inclusion.values())
        result = dict(scope=("private v44, two SDK archives, 50 signers per physical host, native PQ peer connection"
                             if args.paired_node else "private v44, one SDK archive, coordinated signer processes"),genesis=genesis,
                      roleAccount=buyer, accountAt=tip,freeSiltGrains=account(buyer)["free"],
                      freeAlphaGrains=holding(buyer),asset="LOAD",netuid=uid,transactions=len(jobs),
                      transfers=len(jobs)-len(buyers),partialFills=len(buyers),canceledRemaining=600000,
                      backlogCleared=True,blocksToDrain=drained_at-before,
                      p50SubmissionToObservedFinalitySeconds=round(latencies[len(latencies)//2],3),
                      p95SubmissionToObservedFinalitySeconds=round(latencies[93],3),
                      blocks=rows)
        save(work/"mixed-result.json",result)

if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for n in ("source","work","bin","cutoff","wallet","bonded-sdk-host"):
        p.add_argument("--"+n,required=True,type=Path)
    p.add_argument("--snapshot", type=Path, help="previously registered stopped LOAD archive matching the cutoff receipt")
    p.add_argument("--roles",action="store_true",help="run the five-role subnet rehearsal after registration")
    p.add_argument("--paired-node",help="running private SDK container paired with the second machine")
    p.add_argument("--resume-candidate",type=Path,help="retry the exact previously proposed body")
    p.add_argument("--peer",help="remote private node peer ID")
    p.set_defaults(bonded_peer=None)
    run(p.parse_args())
