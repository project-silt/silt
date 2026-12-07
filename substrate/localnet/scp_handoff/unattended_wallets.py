"""Exercise 65 real attendance clients against the live local validator gateways."""

from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import time
from native_handoff import call

# Wallet's peer-side transport sits in v0's namespace. It sends all 65 signed
# messages to the three other validators over their authenticated private gateways.
SUBMIT = r"""
import json,sys,time,urllib.request
from concurrent.futures import ThreadPoolExecutor
data=json.load(sys.stdin)
def send(port,route,fields):
    body=json.dumps(dict(height=data['height'],parent=data['parent'],**fields)).encode()
    url='http://127.0.0.1:'+str(port)+'/attendance/'+route
    end=time.monotonic()+6
    while True:
        try:
            with urllib.request.urlopen(urllib.request.Request(url,body),timeout=6) as r:
                return json.load(r)
        except OSError:
            if time.monotonic()>=end: raise
            time.sleep(.1)
ports=[30341,30342,30343]
with ThreadPoolExecutor(3) as pool:
    acks=list(pool.map(lambda p:send(p,'ackBatch',dict(votes=data['votes'])),ports))
    items=[dict(vote=v,acks=[a[i] for a in acks]) for i,v in enumerate(data['votes'])]
    if not all(pool.map(lambda p:send(p,'protectBatch',dict(items=items)),ports)):raise ValueError('missing protection')
print(json.dumps(dict(remoteWitnesses=3,certifiedReceipts=len(items),acksPerReceipt=len(acks))))
"""


def fund(accounts, observers):
    def submit(node):
        for _, tx in accounts:
            observers.rpc(node, "author_submitExtrinsic", tx)

    with ThreadPoolExecutor(len(observers.nodes)) as pool:
        list(pool.map(submit, observers.nodes))


def exercise(accounts, observers, status, hosts, work, seeds, genesis):
    node = observers.nodes[0]
    keys = {a["account"]: a["freeStorage"] for a, _ in accounts}

    def balances(at):
        result = observers.rpc(node, "state_queryStorageAt", list(keys.values()), at)
        changes = dict(result[0]["changes"])
        return {
            owner: int.from_bytes(bytes.fromhex(changes[k][2:]), "little")
            for owner, k in keys.items()
        }

    deadline = time.monotonic() + 200
    last_probed = None
    while time.monotonic() < deadline:
        live = status("v0")["operator"]
        if live["height"] < 400002 or last_probed == live["head"]:
            time.sleep(0.2)
            continue
        last_probed = live["head"]
        parent = "0x" + last_probed
        initial = balances(parent)
        if not all(v == 900_000 for v in initial.values()):
            continue
        height = live["height"]
        votes = json.loads(
            call(
                [
                    "node",
                    Path(__file__).with_name("paged_fixture.mjs"),
                    "wallet-votes",
                    work / "page-accounts",
                    seeds,
                    genesis,
                    str(height),
                    parent,
                ]
            )
        )
        answer = json.loads(
            call(
                ["docker", "exec", "-i", hosts["v0"], "python", "-c", SUBMIT],
                input=json.dumps(dict(height=height, parent=last_probed, votes=votes)),
            )
        )
        break
    else:
        raise ValueError("65 bonds did not become visible in time")
    while (
        time.monotonic() < deadline and status("v0")["operator"]["height"] < height + 2
    ):
        time.sleep(0.25)
    first = observers.rpc(node, "chain_getBlockHash", height + 1)
    second = observers.rpc(node, "chain_getBlockHash", height + 2)
    paid64 = balances(first)
    final = balances(second)
    body = observers.rpc(node, "chain_getBlock", parent)["block"]["extrinsics"]
    orders = {tx for _, tx in accounts}
    pot = 250_000_000 + 100_000 * len(orders.intersection(body))
    owners = sorted(keys)
    expected = [pot // 65 + int((i - (height - 1)) % 65 < pot % 65) for i in range(65)]
    if [paid64[o] - initial[o] for o in owners] != expected[:64] + [0]:
        raise ValueError("first autonomous payout page differs from expected shares")
    if [final[o] - initial[o] for o in owners] != expected:
        raise ValueError("second autonomous payout page differs from expected shares")
    return dict(
        **answer,
        parentHeight=height,
        parentHash=parent,
        blocks=[first, second],
        paidWallets=65,
        pages=[64, 1],
        escrowGrains=pot,
        paidGrains=sum(expected),
    )
