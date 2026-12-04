"""Verify canonical block issuance, fees and signer credits on all five archive nodes."""
import inspect
import json

from checks import digest
from sdk_docker import CLIENTS, parallel, require, wait
from sdk_equal_votes import payout_block


def read_history(chain, first, last, accounts, terminal):
    # This function also runs inside each node, which only has the installed client modules.
    import hashlib
    from sdk_custody import issuance
    from sdk_wallet import MAX_BLOCK_ITEM_BYTES, extrinsic_bytes, require
    from silt_cli_status import Scale, certified_phases
    from silt_rewards import RECENT_KEY, receipt_fees

    def validator_accounts(block):
        free, nonces = {}, {}
        for who in accounts:
            # SCALE holder::Query::Account and Answer::Account both use index 1.
            account = Scale(chain.call("state_call", "SiltApi_holder_query", "0x01" + who, block))
            require(account.number(1) == 1, "unexpected holder account API")
            free[who], nonces[who] = account.number(8), account.number(8)
        return free, nonces

    height, block = chain.head()
    require(height >= last, "node has not finalized the audit endpoint")
    # Follow parents from this node's finalized head. Do not count unfinalized forks.
    while height > last:
        header = chain.call("chain_getHeader", block)
        require(int(header["number"], 16) == height, "invalid finalized height index")
        block = header["parentHash"]
        height -= 1
    records = []
    while height >= first:
        record = chain.call("chain_getBlock", block)
        body = record["block"]
        header = body["header"]
        require(int(header["number"], 16) == height and chain.call("chain_getBlockHash", height) == block,
                "node's block height disagrees with its finalized ancestry")
        parent = header["parentHash"]
        proofs = [p for engine, p in record["justifications"] or [] if extrinsic_bytes(engine) == b"SILT"]
        require(len(proofs) == 1, "expected exactly one Silt justification on a finalized block")
        phases = [certified_phases(proofs[0], chain.genesis, parent, height, block, who) for who in accounts]
        require(all(sum(phase in votes for votes in phases) >= 3 for phase in ("prepare", "commit")),
                "finality certificate lacks three distinct elected signers in both phases")
        txs = []
        for xt in body["extrinsics"][1:]:
            wire = extrinsic_bytes(xt, limit=MAX_BLOCK_ITEM_BYTES)
            data = Scale(xt, byte_limit=MAX_BLOCK_ITEM_BYTES)
            size = data.length(MAX_BLOCK_ITEM_BYTES)
            require(size == len(wire) - data.offset and bytes(data.take(3)) == bytes([5, 2, 1]),
                    "expected bare v5 SiltTransactions::submit after the staking inherent")
            nonce = int.from_bytes(wire[data.offset:data.offset + 8], "little")
            txs.append(dict(id=hashlib.blake2b(wire[data.offset:], digest_size=32).hexdigest(),
                            wireHash="0x" + hashlib.blake2b(wire, digest_size=32).hexdigest(), nonce=nonce))
        recent = chain.call("state_getStorage", RECENT_KEY, block)
        count = 0 if recent is None else Scale(recent).length(64)
        require(count == len(txs), "chain receipt count differs from signed extrinsic count")
        fees = receipt_fees(recent)
        supply = Scale(chain.call("state_call", "SiltApi_holder_query", "0x00", block))
        require(supply.number(1) == 0, "unexpected holder supply API")
        pow_issued, pos_issued, burned = [supply.number(8) for _ in range(3)]
        require(pow_issued == issuance(terminal) and pos_issued == issuance(height) - issuance(terminal),
                f"wrong cumulative SILT issuance at {height}")
        credits = {}
        for who in accounts:
            credit = Scale(chain.call("state_call", "SiltApi_staking_reward", "0x" + who, block))
            credits[who] = credit.number(8)
            credit.finish()
        subsidy = issuance(height) - issuance(height - 1)
        require(sum(credits.values()) == subsidy + fees, "block credits differ from subsidy plus fees")
        free, nonces = validator_accounts(block)
        records.append(dict(height=height, block=block, parent=parent, stateRoot=header["stateRoot"],
                            signedTransactions=txs, feeGrains=fees, receiptsSha256=hashlib.sha256(
                                bytes.fromhex(recent[2:]) if recent else b"").hexdigest(),
                            powIssuedGrains=pow_issued, posIssuedGrains=pos_issued, burnedGrains=burned,
                            subsidyGrains=subsidy, creditsGrains=credits,
                            validatorFreeGrains=free, validatorNonces=nonces))
        height, block = height - 1, parent
    records.reverse()
    before, nonces = validator_accounts(block)
    # Validators neither trade nor sponsor fees in this fixture. Verify the money landed in
    # the spendable balances, independently of the reported staking credits.
    for row in records:
        require(row["validatorNonces"] == nonces, "validator sent an unexpected transaction during the audit")
        after = row["validatorFreeGrains"]
        require(all(after[who] - before[who] == row["creditsGrains"][who] for who in accounts),
                f"spendable validator balances did not receive the reward exactly once at {row['height']}")
        before = after
    return records


def audit_finalized(chain, meta, first, last):
    """Audit the inclusive finalized height range after the first staking block."""
    validators = meta["validators"]
    nodes = [*validators, meta["observer"]]
    accounts = sorted(n.account for n in validators)
    terminal = meta["launch"]["finalMiningHeight"]
    require(terminal + 2 <= first <= last and len(set(accounts)) == 4, "invalid four-seat staking audit window")
    wait("all peers finalized the trade audit endpoint", lambda: min(parallel(nodes, lambda n: n.final())) >= last)
    records = read_history(chain, first, last, accounts, terminal)
    # Local justifications may have different valid signer subsets for the same hash. Each
    # peer checks its own proof. The digest compares the canonical ledger and reward state.
    script = f"""import sys, json, hashlib
sys.path.insert(0, sys.argv[1])
from sdk_wallet import Chain
{inspect.getsource(read_history)}
endpoint, genesis, first, last, accounts, terminal = json.load(sys.stdin)
rows = read_history(Chain("silt-wallet", endpoint, genesis), first, last, accounts, terminal)
print(hashlib.sha256(json.dumps(rows, separators=(",", ":")).encode()).hexdigest())
"""
    def node_digest(node):
        return node.inside("python3", "-c", script, CLIENTS,
                           stdin=json.dumps([node.endpoint, node.genesis, first, last, accounts, terminal]), timeout=300)

    expected = digest(records)
    readbacks = dict(zip([f"validator-{n.index}" for n in validators] + ["observer"],
                         parallel(nodes, node_digest)))
    require(all(d == expected for d in readbacks.values()), "finalized block or reward history differs across peers")
    ids, used_nonces = set(), set()
    for row in records:
        paid = payout_block(chain, row["height"], row["parent"], accounts, fees=row["feeGrains"])
        require(paid["block"] == row["block"] and paid["paidGrains"] == row["creditsGrains"],
                "actual signer credits differ from the parent signatures and backing")
        row["rewardedParentSigners"] = paid["signers"]
        fee = 0
        for tx in row["signedTransactions"]:
            require(tx["id"] not in ids, "same signed transaction finalized twice")
            receipt = chain.query({"Receipt": {"tx": list(bytes.fromhex(tx["id"]))}}, row["block"])
            require(receipt and bytes(receipt["tx"]).hex() == tx["id"] and receipt["nonce"] == tx["nonce"]
                    and receipt["error"] is None, "missing, mismatched or unsuccessful on-chain trade receipt")
            signer_nonce = (bytes(receipt["account"]).hex(), tx["nonce"])
            require(signer_nonce not in used_nonces, "two finalized transactions spent the same account nonce")
            ids.add(tx["id"])
            used_nonces.add(signer_nonce)
            fee += receipt["fee"]
        require(fee == row["feeGrains"], "transaction fees and runtime receipt totals differ")
    return dict(firstHeight=first, lastHeight=last, blockCount=len(records), uniqueSignedTransactions=len(ids),
                subsidyGrains=sum(row["subsidyGrains"] for row in records), feeGrains=sum(row["feeGrains"] for row in records),
                signerCreditGrains=sum(sum(row["creditsGrains"].values()) for row in records),
                finalizedLedgerSha256=expected, independentNodeDigests=readbacks, blocks=records)
