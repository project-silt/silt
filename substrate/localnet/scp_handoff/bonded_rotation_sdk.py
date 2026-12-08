"""Continue a private three-seat founding chain through a bonded owner's scheduled key replacement."""
import json
from pathlib import Path
from bonded_cutoff_sdk import CREDITS, ROSTER, credits, next_roster
from bonded_sdk import ballot_mesh
from bonded_wire import batch, vector
from native_handoff import call, save


def rehearse(args, work, out, genesis, parent, h, rpc, observers, packets, seeds, prior):
    wallet = args.rotation_wallet
    owner, new = packets[0]["id"], packets[6]["id"]
    start = h + 4
    new_file = work / "page-accounts" / ("wallet-" + str(packets[6]["i"]))
    def native(op, *words, data):
        return json.loads(call([wallet,op,*words],input=json.dumps(data)))
    def query(item, at):
        raw = native("query-encode", data=item)
        return native("query-decode",data=rpc("state_call","SiltApi_holder_query",raw,at))[next(iter(item))]
    def account(who, at):
        return query({"Account":{"account":list(bytes.fromhex(who))}},at)
    def proof(at, who):
        return json.loads(call(["node",Path(__file__).with_name("rotation_proof.mjs"),new_file,genesis,who,str(at)]))
    def sign(actor, filename, nonce, possession):
        action = {"Paid":{"fee":"Native","call":{"ScheduleScpVotingKey":{"activate_at":start,"possession":possession}}}}
        return native("sign", filename, data=dict(genesis=genesis,nonce=nonce,action=action))
    def submit(tx):
        assert rpc("author_submitExtrinsic",tx["extrinsic"]) == tx["extrinsic_hash"]
    wrong = sign(owner,work/"wallet.seed",account(owner,parent)["nonce"],proof(start,packets[1]["id"]))
    submit(wrong)
    rows = []
    roster_before = next_roster(bytes.fromhex(rpc("state_getStorage",ROSTER,parent)[2:]))
    target_roster = dict(roster_before)
    del target_roster[owner]
    target_roster[new] = packets[6]["pk"]
    assert len(target_roster) == 3 and new not in roster_before
    for height in range(h+1,start+4):
        roster = next_roster(bytes.fromhex(rpc("state_getStorage",ROSTER,parent)[2:]))
        assert roster == (roster_before if height < start else target_roster)
        if height == h+2:
            change = sign(owner,work/"wallet.seed",account(owner,parent)["nonce"],proof(start,owner))
            submit(change)
        body = batch(None,vector(prior),vector([]),[])
        cand = rpc("silt_privateScpCandidate",parent,body)
        observers.validate(height,cand["block"],cand["hash"])
        def certificate(members):
            _,votes,_=ballot_mesh(args,work,genesis,parent,cand,members,seeds,None,False,active_ids=set(members))
            return votes
        if height in (start-1,start):
            other = target_roster if height < start else roster_before
            bad = certificate(other)
            denied=rpc("silt_privateScpImport",cand["block"],"0x"+vector(bad).hex(),reject=True)
            assert denied and rpc("chain_getFinalizedHead")==parent
        prior = certificate(roster)
        assert rpc("silt_privateScpImport",cand["block"],"0x"+vector(prior).hex())==cand["hash"]
        parent=cand["hash"]
        if height in (h+1,h+2):
            tx = wrong if height == h+1 else change
            receipt=query({"Receipt":{"tx":list(bytes.fromhex(tx["tx_id"]))}},parent)
            assert receipt and bool(receipt["error"]) == (height==h+1),receipt
        paid=credits(bytes.fromhex(rpc("state_getStorage",CREDITS,parent)[2:]),height)
        assert owner in paid and new not in paid and paid[owner]>0
        for node in observers.nodes:
            assert observers.rpc(node,"state_getStorage",CREDITS,parent)==rpc("state_getStorage",CREDITS,parent)
        rows.append(dict(height=height,hash=parent,ownerVoting=owner in roster,replacementVoting=new in roster,
                         seats=len(roster),payoutVoteHeight=height-3,ownerPaidGrains=paid[owner],
                         wrongRosterRejected=height in (start-1,start)))
    save(out/"rotation.json",dict(scope="private v45 SDK, four databases on one machine",genesis=genesis,
         bondedAccount=owner,replacementVotingAccount=new,activationHeight=start,
         wrongOwnerPossessionRejected=True,blocks=rows))
