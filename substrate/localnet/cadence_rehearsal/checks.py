"""Shared Docker cadence checks for replica agreement and signed transfers."""
import hashlib
import json

from sdk_docker import CLIENTS, require
from sdk_wallet import local


def digest(records):
    return hashlib.sha256(json.dumps(records, separators=(",", ":")).encode()).hexdigest()


def verify_replica(node, first, last, accounts):
    # Read the local finalized chain and account credits inside each independent node.
    script = """
import hashlib, json, sys
sys.path.insert(0, sys.argv[1])
from sdk_wallet import Chain
endpoint, genesis, first, last, accounts = json.load(sys.stdin)
c = Chain("silt-wallet", endpoint, genesis)
assert c.head()[0] >= last
rows = []
for height in range(first, last+1):
    h = c.call("chain_getBlockHash", height)
    credits = [c.call("state_call", "SiltApi_staking_reward", "0x"+a, h) for a in accounts]
    assert all(len(bytes.fromhex(s[2:])) == 8 for s in credits)
    rows.append([height, h, [int.from_bytes(bytes.fromhex(s[2:]),"little") for s in credits]])
print(hashlib.sha256(json.dumps(rows,separators=(",",":")).encode()).hexdigest())
"""
    return node.inside(
        "python3",
        "-c",
        script,
        CLIENTS,
        stdin=json.dumps([node.endpoint, node.genesis, first, last, accounts]),
        timeout=240,
    )


def send_transfers(chain, key, receiver, count):
    """Submit distinct signed transactions, then reconcile receipts and wallet balances."""
    sender = local(chain.wallet, "address", key)["account"]
    accounts = [list(bytes.fromhex(account)) for account in (sender, receiver)]
    start, parent = chain.head()

    def balances(block):
        return [chain.query({"Account": {"account": account}}, block) for account in accounts]

    before = balances(parent)
    amount = 10_000_000
    action = {"Transfer": {"to": accounts[1], "amount": amount}}
    payments = [
        local(chain.wallet, "sign", key, data={"genesis": chain.genesis, "nonce": nonce, "action": action})
        for nonce in range(before[0]["nonce"], before[0]["nonce"] + count)
    ]
    for payment in payments:
        chain.submit(payment)

    reports = []
    for payment in payments:
        record = chain.wait(payment, start, parent=parent)
        receipt = record["receipt"]
        require(record["finalized"] and receipt and receipt["fee"] > 0 and receipt["error"] is None
                and receipt["nonce"] == payment["nonce"] and receipt["account"] == accounts[0],
                "failed signed transfer or receipt identity mismatch")
        reports.append(dict(height=record["height"], block=record["block"], txId=record["tx_id"], sender=sender,
                            recipient=receiver, amountGrains=amount, feeGrains=receipt["fee"], senderNonce=receipt["nonce"]))

    after = balances(reports[-1]["block"])
    require(before[0]["free"] - after[0]["free"] == count * amount + sum(r["feeGrains"] for r in reports)
            and after[1]["free"] - before[1]["free"] == count * amount
            and after[0]["nonce"] == before[0]["nonce"] + count, "signed transfers did not reconcile")
    return reports


def tcp_rtt(node, peer):
    script = """
import json, socket, sys, time
samples = []
for i in range(5):
    begin = time.monotonic_ns()
    with socket.create_connection((sys.argv[1], 30333), timeout=5):
        samples.append(round((time.monotonic_ns() - begin) / 1e6, 2))
print(json.dumps(samples))
"""
    return json.loads(node.inside("python3", "-c", script, node.addr(peer)))
