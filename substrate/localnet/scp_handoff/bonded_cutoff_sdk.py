"""Drive the private block-height cutoff through real SDK execution and signed SCP slots."""
import base64
import hashlib
import json
from pathlib import Path

from bonded_sdk import ballot_mesh
from bonded_wire import batch, unpack, vector
from native_handoff import call, save
from paged_rehearsal import BOND_JOBS

ROSTER = "0x" + "60e157355048e5285c9250d1afa73ff1" * 2
CREDITS = "0x" + "872a6cc332efb52b57b8b405c53c778c" * 2


def compact(raw, pos):
    width = (1, 2, 4)[raw[pos] & 3]
    return int.from_bytes(raw[pos:pos+width], "little") >> 2, pos + width


def next_roster(raw):
    assert raw[0] == 0
    count, pos = compact(raw, 1)
    roster = {}
    for _ in range(count):
        size, pos = compact(raw, pos)
        assert size == 1952
        key = raw[pos:pos+size]
        pos += size
        name = hashlib.sha384(b"silt-ml-dsa-65-account-v9\0" + key).digest()[:32].hex()
        roster[name] = base64.b64encode(key).decode()
    assert pos == len(raw) and len(roster) == count
    return roster


def credits(raw, h):
    assert int.from_bytes(raw[:4], "little") == h
    count, pos = compact(raw, 4)
    assert len(raw) == pos + count * 40
    return {raw[i:i+32].hex(): int.from_bytes(raw[i+32:i+40], "little")
            for i in range(pos, len(raw), 40)}


def run(args, work, out, genesis, parent, rpc, inside, authority, observers):
    version = rpc("state_getRuntimeVersion", parent)["specVersion"]
    assert version == (45 if args.rotation_wallet else 44)
    accounts = json.loads(inside("python3", "-c", BOND_JOBS.replace("range(65)", "range(99)"), genesis))
    founding_run = args.bonded_cutoff == "founding"
    if founding_run:
        accounts = accounts[:2]
    pending = {tx for _, tx in accounts}
    for _, tx in accounts:
        rpc("author_submitExtrinsic", tx)
    keys = Path(__file__).with_name("bonded_keys.mjs")
    packets = json.loads(call(["node", keys, "info", work]))[:100]
    founder = packets[0]["id"]
    seeds = {r["id"]:base64.b64encode((work/("wallet.seed" if r["i"] == -1 else
             f"page-accounts/wallet-{r['i']}")).read_bytes()).decode() for r in packets}
    seeds["founder"] = seeds[founder]
    current = authority["publicKeys"]
    initial, supplements, cohorts = {}, {}, {}
    results, refusals = [], {}
    outage_heights = {}
    recovery = None
    admitted = 0
    start = None
    for h in range(400001, 400025):
        first = h == 400001
        checkids = [founder] if first else []
        if founding_run and not pending and admitted < 2 and len(current) == admitted + 1:
            admitted += 1
            checkids = [packets[admitted]["id"]]
        elif not founding_run and not pending and len(current) == 1 and start is None:
            checkids = [r["id"] for r in packets[1:]]
        checks = []
        if checkids:
            rows = json.loads(call(["node", keys, "checkin", work, genesis, str(h-1), parent]))
            checks = [r for r in rows if r["id"] in checkids]
        def inherent(parent_votes, extra):
            return batch(unpack(packets[0]["pk"]) if first else None, vector(parent_votes), vector(extra), checks)
        prior_votes = initial.get(h-1, [])
        extra = supplements.get(h-2, [])
        cand = rpc("silt_privateScpCandidate", parent, inherent(prior_votes, extra))
        if len(current) == 100 and start is None:
            start = h
        if start is not None and h == start + 2:
            # The same proof cannot be paid twice; an authentic vote for another slot cannot substitute.
            for label, bad in [
                ("alreadyIncluded", [initial[start][0]]),
                ("duplicateSupplement", extra*2),
                ("wrongHeight", [prior_votes[0]]),
            ]:
                reason = rpc("silt_privateScpCandidate", parent, inherent(prior_votes,bad), reject=True)
                # Candidate builder surfaces a generic execution error on some SDK versions.
                assert reason and "waiting for next SCP slot" not in reason, (label,reason)
                refusals[label] = reason
        observers.validate(h, cand["block"], cand["hash"])
        ids = sorted(current)
        active = set(ids[:67] if start is not None and h > start else ids)
        target = ids[49] if h == start else None
        views = [set(),set()]
        def check_stalled():
            assert rpc("chain_getFinalizedHead") == parent
            assert observers.everywhere("chain_getFinalizedHead") == [parent]*len(observers.nodes)
            outage_heights[len(ids)] = h
        pause = founding_run and len(ids) in (2,3) and len(ids) not in outage_heights
        if first and args.founder_recovery_signer:
            from signer_failover import rehearse
            from bonded_native_peer import compact_vote
            recovery = rehearse(args.founder_recovery_signer.resolve(), args.signer,
                                founding=(json.loads((work / "anchor.json").read_text()),
                                          work / "founder.seed", cand))
            cert = recovery.pop("certificate")
            envelope, = cert["envelopes"]
            final = {"founder": envelope}
            votes = [compact_vote(envelope, ids)]
            views[0].add("founder")
        else:
            final, votes, _ = ballot_mesh(args, work, genesis, parent, cand, current, seeds, None, False,
                                         active_ids=active, cutoff_views=views, withheld=target, pause_second=check_stalled if pause else None)
        required = 2 * len(ids) // 3 + 1
        assert set(final) == active and len(final) >= required
        pairs = dict(zip(sorted(final), votes, strict=True))
        if pause:
            reason = rpc("silt_privateScpImport", cand["block"], "0x"+vector(votes[:-1]).hex(), reject=True)
            assert "insufficient final votes" in reason
            refusals[f"{len(ids)-1}of{len(ids)}"] = reason
        if h == start:
            assert [len(v) for v in views] == [100,99] and target not in views[1]
            initial[h] = [vote for name,vote in pairs.items() if name != target]
            supplements[h] = [pairs[target]]
        else:
            initial[h] = votes
        cohorts[h] = {founder if n == "founder" else n for n in final}
        raw = json.dumps({"slot":h,"value":cand["hash"][2:],"envelopes":list(final.values())}).encode() if first else vector(votes[:required])
        assert rpc("silt_privateScpImport", cand["block"], "0x"+raw.hex()) == cand["hash"]
        parent = cand["hash"]
        block = rpc("chain_getBlock",parent)["block"]
        pending.difference_update(block["extrinsics"])
        gross = None
        if h >= 400004:
            data = bytes.fromhex(rpc("state_getStorage",CREDITS,parent)[2:])
            paid = credits(data,h)
            assert paid.keys() == cohorts[h-3], (h, len(paid), len(cohorts[h-3]))
            gross = sum(paid.values())
            # Fees from enrollment may increase the first subsidies.
            if start is not None and h >= start+3:
                assert gross == 250_000_000 and max(paid.values())-min(paid.values()) <= 1
            for node in observers.nodes:
                assert observers.rpc(node,"state_getStorage",CREDITS,parent) == "0x"+data.hex()
        else:
            assert rpc("state_getStorage",CREDITS,parent) is None
        results.append(dict(height=h, hash=parent,eligible=len(ids),signers=len(final),threshold=required,
                            observedFinalVotes=[len(v) for v in views],priorVotesInBody=len(prior_votes),
                            olderProofsInBody=len(extra),paidHeight=h-3 if gross is not None else None,grossGrains=gross))
        current = next_roster(bytes.fromhex(rpc("state_getStorage",ROSTER,parent)[2:]))
        print(f"v{version} finalized {h}: {len(final)}/{len(ids)} votes",flush=True)
        if founding_run and 3 in outage_heights and h == outage_heights[3]+1:
            if args.rotation_wallet:
                from bonded_rotation_sdk import rehearse
                rehearse(args, work, out, genesis, parent, h, rpc, observers, packets, seeds, votes)
            save(out/"founding.json",dict(runtime=version,genesis=genesis,withheldSignerGroupAt=outage_heights,
                 sdkDatabases=len(observers.nodes)+1,physicalHosts=1,blocks=results,refusals=refusals,
                 **({"founderRecovery": recovery} if recovery else {})))
            return
        if start is not None and h == start+4:
            save(out/"cutoff.json",dict(runtime=44,genesis=genesis,disagreementHeight=start,
                 sdkDatabases=len(observers.nodes)+1,physicalHosts=1,blocks=results,refusals=refusals))
            return
    raise RuntimeError("100 accounts did not become eligible")
