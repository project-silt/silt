"""Exercise validator-authorized work, scoped delegation changes and the resulting alpha settlement."""
import base64
import hashlib

from lifecycle_worker import protected_grade
from personal_rehearsal import wait_for
from sdk_steward_rotation import rejected, validity
from sdk_wallet import extrinsic_bytes, local, require
from signature_rehearsal.run import verify_checkpoint
from silt_subnet import weight_commitments


def exercise(chain, home, asset, netuid, cli, actors, hot, key, publish_axon, worker_rpc):
    base = {"asset": list(asset)}
    a, b = "delegate-a", "delegate-b"
    val = "validator"
    target = hot[val]["address"]
    expected = [[1, 65535]]
    report = {"grantor": hot[val]["account"], "delegates": {d: hot[d]["account"] for d in (a, b)},
              "miner": hot["miner"]["account"], "netuid": netuid}

    def q(tag, block, **fields):
        return chain.query({tag: {**base, **fields}}, block)

    def account(record):
        return list(bytes.fromhex(record["account"]))

    def native(who, block):
        result = chain.query({"Account": {"account": account(hot[who])}}, block)
        return {k: int(result[k]) for k in ("nonce", "free")}

    def grant(lane, block):
        delegate = q("MechWeightDelegate", block, mechanism=lane, hotkey=account(hot[val]))
        return bytes(delegate).hex() if delegate is not None else None

    def show(lane, who):
        view = cli(val, "weights", "delegate", "show", "--netuid", netuid, "--mechid", lane, "--hotkey", target)
        assert (view["netuid"], view["mechanism"], view["hotkey"]) == (netuid, lane, hot[val]["account"])
        assert view["delegate"] == grant(lane, view["block"]) == (hot[who]["account"] if who else None)
        return view

    def row(lane, block):
        return q("MechanismEpoch", block, mechanism=lane)["members"][2]["weights"]

    def paid(signer, result):
        block = result["block"]
        parent = chain.call("chain_getHeader", block)["parentHash"]
        before, after = native(signer, parent), native(signer, block)
        fee = int(result["receipt"]["fee"])
        assert result["finalized"] and fee > 0 and result["receipt"]["account"] == account(hot[signer])
        assert after["nonce"] == before["nonce"] + 1 and before["free"] - after["free"] == fee
        if signer != val:
            assert native(val, parent) == native(val, block)
        return dict(height=result["height"], block=block, extrinsic=result["extrinsic_hash"], signer=signer,
                    fee=fee, before=before, after=after)

    def change(lane, old, new):
        show(lane, old)
        operation = ["set", "--delegate", hot[new]["address"]] if new else ["revoke"]
        r = paid(val, cli(val, "weights", "delegate", *operation, "--netuid", netuid, "--mechid", lane, "--yes"))
        r.update(previous=old, current=new, mechanism=lane, verified=show(lane, new))
        return r

    def weights(delegate, lane, score, path=None, denied=None):
        uids, values = zip(*score)
        save = ["--save-reveal", path] if path else []
        return cli(delegate, "weights", "set", "--for-hotkey", target, "--mechid", lane, "--netuid", netuid,
                   "--uids", ",".join(map(str, uids)), "--weights", ",".join(map(str, values)), *save,
                   "--yes", expect_error=denied)

    def deny_signer(delegate, lane, private=False):
        msg = weights(delegate, lane, expected, denied="current weight delegate")
        h, block = chain.head()
        fields = dict(**base, mechanism=lane, hotkey=account(hot[val]))
        call = ({"CommitMechanismWeightsFor": dict(**fields, commit_hash=[48]*32)} if private else
                {"SetMechanismWeightsFor": dict(**fields, weights=expected, version_key=0)})
        signed = local(chain.wallet, "sign", key(delegate), data={"genesis": chain.genesis,
            "nonce": native(delegate, block)["nonce"], "action": {"Paid": {"fee": "Native", "call": {"Epoch": call}}}})
        typed = validity(chain, signed["extrinsic"], block)
        if typed.startswith("0x01"):
            out = {}
            rejected(chain, signed, out, "control")
            result = out["control"]
        else:
            chain.submit(signed)
            failed = chain.wait(signed, h, parent=block)
            reason = bytes(failed["receipt"]["error"]).decode("utf-8")
            assert reason == "account is not this hotkey's weight delegate on this mechanism", failed
            result = dict(height=failed["height"], block=failed["block"], extrinsic=signed["extrinsic_hash"],
                          dispatchError=reason, feePaidBySigner=paid(delegate, failed)["fee"])
        assert row(lane, block) == row(lane, chain.head()[1])
        return dict(signer=delegate, mechanism=lane, cli=msg, chain=result)

    _, block = chain.head()
    roster = q("Neurons", block)
    operators = {role: roster[i]["account"] for role, i in (("miner", 1), (val, 2))}
    assert len(roster) == 3 and all(account(hot[role]) not in [r["hotkey"] for r in roster] for role in (a, b))
    wait_for(lambda: q("MechanismEpoch", chain.head()[1], mechanism=1),
             lambda v: v and v["members"][2]["permitted"], "both grading mechanisms active")
    report["primaryGrant"] = change(0, None, a)
    report["secondaryGrant"] = change(1, None, b)
    report["wrongMechanism"] = deny_signer(a, 1)

    def queue(lane, block=None):
        return weight_commitments(chain, base, operators[val], lane, block or chain.head()[1])

    def settlement(after, lanes):
        def settled():
            _, tip = chain.head()
            epoch = q("SubnetEpoch", tip)["last"]
            return epoch["through"] if epoch and epoch["through"] > after else None
        height = wait_for(settled, bool, "settlement after delegated work-derived grades")
        # Locate the first qualifying settled epoch even if finality advanced more than one epoch.
        while True:
            block = chain.call("chain_getBlockHash", height)
            parent = chain.call("chain_getHeader", block)["parentHash"]
            prev = q("SubnetEpoch", parent)["last"]
            if not prev or prev["through"] <= after:
                break
            require(prev["through"] < height, "settlement boundary does not match its through height")
            height = prev["through"]
        last = q("SubnetEpoch", block)["last"]
        assert last["through"] == height
        payout = dict(height=height, block=block, parent=parent, issued=last["issued"], lanes={}, participants={})
        owner = account(actors["owner"])
        def balance(holder, at):
            return q("Holding", at, account=holder)["balance"]
        payout["owner"] = dict(before=balance(owner, parent), after=balance(owner, block), reward=last["owner_reward"])
        assert payout["owner"]["after"] - payout["owner"]["before"] == last["owner_reward"] > 0
        assert last["issued"] == last["owner_reward"] + sum(m+d for _, m, d in last["payouts"])
        for lane in lanes:
            terms = q("MechanismTerms", block, mechanism=lane)
            state = q("MechanismEpoch", parent, mechanism=lane)
            member = state["members"][2]
            age = height - member["updated"]
            assert terms["through"] == height and member["weights"] == expected
            rewards = {bytes(who).hex(): [m, d] for who, m, d in terms["payouts"]}
            miner_reward = rewards[bytes(operators["miner"]).hex()][0]
            validator_dividend = rewards[bytes(operators[val]).hex()][1]
            assert miner_reward > 0 and validator_dividend > 0, terms
            payout["lanes"][lane] = dict(grantorRow=row(lane, parent), minerReward=miner_reward,
                                         validatorDividend=validator_dividend, minerBudget=terms["miner_budget"],
                                         updated=member["updated"], rowAge=age, activityCutoff=state["config"]["activity_cutoff"])
        for role, operator in operators.items():
            holder = account(actors[role])
            def total(at):
                return balance(holder, at) + q("SubnetPosition", at, holder=holder, validator=operator)["stake"]
            before, current = total(parent), total(block)
            mining, dividend = next((m, d) for who, m, d in last["payouts"] if who == operator)
            assert current-before == mining+dividend > 0
            payout["participants"][role] = dict(before=before, after=current, mining=mining, dividend=dividend)
        payout["delegates"] = {}
        for role in (a,b):
            for kind, acct in (("hotkey", hot[role]), ("coldkey", actors[role])):
                ident = account(acct)
                assert all(ident != who for who, _, _ in last["payouts"])
                assert balance(ident, parent) == balance(ident, block) == 0
                assert all(q("SubnetPosition", block, holder=ident, validator=op)["stake"] == 0 for op in operators.values())
                payout["delegates"][role+"/"+kind] = {"alpha": 0, "reward": 0, "stakeWithMinerOrValidator": 0}
        print("settled delegated grades", height, block,
              {lane: (v["rowAge"], v["minerReward"]) for lane, v in payout["lanes"].items()}, flush=True)
        return payout

    primary = home / "delegated-primary.json"
    secondary = home / "delegated-secondary.json"
    def commit(who, lane, path, score):
        r = paid(who, weights(who, lane, score, path))
        commits = queue(lane, r["block"])["commits"]
        assert len(commits) == 1 and set(commits[0]) == {"epoch", "height", "hash"}
        assert path.stat().st_mode & 0o777 == 0o600
        return dict(**r, commitment=commits[0], mechanism=lane)

    def reveal(who, lane, path, commitment):
        wait_for(lambda: queue(lane), lambda state: state["policy"]["epoch"] >= commitment["epoch"]+1, "reveal window")
        r = paid(who, cli(who+"/default", "subnet", "reveal-weights", "JOURNEY", "--for-hotkey", target,
                          "--mechanism", lane, "--reveal-file", path, "--yes"))
        assert not queue(lane, r["block"])["commits"] and row(lane, r["block"]) == expected
        return dict(**r, effectiveRow=expected, mechanism=lane)

    def first_grades(score):
        assert score == expected
        r = paid(a, weights(a, 0, score))
        assert row(0, r["block"]) == score and not row(1, r["block"])
        report["publicGrade"] = r
        report["firstDelegatedPayout"] = settlement(r["height"], [0])
        cli("owner", "subnet", "schedule-commit-reveal", "JOURNEY", "--period", "1")
        wait_for(lambda: queue(0), lambda state: state["policy"]["period"] == 1, "salted grading activation")
        report["primaryCommit"] = commit(a, 0, primary, score)
        report["replacement"] = change(0, a, b)
        h = report["replacement"]["block"]
        assert queue(0, h)["commits"] == [report["primaryCommit"]["commitment"]] and grant(1, h) == hot[b]["account"]

    def work(who, lane, callback=None):
        return protected_grade(chain, home, asset, key(who), key("miner"), publish_axon=publish_axon,
                               grantor=hot[val]["account"], mechanism=lane, worker_rpc=worker_rpc, after_grade=callback)

    report["firstWorker"] = work(a, 0, first_grades)
    report["replacementReveal"] = reveal(b, 0, primary, report["primaryCommit"]["commitment"])
    report["replacedSigner"] = deny_signer(a, 0, private=True)
    # A new ephemeral worker TLS pair changes the miner's published endpoint.
    # Observe the normal serving rate limit before registering that second pair.
    published = report["firstWorker"]["transport"]["enrollment"]["publishedAt"]
    first_height = int(chain.call("chain_getHeader", published)["number"], 16)
    interval = q("SubnetServingRateLimit", chain.head()[1])
    wait_for(lambda: chain.head()[0], lambda height: height + 1 >= first_height + interval,
             "miner eligible to publish its replacement worker endpoint")
    cutoff = q("SubnetEpoch", chain.head()[1])["config"]["activity_cutoff"]
    # The runtime dates activity from commitment, including when a new signer reveals.
    latest = report["primaryCommit"]["height"]
    last = wait_for(lambda: q("SubnetEpoch", chain.head()[1])["last"],
                    lambda s: s["through"] > latest + cutoff, "primary grade past the activity cutoff")
    stale_height = last["through"]
    stale_block = chain.call("chain_getBlockHash", stale_height)
    old = q("MechanismEpoch", stale_block, mechanism=0)["members"][2]
    stale_terms = q("MechanismTerms", stale_block, mechanism=0)
    assert old["weights"] == expected and old["updated"] == latest and grant(0, stale_block) == hot[b]["account"]
    old_mining = next(m for who,m,d in stale_terms["payouts"] if who == operators["miner"])
    assert stale_terms["through"] == stale_height and old_mining == 0
    report["stalePrimary"] = dict(height=stale_height, block=stale_block, activeGrant=b, servingRateLimit=interval,
        revealHeight=report["replacementReveal"]["height"],
        activityCutoff=cutoff, updated=latest, rowAge=stale_height-latest, storedWeights=expected,
        minerIncentive=old_mining, terms=stale_terms)
    print("settled inactive primary grade", stale_height, stale_block, "row age", stale_height-latest, flush=True)

    def second_grades(score):
        assert score == expected
        # The 50-block serving cooldown exceeds the default 24-block grading cutoff.
        # B can re-submit the previously verified primary assessment as the current delegate.
        # B's independent new authenticated job supplies only the secondary assessment.
        refresh = home / "refreshed-primary.json"
        def phase():
            h, block = chain.head()
            epoch = q("SubnetEpoch", block)
            return h - epoch["through"], epoch["config"]["tempo"]
        wait_for(phase, lambda p: p[0] < p[1] // 2, "a common window for the two manual commitments")
        report["primaryRefreshCommit"] = commit(b, 0, refresh, report["firstWorker"]["weights"])
        report["secondaryCommit"] = commit(b, 1, secondary, score)
        primary_epoch = report["primaryRefreshCommit"]["commitment"]["epoch"]
        assert report["secondaryCommit"]["commitment"]["epoch"] == primary_epoch
        wait_for(lambda: queue(0), lambda s: s["policy"]["epoch"] == primary_epoch+1, "shared reveal window")
        report["primaryRefreshReveal"] = reveal(b, 0, refresh, report["primaryRefreshCommit"]["commitment"])
        report["secondaryReveal"] = reveal(b, 1, secondary, report["secondaryCommit"]["commitment"])
        renewal = {}
        for lane, graded in ((0, report["firstWorker"]["weights"]), (1, score)):
            path = home / f"before-revocation-{lane}.json"
            renewal[lane] = commit(b, lane, path, graded)
        assert {r["commitment"]["epoch"] for r in renewal.values()} == {primary_epoch+1}
        report["payout"] = settlement(report["secondaryReveal"]["height"], [0, 1])
        for lane, renewal_commit in renewal.items():
            renewal_commit["reveal"] = reveal(b, lane, home / f"before-revocation-{lane}.json", renewal_commit["commitment"])
        report["renewalsBeforeRevocation"] = renewal
        report["secondaryRevoke"] = change(1, b, None)
        assert grant(0, report["secondaryRevoke"]["block"]) == hot[b]["account"]
    report["replacementWorker"] = work(b, 1, second_grades)
    report["primaryRevoke"] = change(0, b, None)
    report["revokedSigner"] = deny_signer(b, 1, private=True)
    end = report["primaryRevoke"]["block"]
    assert all(grant(lane, end) is None and row(lane, end) == expected for lane in (0,1))
    paid_after = settlement(report["primaryRevoke"]["height"], [0, 1])
    assert all(grant(lane, paid_after["parent"]) is None for lane in (0, 1))
    body = chain.call("chain_getBlock", paid_after["block"])
    directory = home / "post-revocation-certificate"
    directory.mkdir()
    votes = verify_checkpoint(chain, paid_after["height"], paid_after["block"], body, directory)
    assert all(len(votes[phase]) >= 3 and set(votes[phase].values()) == {65} for phase in ("prepare", "commit"))
    raw, = [extrinsic_bytes(data) for engine, data in body["justifications"] if extrinsic_bytes(engine) == b"SILT"]
    paid_after["certificate"] = dict(prepare=sorted(votes["prepare"]), commit=sorted(votes["commit"]),
        certificateSha256=hashlib.sha256(raw).hexdigest(), scaleCertificateBase64=base64.b64encode(raw).decode("ascii"))
    report["payoutAfterRevocation"] = paid_after
    return report
