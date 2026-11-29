"""Run an independently started echo provider and buyer against a fresh three-node chain."""

import argparse
import hashlib
import json
import selectors
import shutil
import subprocess
import sys
import tempfile
from contextlib import contextmanager
from pathlib import Path
from economy_network import (
    BASE_FEE,
    GRAIN,
    Wallet,
    asset_view,
    network,
    new_wallet,
    token_balance,
)
from handoff import account_entry, require, reserve_ports, wait_for
from subnet_economy import register, subnet

CLIENTS = Path(__file__).resolve().parents[1] / "clients"


def run_offers(
    binary, spec, folders, participants, ticker, height, economy, request_bytes
):
    """Two holder processes exchange signed delivery bytes; the provider stops before the refund."""

    def args(role, commands):
        key, port = participants[role]
        return [
            sys.executable,
            str(CLIENTS / ("service_" + role + ".py")),
            "--node",
            str(binary),
            "--port",
            str(port),
            "--genesis",
            str(spec),
            "--key",
            str(key),
            *map(str, commands),
        ]

    def command(role, *commands, fail=False):
        proc = subprocess.run(
            args(role, commands),
            cwd=folders[role],
            capture_output=True,
            text=True,
            timeout=110,
        )
        if fail:
            require(proc.returncode != 0, "unexpected command success")
            return proc.stderr.strip()
        require(proc.returncode == 0, proc.stderr[-600:])
        return json.loads(proc.stdout)

    @contextmanager
    def server(offer, port):
        with (folders["provider"] / "server.log").open("ab") as log:
            proc = subprocess.Popen(
                args("provider", ["serve", "--offer", offer, "--listen", port]),
                cwd=folders["provider"],
                stdout=subprocess.PIPE,
                stderr=log,
            )
            try:
                with selectors.DefaultSelector() as ready:
                    ready.register(proc.stdout, selectors.EVENT_READ)
                    require(ready.select(15), "provider startup timeout")
                require(
                    json.loads(proc.stdout.readline())["ready"],
                    "provider failed to start",
                )
                yield proc.pid
            finally:
                proc.terminate()
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=5)

    events = {}
    endpoint_port = reserve_ports(1)[0]
    endpoint = f"http://127.0.0.1:{endpoint_port}"

    def publish(window):
        return command(
            "provider",
            "publish",
            "--asset",
            ticker,
            "--price-grains",
            1,
            "--window",
            window,
            "--sponsorship-grains",
            3 * BASE_FEE,
            "--endpoint",
            endpoint,
        )

    request = folders["buyer"] / "request.txt"
    request.write_bytes(request_bytes)

    def buy(offer, out):
        return command(
            "buyer",
            "buy",
            "--offer",
            offer,
            "--record",
            out,
            "--asset",
            ticker,
            "--max-price-grains",
            1,
            "--request",
            request,
            "--endpoint",
            endpoint,
            "--valid-until",
            height() + 64,
        )

    offer = events["publish"] = publish(64)
    record = folders["buyer"] / "paid.json"
    bought = events["buy"] = buy(offer["offer"], record)
    require(
        bought["purchase"]["payment_preview"]["price_tokens"] == "0.000000001",
        "invoice grains absent from preview",
    )
    file = folders["buyer"] / "download.txt"
    attest = folders["buyer"] / "delivery.json"
    with server(offer["offer"], endpoint_port):
        downloaded = command(
            "buyer",
            "download",
            "--record",
            record,
            "--request",
            request,
            "--file",
            file,
            "--attestation",
            attest,
        )
        good = file.read_bytes()
        file.write_bytes(good + b"changed")
        err = command(
            "buyer",
            "accept",
            "--record",
            record,
            "--file",
            file,
            "--attestation",
            attest,
            fail=True,
        )
        require("altered local echo file" in err, "corruption was not detected")
        require(
            any(bytes(k).hex() == bought["order"] for k, _ in economy()["purchases"]),
            "altered bytes closed order",
        )
        file.write_bytes(good)
        events["delivery"] = command(
            "buyer",
            "accept",
            "--record",
            record,
            "--file",
            file,
            "--attestation",
            attest,
        )
    events["close"] = command("provider", "close", "--offer", offer["offer"])
    expiring = events["second_offer"] = publish(3)
    record2 = folders["buyer"] / "refund.json"
    events["second_buy"] = buy(expiring["offer"], record2)
    events["close_pending"] = command("provider", "close", "--offer", expiring["offer"])
    events["refund"] = command("buyer", "refund", "--record", record2)
    return events, downloaded


def run(binary, work):
    local = work / "silt-node"
    shutil.copy2(binary, local)
    binary = local
    folders = {role: work / role for role in ("provider", "buyer")}
    for directory in folders.values():
        directory.mkdir()
    with network(binary, work) as (chain, nodes, first):
        provider, buyer = [
            new_wallet(binary, folders[name], name) for name in ("provider", "buyer")
        ]
        miner = Wallet(nodes[0].key, nodes[0].account)
        spec = work / "spec.json"
        observer = nodes[-1]
        events = {}
        events["fund_provider"] = chain.paid(
            miner, {"Transfer": {"to": provider.raw, "amount": 2 * GRAIN}}
        )
        events["register"] = chain.paid(provider, register("VEC", "Dot", 10_000, 0))
        events["assignment"] = chain.paid(
            provider,
            subnet(
                "Open",
                "VEC",
                version=1,
                worker=buyer.raw,
                deadline=chain.height() + 96,
                assignment={"Dot": {"left": [3], "right": [4]}},
                bounty=0,
                fee_per_vote=0,
            ),
        )
        task = subnet("Submit", "VEC", task=1, output={"Integer": 12})
        chain.authorize(provider, buyer, task, chain.height() + 96)
        reward = events["reward"] = chain.paid(
            buyer, task, {"Grant": {"sponsor": provider.raw}}
        )
        earned = observer.rpc("/economy/" + str(reward["height"]))
        initial = token_balance(asset_view(earned, "VEC"), buyer)
        require(
            account_entry(
                chain.block(reward["height"])["ledger"], "balances", buyer.account
            )
            == 0,
            "buyer has SILT before order",
        )
        events["maker_bid"] = chain.paid(
            provider,
            {
                "Market": {
                    "Place": {
                        "asset": list(b"VEC"),
                        "side": "Buy",
                        "quantity": 500000,
                        "price": 2000,
                    }
                }
            },
        )
        caps = {
            "asset": list(b"VEC"),
            "min_price": 2000,
            "max_tokens": 500000,
            "max_change": 0,
            "valid_until": chain.height() + 80,
        }
        action = {
            "Paid": {
                "fee": {"Book": caps},
                "call": {
                    "Subnet": {
                        "Transfer": {
                            "id": list(b"VEC"),
                            "to": provider.raw,
                            "amount": 1,
                        }
                    }
                },
            }
        }
        preview = json.loads(
            chain.wallet(
                "preflight",
                "--genesis",
                spec,
                "--port",
                str(observer.port),
                "--account",
                buyer.account,
                "--action",
                json.dumps(action),
            )
        )
        require(
            preview["fee"]["expected_token_grains"] == 500000
            and preview["fee"]["expected_silt_change_grains"] == 0,
            "book preflight mismatch",
        )
        require(
            chain.next_nonce(buyer) == preview["nonce"],
            "unsigned preview consumed nonce",
        )
        service_events, downloaded = run_offers(
            binary,
            spec,
            folders,
            {
                "provider": (provider.key, nodes[0].port),
                "buyer": (buyer.key, observer.port),
            },
            "VEC",
            chain.height,
            lambda: observer.rpc("/economy"),
            b"An authenticated file from the SILT HTTP service.\n",
        )
        events.update(service_events)
        refund = service_events["refund"]
        done = observer.rpc("/economy/" + str(refund["height"]))
        view = asset_view(done, "VEC")
        block = chain.block(refund["height"])
        require(
            not done["purchases"]
            and not done["offers"]
            and view["service_escrow"] == 0,
            "unreconciled escrow",
        )
        require(
            token_balance(view, buyer) == initial - 1
            and token_balance(view, provider) == 1,
            "incorrect invoice payout/refund",
        )
        require(
            account_entry(block["ledger"], "balances", buyer.account) == 0,
            "buyer ended with SILT",
        )
        wait_for(
            "refund finalized at all peers",
            lambda: all(
                n.rpc("/chain")["finalized"] >= refund["height"] for n in nodes
            ),
        )
        require(
            all(
                n.rpc("/block/" + str(refund["height"]))["hash"] == block["hash"]
                for n in nodes
            ),
            "finalized receipt mismatch",
        )
        return {
            "genesis": block["genesis"],
            "first_pos": first["hash"],
            "height": refund["height"],
            "final_hash": block["hash"],
            "state_root": block["stateRoot"],
            "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
            "provider": provider.account,
            "buyer": buyer.account,
            "buyer_silt_start_and_finish": 0,
            "provider_earned_vec_grains": 1,
            "downloaded": downloaded,
            "altered_file_rejected": True,
            "refund_order": events["second_buy"]["order"],
            "orderbook_preflight": preview,
            "actions": events,
        }


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--node", required=True, type=Path)
    p.add_argument("--report", required=True, type=Path)
    a = p.parse_args()
    if a.report.exists():
        p.error("choose a fresh report path")
    with tempfile.TemporaryDirectory(prefix="silt-http-clients-") as d:
        result = run(a.node.resolve(), Path(d))
    with a.report.open("x") as out:
        json.dump(result, out, indent=2)
        out.write("\n")
    print(
        "Confirmed independent HTTP delivery and sponsored refund at height",
        result["height"],
    )
