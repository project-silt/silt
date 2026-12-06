"""Exercise registered subnet wallets and verify their first graded epoch on a private SCP node."""

import gzip
import hashlib
import json
from pathlib import Path
import secrets
import subprocess
import time

from roster_commitment import opening


def run(rpc, fixture, certify, anchor, genesis, parent, work, wallet, browser=None, stocktensor=None):
    roles = ("owner", "miner", "validator")
    symbol = "SCPT"
    asset = list(symbol.encode())
    keys = work / "subnet-actors"
    keys.mkdir(mode=0o700)
    records = {}
    certified = {}

    def local(*args, data=None):
        proc = subprocess.run(
            [str(wallet), *map(str, args)],
            capture_output=True,
            timeout=30,
            input=json.dumps(data).encode() if data is not None else None,
        )
        if proc.returncode:
            raise RuntimeError(f"wallet {args[0]}: {proc.stderr.decode()[:500]}")
        return json.loads(proc.stdout)

    def query(q, at=None):
        encoded = local("query-encode", data=q)
        result = rpc("state_call", "SiltApi_holder_query", encoded, at or parent)
        answer = local("query-decode", data=result)
        name = q if isinstance(q, str) else next(iter(q))
        return answer[name]

    names = [*roles, *(i + "-hot" for i in roles)]
    acc = {i: local("keygen", keys / i)["account"] for i in names}

    def raw(name):
        return list(bytes.fromhex(acc[name]))

    def account(actor):
        return query({"Account": {"account": raw(actor)}})

    version = rpc("state_getRuntimeVersion", parent)["specVersion"]
    roster = json.loads(Path(anchor).read_text())

    def step():
        nonlocal parent
        h = int(rpc("chain_getHeader", parent)["number"], 16) + 1
        if version >= 42:
            command = Path(__file__).with_name("scheduled_attendance.mjs")
            inherent = subprocess.check_output([
                "node", command, work, genesis, str(h - 1), parent, "yes",
                json.dumps(opening(roster, h - 1)),
            ], text=True).strip()
        else:
            inherent = fixture(
                "sign", "attendance", "/lab/wallet.seed", genesis, str(h - 1), parent
            )["extrinsic"]
        candidate = rpc("silt_privateScpCandidate", parent, inherent)
        verdict = rpc("silt_privateScpValidateCandidate", candidate["block"])
        if verdict != candidate["hash"]:
            raise ValueError("constructed block failed local execution")
        cert = certify(
            anchor,
            h,
            parent,
            candidate["hash"],
            header=candidate["header"],
            block=candidate["block"],
        )
        got = rpc(
            "silt_privateScpImport",
            candidate["block"],
            "0x" + json.dumps(cert, separators=(",", ":")).encode().hex(),
        )
        assert got == candidate["hash"] == rpc("chain_getFinalizedHead")
        parent = got
        certified[h] = cert
        return h

    def until(fn, why, n=16):
        for _ in range(n):
            out = fn()
            if out:
                return out
            step()
        raise RuntimeError("did not reach " + why)

    def paid(label, actor, family, verb, fields):
        action = {"Paid": {"fee": "Native", "call": {family: {verb: fields}}}}
        nonce = account(actor)["nonce"]
        tx = local(
            "sign", keys / actor, data=dict(nonce=nonce, genesis=genesis, action=action)
        )
        assert rpc("author_submitExtrinsic", tx["extrinsic"]) == tx["extrinsic_hash"]
        h = step()
        receipt = query({"Receipt": {"tx": list(bytes.fromhex(tx["tx_id"]))}})
        if (
            not receipt
            or receipt["error"] is not None
            or receipt["account"] != raw(actor)
        ):
            raise ValueError(f"{label} failed at {h}: {receipt}")
        assert receipt["fee"] == 100000 and receipt["nonce"] == nonce
        records[label] = dict(
            height=h, hash=parent, extrinsic=tx["extrinsic_hash"], fee=receipt["fee"]
        )

    identity = fixture("sign", "identity", "/lab/wallet.seed")
    nonce = query(
        {
            "Account": {
                "account": list(bytes.fromhex(identity["account"].removeprefix("0x")))
            }
        }
    )["nonce"]
    supply = query("Supply")
    funded = ["owner", "miner", "validator", "validator-hot"]
    if stocktensor:
        funded.append("miner-hot")
    for i, role in enumerate(funded):
        amount = 100_000_000 + (supply["next_registration"] if role == "owner" else 0)
        if role == "owner" and browser and browser[-1]:
            amount += 21_000_000_000
        tx = fixture(
            "sign",
            "transfer",
            "/lab/wallet.seed",
            genesis,
            str(nonce + i),
            "0x" + acc[role],
            str(amount),
        )
        rpc("author_submitExtrinsic", tx["extrinsic"])
    step()
    assert all(
        account(role)["free"] > 0
        for role in ("owner", "miner", "validator", "validator-hot")
    )
    rules = dict(
        policy={
            "Epoch": {
                "config": dict(
                    mode="Yuma",
                    tempo=4,
                    permits=2,
                    activity_cutoff=40,
                    bonds_moving_average=975000,
                    kappa=16384,
                    bonds_penalty=0,
                )
            }
        },
        split=dict(miner=4100, reviewers=4100, owner=1800),
        admission="Open",
    )
    paid(
        "register subnet",
        "owner",
        "Subnet",
        "RegisterNamedNetwork",
        dict(
            hotkey=raw("owner-hot"),
            id=asset,
            rules=rules,
            fixed=False,
            lot_size=1,
            max_burn=supply["next_registration"],
        ),
    )
    uid = query({"Netuid": {"asset": asset}})
    for role in ("miner", "validator"):
        paid(
            "register " + role,
            role,
            "Subnet",
            "BurnedRegister",
            dict(netuid=uid, hotkey=raw(role + "-hot"), version=1, max_burn=0),
        )
    paid("start subnet", "owner", "Subnet", "StartCall", dict(netuid=uid))
    until(
        lambda: (
            query({"Holding": {"asset": asset, "account": raw("owner")}})["balance"]
            >= 100_000_000
        ),
        "owner bootstrap",
    )
    paid(
        "fund validator stake",
        "owner",
        "Subnet",
        "Transfer",
        dict(id=asset, to=raw("validator"), amount=100_000_000),
    )
    paid(
        "stake validator",
        "validator",
        "Delegation",
        "Stake",
        dict(asset=asset, validator=raw("validator-hot"), amount=100_000_000),
    )

    def epoch():
        return query({"SubnetEpoch": {"asset": asset}})

    until(lambda: epoch()["members"][2]["permitted"], "validator permit")
    weights = [[1, 65535]]
    if stocktensor:
        from stocktensor_flow import forecasts
        production_work = forecasts(*stocktensor, work, wallet, genesis, asset, keys, rpc, step)
        weights = production_work["weights"]
        if weights != [[1, 65535]]:
            raise ValueError("upstream forecast scores did not select the registered miner")
        destination = Path(anchor).parent / "stocktensor-work.json.gz"
        destination.write_bytes(gzip.compress(json.dumps(production_work).encode(), mtime=0))
    # A deterministic private grading job, using the same offline wallet work signature
    # commands as the worker SDK. Input and returned output have separate transcripts.
    job = secrets.token_bytes(32)
    job_hash = hashlib.sha256(job).hexdigest()
    request = dict(
        genesis=genesis,
        netuid=uid,
        validator=acc["validator-hot"],
        miner=acc["miner-hot"],
        challenge=secrets.token_hex(32),
        expires=int(time.time()) + 120,
        job_sha256=job_hash,
        result_sha256=None,
    )
    signed = local("work-sign", keys / "validator-hot", data={"message": request})
    local("work-verify", data=dict(message=request, proof=signed))
    result = hashlib.sha256(b"SCPT\x00" + job).digest()
    response = dict(request, result_sha256=hashlib.sha256(result).hexdigest())
    signed_result = local("work-sign", keys / "miner-hot", data={"message": response})
    local("work-verify", data=dict(message=response, proof=signed_result))
    for message, proof in [
        (request, {}),
        (dict(response, result_sha256="00" * 32), signed_result),
    ]:
        bad = subprocess.run(
            [wallet, "work-verify"],
            input=json.dumps(dict(message=message, proof=proof)).encode(),
            capture_output=True,
            timeout=15,
        )
        if bad.returncode == 0:
            raise ValueError("wallet accepted invalid work")

    assert (
        time.time() < response["expires"]
        and hashlib.sha256(b"SCPT\x00" + job).digest() == result
    )
    paid(
        "submit work grade",
        "validator-hot",
        "Epoch",
        "SetWeights",
        dict(asset=asset, weights=weights),
    )
    graded = records["submit work grade"]["height"]
    assert epoch()["members"][2]["updated"] == graded
    if stocktensor:
        from types import SimpleNamespace
        from stocktensor_pq import attest_grade
        check_chain = SimpleNamespace(genesis=genesis, wallet=str(wallet), call=rpc, query=query,
                                      head=lambda: (int(rpc("chain_getHeader", parent)["number"], 16), parent))
        receipt = records["submit work grade"]
        attestation = attest_grade(check_chain, keys / "validator-hot", production_work,
                                  dict(height=graded, block=parent, extrinsic_hash=receipt["extrinsic"]))
        target = Path(anchor).parent / "stocktensor-grade.json"
        target.write_text(json.dumps(attestation, indent=2) + "\n")
    last = until(
        lambda: (lambda r: r if r and r["through"] > graded else None)(epoch()["last"]),
        "first graded settlement",
    )
    h = last["through"]
    block = rpc("chain_getBlockHash", h)
    header = rpc("chain_getHeader", block)
    previous = header["parentHash"]
    history = [
        rpc("chain_getHeader", rpc("chain_getBlockHash", i))
        for i in range(400001, h - 1)
    ]
    finality = dict(
        parent=rpc("chain_getHeader", previous),
        header=header,
        ancestry=history,
        certificate=certified[h],
    )
    neurons = query({"Neurons": {"asset": asset}}, previous)
    trust = json.loads(Path(anchor).read_bytes())
    if "successor" in trust:
        last_old = trust["successor"]["startHeight"] - 1
        finality["handoffCertificate"] = json.loads(
            (Path(anchor).parent / f"certificate-{last_old}.json").read_bytes()
        )
    genesis_proof = json.loads(
        (Path(anchor).parent / "genesis-proof.json").read_bytes()
    )
    local("verify-scp-anchor", anchor, data=genesis_proof)
    proven = {}
    witnesses = {}
    for idx, role in enumerate(roles):
        neuron = neurons[idx]
        assert (
            neuron["uid"] == idx
            and neuron["coldkey"] == raw(role)
            and neuron["hotkey"] == raw(role + "-hot")
        )
        operator = bytes(neuron["account"]).hex()
        storage_keys = local("scp-payout-keys", symbol, acc[role], operator)
        payload = dict(
            finality,
            before=rpc("state_getReadProof", storage_keys, previous),
            after=rpc("state_getReadProof", storage_keys, block),
        )
        witnesses[role] = dict(
            cold=acc[role],
            operator=operator,
            before=payload["before"],
            after=payload["after"],
        )
        proven[role] = local(
            "verify-scp-payout", anchor, h, symbol, acc[role], operator, data=payload
        )
        assert proven[role]["credited"] > 0
    assert sum(row["credited"] for row in proven.values()) == last["issued"]
    assert proven["miner"]["mining"] > 0 and proven["validator"]["grossDividend"] > 0
    # Public evidence only. All actor and consensus secret keys stay in the disposable work directory.
    archive = dict(
        finality=finality,
        witnesses=witnesses,
        trust=trust,
        genesisProof=genesis_proof,
        asset=symbol,
        challengeJob=job.hex(),
        result=result.hex(),
        workRequest=dict(message=request, proof=signed),
        workResponse=dict(message=response, proof=signed_result),
    )
    evidence = Path(anchor).parent / "subnet-wallet-proof.json.gz"
    evidence.write_bytes(
        gzip.compress(json.dumps(archive, separators=(",", ":")).encode(), mtime=0)
    )
    if browser:
        from browser_flow import run as check_browser

        result = check_browser(*browser, work, genesis, local, query, step, rpc, keys)
        (Path(anchor).parent / "browser-cli.json").write_text(
            json.dumps(result, indent=2) + "\n"
        )
    if rpc("state_getRuntimeVersion", parent)["specVersion"] >= 41:
        # The faucet attends every private block. Check the first funded plan, its cap, and
        # cancellation on chain, including the fee credited to the next parent escrow.
        actor = bytes.fromhex(identity["account"].removeprefix("0x"))
        q = {"Account":{"account":list(actor)}}
        plan_query = {"RewardBuyPlan":{"account":list(actor)}}
        def plan_tx(call):
            prior = query(q)
            tx = local("sign", work / "wallet.seed", data=dict(genesis=genesis,nonce=prior["nonce"],
                       action={"Paid":{"fee":"Native","call":{"RewardBuy":call}}}))
            assert rpc("author_submitExtrinsic",tx["extrinsic"]) == tx["extrinsic_hash"]
            height = step()
            receipt = query({"Receipt":{"tx":list(bytes.fromhex(tx["tx_id"]))}})
            assert receipt["error"] is None and receipt["fee"] == 100_000
            return height, prior["free"]
        def gross():
            return int.from_bytes(bytes.fromhex(rpc("state_call","SiltApi_staking_reward","0x"+actor.hex(),parent)[2:]),"little")
        cap = 100_000_000
        opened, prior = plan_tx({"ConfigureAttendance":dict(asset=asset,bps=2500,max_price=3,max_spend=cap)})
        first = query(plan_query)
        assert first["pending"] == min(cap, gross() // 4)
        assert query(q)["free"] == prior - 100_000 + gross() - first["pending"]
        previous = parent
        height = step()
        block_body = rpc("chain_getBlock",parent)["block"]
        plan_keys = local("scp-attendance-plan-keys",actor.hex())
        plan_witness = dict(ancestry=[rpc("chain_getHeader",rpc("chain_getBlockHash",i)) for i in range(400001,height-1)],
            parent=rpc("chain_getHeader",previous), header=block_body["header"], extrinsics=block_body["extrinsics"],
            certificate=certified[height], attendancePlan=True,
            before=rpc("state_getReadProof",plan_keys,previous), after=rpc("state_getReadProof",plan_keys,parent))
        if "successor" in trust:
            plan_witness["handoffCertificate"]=json.loads((Path(anchor).parent/"certificate-400001.json").read_bytes())
        verified_split = local("verify-scp-participation",anchor,height,actor.hex(),data=plan_witness)
        (Path(anchor).parent/"attendance-plan-proof.json.gz").write_bytes(gzip.compress(json.dumps(plan_witness,separators=(",",":")).encode(),mtime=0))
        full = query(plan_query)
        assert full["pending"] == cap and full["next_execution"] == first["next_execution"]
        closed, prior = plan_tx("Cancel")
        assert query(plan_query) is None and query(q)["free"] == prior - 100_000 + gross() + cap
        account_before = query(q)
        obsolete = {
            "bond": {"Bond": {"amount": 1_000_000_000}},
            "nominate": {"Nominate": {"amount": 1_000_000_000, "targets": [raw("validator-hot")]}},
            "auto-restake": {"Paid": {"fee": "Native", "call": {"Stake": {"SetPayee": {"destination": "Staked"}}}}},
        }
        refused = {}
        for label, action in obsolete.items():
            tx = local("sign", work / "wallet.seed", data=dict(genesis=genesis, nonce=account_before["nonce"], action=action))
            refused[label] = rpc("author_submitExtrinsic", tx["extrinsic"], reject=True)
        assert not rpc("author_pendingExtrinsics") and query(q) == account_before
        ledger = dict(configured=opened, cancelled=closed, firstReserved=first["pending"], cap=cap,
                      refunded=cap, walletProof=verified_split, fee=100000, grossAtCancellation=gross(), checkedFreeBalance=True,
                      obsoleteSignedCallsRejected=refused, rejectedCallsLeftNonceAndBalanceUnchanged=True)
        (Path(anchor).parent / "attendance-plan.json").write_text(json.dumps(ledger,indent=2)+"\n")
    return dict(
        walletProofSha256=hashlib.sha256(evidence.read_bytes()).hexdigest(),
        genesis=genesis,
        terminal=json.loads(Path(anchor).read_bytes())["terminal"],
        netuid=uid,
        asset=symbol,
        scope="Private SDK node, native wallet-signed extrinsics, local signed work fixture and independently verified finalized trie reads.",
        transactions=records,
        signedJobSha256=job_hash,
        resultSha256=response["result_sha256"],
        rejectedWork=["unsigned job", "modified signed result"],
        gradeHeight=graded,
        firstGradedPayoutHeight=h,
        block=block,
        proofs=proven,
        passed=True,
    )
