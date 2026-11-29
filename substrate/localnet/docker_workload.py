"""Run the shipped research and service clients on five connected Docker nodes.

Invoked by docker_handoff.py after consensus recovery. Only public requests and
research artifacts cross wallet boundaries. Keys stay inside their containers.
"""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import time

from handoff import require


# The local public RPC stays on loopback in each container.
READ = """
import json, sys, time, urllib.request
port, path, floor = sys.argv[1:]
def get(route):
    with urllib.request.urlopen('http://127.0.0.1:' + port + route, timeout=5) as r:
        return r.read()
end = time.monotonic() + 60
while int(floor) and json.loads(get('/sync/tip'))['finalized'] < int(floor):
    if time.monotonic() > end:
        raise TimeoutError('node did not reach the required finalized height ' + floor)
    time.sleep(.15)
sys.stdout.buffer.write(get(path))
"""
START_PROVIDER = """
import subprocess, sys
with open(sys.argv[1], 'xb') as log:
    proc = subprocess.Popen(sys.argv[2:], stdin=subprocess.DEVNULL, stdout=log,
                            stderr=subprocess.STDOUT, start_new_session=True)
print(proc.pid)
"""
STOP_PROVIDER = """
import os, pathlib, signal, sys
pid = int(sys.argv[1]); argv = pathlib.Path(f'/proc/{pid}/cmdline').read_bytes().split(b'\\0')
if b'/opt/silt/substrate/clients/service_provider.py' not in argv or sys.argv[2].encode() not in argv:
    raise RuntimeError('unexpected service process')
os.kill(pid, signal.SIGTERM)
"""


def execute(node, *args, data=None, failure=None):
    command = ["docker", "exec"] + (["-i"] if data is not None else [])
    result = subprocess.run(
        [*command, node["name"], *map(str, args)], input=data, text=True, capture_output=True, timeout=130
    )
    if failure:
        require(
            result.returncode != 0 and failure in result.stderr,
            f"expected {failure}: {result.stderr[-800:]}",
        )
        return result.stderr
    require(result.returncode == 0, f"{node['name']} {args[0]} failed: {result.stderr[-1600:]}")
    return result.stdout.strip()


def rpc(node, path, floor=0):
    return json.loads(execute(node, "python3", "-c", READ, node["rpc"], path, floor))


def put_text(node, path, data, *, overwrite=False):
    program = "import sys; from pathlib import Path\nwith Path(sys.argv[1]).open(sys.argv[2]) as f: f.write(sys.stdin.read())"
    execute(node, "python3", "-c", program, path, "w" if overwrite else "x", data=data)


def run(topology):
    voters = topology["validators"]
    observer = topology["observer"]
    nodes = [*voters, observer]
    require(len({n["name"] for n in nodes}) == 5, "expected five distinct node containers")
    role_nodes = dict(zip(("owner", "reviewer_a", "reviewer_b", "provider", "worker"), nodes))
    role_nodes["funder"] = voters[0]
    folders = {role: execute(node, "mktemp", "-d") for role, node in role_nodes.items()}
    keys = {role: path + "/holder.key" for role, path in folders.items() if role != "funder"}
    accounts = {role: execute(role_nodes[role], "silt-node", "keygen", key) for role, key in keys.items()}
    keys["funder"] = voters[0]["home"] + "/operator.key"
    require(len(set(accounts.values())) == 5, "participant keys must be distinct")
    latest = topology["height"]
    receipts = {}

    def arguments(role, client, *args):
        return [
            "python3",
            f"/opt/silt/substrate/clients/{client}.py",
            "--node",
            "silt-node",
            "--genesis",
            topology["spec"],
            "--port",
            role_nodes[role]["rpc"],
            "--key",
            keys[role],
            *args,
        ]

    def invoke(role, *args, client="research", failure=None):
        rpc(role_nodes[role], "/sync/tip", latest)
        output = execute(role_nodes[role], *arguments(role, client, *args), failure=failure)
        return None if failure else json.loads(output)

    def paid(label, role, *args, client="research"):
        nonlocal latest
        output = invoke(role, *args, client=client)
        receipt = output.get("purchase", output.get("receipt", output))
        require(receipt["tx"] and receipt["height"] > latest, f"{label} receipt did not advance")
        receipts[label] = {
            k: receipt[k]
            for k in ("height", "tx", "fee", "sold", "change", "hash", "block_hash")
            if k in receipt
        }
        latest = receipt["height"]
        return output

    initial = invoke("worker", "status")
    require(initial["silt_grains"] == 0, "worker already held native currency")
    funding = invoke("funder", "status")
    require(funding["silt_grains"] >= 1_152_000_000, "mining account needs sufficient mature SILT")
    paid("fund_owner", "funder", "fund", "--to", accounts["owner"], "--silt-grains", 1_100_000_000)
    paid("fund_provider", "funder", "fund", "--to", accounts["provider"], "--silt-grains", 50_000_000)
    brief, artifact = "Give the sum of the first four positive integers.", "1+2+3+4=10"
    for role in ("owner", "worker", "reviewer_a", "reviewer_b"):
        put_text(role_nodes[role], folders[role] + "/brief", brief)
        put_text(role_nodes[role], folders[role] + "/result", artifact)
    rules = folders["owner"] + "/rules"
    put_text(role_nodes["owner"], rules, "Both reviewers independently check the arithmetic.")
    paid(
        "registration",
        "owner",
        "register",
        "--asset",
        "SCI",
        "--rules",
        rules,
        "--reviewer",
        accounts["reviewer_a"],
        "--reviewer",
        accounts["reviewer_b"],
        "--max-burn-grains",
        1_000_000_000,
    )
    deadline = latest + 180
    paid(
        "assignment",
        "owner",
        "open",
        "--asset",
        "SCI",
        "--worker",
        accounts["worker"],
        "--brief",
        folders["owner"] + "/brief",
        "--deadline",
        deadline,
    )
    for role in ("worker", "reviewer_a", "reviewer_b"):
        local = folders[role] + "/request.json"
        owner_copy = folders["owner"] + "/" + role + ".json"
        worker = role == "worker"
        request = invoke(
            role,
            "prepare-submit" if worker else "prepare-vote",
            "--asset",
            "SCI",
            "--brief",
            folders[role] + "/brief",
            "--artifact",
            folders[role] + "/result",
            "--out",
            local,
            *([] if worker else ["--approve"]),
        )
        if worker:
            invoke(
                role,
                "execute",
                "--request",
                local,
                "--sponsor",
                accounts["owner"],
                failure="missing fee grant",
            )
        put_text(role_nodes["owner"], owner_copy, json.dumps(request))
        paid(
            role + "_grant",
            "owner",
            "grant",
            "--request",
            owner_copy,
            "--to",
            accounts[role],
            "--valid-until",
            deadline,
        )
        paid(role, role, "execute", "--request", local, "--sponsor", accounts["owner"])
        if worker:
            invoke(
                role,
                "execute",
                "--request",
                local,
                "--sponsor",
                accounts["owner"],
                failure="stale participant nonce",
            )
    reward = invoke("worker", "status", "--asset", "SCI")
    require(
        reward["subnet"]["last"]["verdict"] == "Accepted"
        and reward["subnet"]["registration_burn"] == 1_000_000_000
        and reward["subnet"]["issued"] == 250_000_000
        and reward["balance_grains"] == 125_000_000
        and not reward["book"]["bids"]
        and not reward["book"]["asks"],
        "incorrect research payout or burn",
    )
    for role in ("reviewer_a", "reviewer_b"):
        require(
            invoke(role, "status", "--asset", "SCI")["balance_grains"] == 62_500_000,
            "incorrect reviewer payout",
        )
    paid(
        "bid", "owner", "bid", "--asset", "SCI", "--quantity-grains", 500_000, "--silt-grains-per-lot", 2000
    )
    spend = paid(
        "spend",
        "worker",
        "spend",
        "--asset",
        "SCI",
        "--to",
        accounts["owner"],
        "--token-grains",
        1,
        "--min-price",
        2000,
        "--max-fee-token-grains",
        500_000,
        "--max-change-grains",
        0,
        "--valid-until",
        deadline,
    )
    proof = json.loads(
        execute(
            observer,
            "silt-node",
            "wallet",
            "receipt",
            "--port",
            observer["rpc"],
            "--height",
            spend["height"],
            "--tx-id",
            spend["tx"],
        )
    )
    fee = proof["receipt"]
    require(
        proof["block_hash"] == spend["hash"]
        and fee["error"] is None
        and (fee["fee"], fee["asset_sold"], fee["native_change"]) == (1_000_000, 500_000, 0),
        "incorrect fee sale or change",
    )
    receipts["spend"].update(asset_sold=fee["asset_sold"], native_change=fee["native_change"])

    provider = role_nodes["provider"]
    endpoint = f"http://{provider['ip']}:8700"
    pdir, wdir = folders["provider"], folders["worker"]
    record, delivery, attestation = (
        wdir + "/" + name for name in ("order.json", "delivery", "attestation.json")
    )

    def publish(label, window):
        return paid(
            label,
            "provider",
            "publish",
            "--asset",
            "SCI",
            "--price-grains",
            1,
            "--window",
            window,
            "--sponsorship-grains",
            3_000_000,
            "--endpoint",
            endpoint,
            client="service_provider",
        )["offer"]

    def buy(label, offer, path):
        return paid(
            label,
            "worker",
            "buy",
            "--offer",
            offer,
            "--record",
            path,
            "--request",
            wdir + "/result",
            "--asset",
            "SCI",
            "--max-price-grains",
            1,
            "--valid-until",
            latest + 64,
            "--endpoint",
            endpoint,
            client="service_buyer",
        )

    offer = publish("service_offer", 64)
    bought = buy("purchase", offer, record)
    rpc(provider, "/sync/tip", latest)
    require(bought["purchase"]["payment_preview"]["price_tokens"] == "0.000000001", "wrong invoice")
    server_args = arguments(
        "provider",
        "service_provider",
        "serve",
        "--offer",
        offer,
        "--listen",
        8700,
        "--bind",
        provider["ip"],
    )
    log = pdir + "/service.log"
    pid = execute(provider, "python3", "-c", START_PROVIDER, log, *server_args)
    try:
        stop = time.monotonic() + 15
        while '"ready": true' not in execute(provider, "cat", log):
            require(time.monotonic() < stop, "HTTP provider failed to become ready")
            time.sleep(0.2)
        received = invoke(
            "worker",
            "download",
            "--record",
            record,
            "--request",
            wdir + "/result",
            "--file",
            delivery,
            "--attestation",
            attestation,
            client="service_buyer",
        )
        require(
            received["sha384"] == hashlib.sha384(artifact.encode()).hexdigest(),
            "received different research artifact",
        )
        put_text(observer, delivery, artifact + "changed", overwrite=True)
        accept = ("accept", "--record", record, "--file", delivery, "--attestation", attestation)
        invoke("worker", *accept, client="service_buyer", failure="altered local echo file")
        put_text(observer, delivery, artifact, overwrite=True)
        paid("delivery", "worker", *accept, client="service_buyer")
    finally:
        execute(provider, "python3", "-c", STOP_PROVIDER, pid, offer)
    paid("close_offer", "provider", "close", "--offer", offer, client="service_provider")
    second = publish("refund_offer", 4)
    refund_file = wdir + "/refund.json"
    buy("refund_purchase", second, refund_file)
    paid("close_with_pending_order", "provider", "close", "--offer", second, client="service_provider")
    paid("refund", "worker", "refund", "--record", refund_file, client="service_buyer")
    final = invoke("worker", "status", "--asset", "SCI")
    require(
        (final["silt_grains"], final["balance_grains"]) == (0, 124_499_998), "wrong final buyer balances"
    )
    require(
        invoke("provider", "status", "--asset", "SCI")["balance_grains"] == 1, "provider payment differs"
    )
    economy = rpc(observer, f"/economy/{latest}", latest)
    net = next(s for s in economy["subnets"] if bytes(s["id"]) == b"SCI")
    require(
        not economy["offers"]
        and not economy["purchases"]
        and net["service_escrow"] == 0
        and net["subnet"]["issued"] == 250_000_000,
        "service escrow or issuance differs",
    )
    blocks = [rpc(node, f"/block/{latest}", latest) for node in nodes]
    require(
        len({(b["genesis"], b["hash"], b["stateRoot"]) for b in blocks}) == 1, "settlement history differs"
    )
    for row in receipts.values():
        block = rpc(observer, f"/block/{row['height']}")
        require(
            block["hash"] == row.get("hash", row.get("block_hash")), "receipt height changed canonical hash"
        )
    return dict(
        genesis=initial["genesis"],
        roles={
            role: {"container": role_nodes[role]["name"], "account": account}
            for role, account in accounts.items()
        },
        research_issued=250_000_000,
        worker_reward=125_000_000,
        reviewer_reward_each=62_500_000,
        registration_burn=1_000_000_000,
        resting_orders_at_reward=0,
        buyer_silt_start=initial["silt_grains"],
        buyer_silt_end=final["silt_grains"],
        buyer_sci_end=final["balance_grains"],
        fee=fee["fee"],
        sold_to_pay_fee=fee["asset_sold"],
        fee_change=fee["native_change"],
        provider_paid_sci=1,
        authenticated_sha384=received["sha384"],
        altered_delivery_refused=True,
        provider_offline_at_refund=True,
        unfunded_work_refused=True,
        spent_nonce_refused=True,
        service_escrow_end=net["service_escrow"],
        agreeing_nodes=len(blocks),
        finalized_height=latest,
        block_hash=blocks[0]["hash"],
        state_root=blocks[0]["stateRoot"],
        transactions=receipts,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--topology", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    if args.report.exists():
        parser.error("choose a fresh report path")
    report = run(json.loads(args.topology.read_bytes()))
    with args.report.open("x") as out:
        json.dump(report, out, indent=2)
        out.write("\n")
