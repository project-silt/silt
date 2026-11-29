"""Exercise two parallel subnets using documented SDK RPC and fresh holder keys."""

import argparse
import hashlib
import json
import select
import subprocess
import sys
import time
from pathlib import Path
from collections import Counter
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
from threading import Thread
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "clients"))
from sdk_wallet import Chain, local, require
import sdk_round
from service_common import http_json

GRAIN = 10**9
FEE = 10**6


def asset(ticker):
    return list(ticker.encode("ascii"))


def digest(data):
    return list(hashlib.sha384(data).digest())


def paid(call, fee="Native"):
    return {"Paid": {"fee": fee, "call": call}}


@contextmanager
def hash_service(chain, provider):
    """Serve result bytes only for an active purchase committed to these input bytes."""

    class Handler(BaseHTTPRequestHandler):
        def do_POST(self):
            try:
                size = int(self.headers.get("Content-Length", "0"))
                require(self.path == "/hash" and 0 < size <= 4096, "invalid request")
                body = json.loads(self.rfile.read(size))
                order = list(bytes.fromhex(body["order"]))
                source = bytes.fromhex(body["input"])
                height, block = chain.head()
                purchase = chain.query({"Purchase": {"id": order}}, block)
                require(
                    purchase
                    and purchase["provider"] == provider
                    and height < purchase["deadline"]
                    and purchase["request"] == digest(source),
                    "purchase does not authorize these input bytes",
                )
                status, reply = 200, {"result": hashlib.sha384(source).hexdigest()}
            except (ValueError, KeyError, OSError):
                status, reply = 400, {"error": "invalid purchase or input"}
            data = json.dumps(reply).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *args):
            pass

    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


class Run:
    def __init__(self, args):
        self.chain = Chain(args.wallet, args.rpc, args.genesis, args.timeout)
        self.work = args.keys_dir
        self.work.mkdir(mode=0o700)
        self.keys = {"owner": args.owner_key}
        for name in (
            "worker1",
            "worker2",
            "r1",
            "r2",
            "r3",
            "provider",
            "recipient",
            "nominator",
        ):
            key = self.work / (name + ".key")
            local(args.wallet, "keygen", key)
            self.keys[name] = key
        self.accounts = {
            name: list(bytes.fromhex(local(args.wallet, "address", path)["account"]))
            for name, path in self.keys.items()
        }
        self.workers = sorted(("worker1", "worker2"), key=self.accounts.__getitem__)
        self.events = {}

    def query(self, name, **params):
        return self.chain.query({name: params} if params else name)

    def tx(self, name, actor, call, fee="Native"):
        entry = self.chain.send(self.keys[actor], paid(call, fee))
        self.events[name] = entry
        return entry

    def grant(self, name, who, call, expires):
        worker = self.accounts[who]
        nonce = self.query("Account", account=worker)["nonce"]
        call_hash = local(self.chain.wallet, "hash-call", data=call)
        self.tx(
            name + " grant",
            "owner",
            {
                "Grant": {
                    "worker": worker,
                    "nonce": nonce,
                    "expires": expires,
                    "call_hash": list(bytes.fromhex(call_hash)),
                }
            },
        )
        return {"Grant": {"sponsor": self.accounts["owner"]}}

    def sponsor(self, name, who, call, expires):
        self.tx(name, who, call, self.grant(name, who, call, expires))

    def independent_workers(self, label, ticker, work, briefs, outputs, review):
        clients = Path(__file__).resolve().parents[1] / "clients"
        procs = {}
        try:
            for i, who in enumerate(self.workers):
                args = [
                    sys.executable,
                    str(clients / "sdk_arithmetic_worker.py"),
                    "--wallet",
                    self.chain.wallet,
                    "--rpc",
                    self.chain.endpoint,
                    "--genesis",
                    self.chain.genesis,
                    "--key",
                    str(self.keys[who]),
                    "--ticker",
                    ticker,
                    "--sponsor",
                    bytes(self.accounts["owner"]).hex(),
                ]
                if review:
                    args.extend(
                        [
                            "--rules",
                            str(self.work / (ticker + "-rules")),
                            "--brief",
                            str(briefs[i]),
                            "--artifact",
                            str(outputs[i]),
                        ]
                    )
                procs[who] = subprocess.Popen(
                    args,
                    stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    text=True,
                )
            requests = {}
            for who, proc in procs.items():
                require(
                    select.select([proc.stdout], [], [], 45)[0],
                    "worker timed out reading its own assignment",
                )
                line = proc.stdout.readline()
                require(
                    line, proc.stderr.read() if not line else "missing worker proposal"
                )
                req = json.loads(line)
                require(
                    req["account"] == self.accounts[who]
                    and req["genesis"] == self.chain.genesis
                    and req["call"]["Subnet"]["SubmitRound"]["terms"] == work["terms"]
                    and req["call_hash"]
                    == local(self.chain.wallet, "hash-call", data=req["call"]),
                    "worker requested a grant for different terms",
                )
                requests[who] = req
            for who, req in requests.items():
                self.events[label + " " + who + " grant"] = (
                    self.chain.fund_or_use_grant(self.keys["owner"], req)
                )
            for proc in procs.values():
                proc.stdin.write("submit\n")
                proc.stdin.flush()
            intervals = []
            for who, proc in procs.items():
                out, err = proc.communicate(timeout=self.chain.timeout + 20)
                require(
                    proc.returncode == 0, f"{who} could not submit independently: {err}"
                )
                result = json.loads(out)
                req = requests[who]
                require(
                    result["pid"] == req["pid"]
                    and result["record"]["receipt"]["account"] == req["account"],
                    "worker receipt belongs to a different signer",
                )
                intervals.append(
                    {
                        k: result[k]
                        for k in ("pid", "started_ns", "signed_ns", "finalized_ns")
                    }
                )
                self.events[label + " submit " + who] = result["record"]
            require(
                len({r["pid"] for r in intervals}) == len(intervals)
                and max(r["started_ns"] for r in intervals)
                < min(r["signed_ns"] for r in intervals),
                "worker processes did not hold assignments concurrently",
            )
            self.events[label + " worker execution"] = intervals
        finally:
            for proc in procs.values():
                if proc.poll() is None:
                    proc.terminate()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
                for stream in (proc.stdin, proc.stdout, proc.stderr):
                    if stream and not stream.closed:
                        stream.close()

    def finish_round(self, ticker, review=False, reject=False):
        rows = self.accounts
        start = self.chain.head()[0]
        submit_until = start + 120
        review_until = submit_until + 120 if review else submit_until
        work_files = [self.work / (ticker + "-job-" + name) for name in self.workers]
        outputs = [self.work / (ticker + "-result-" + name) for name in self.workers]
        assignments = []
        for i, (worker, brief, out) in enumerate(
            zip(self.workers, work_files, outputs)
        ):
            brief.write_bytes(f"Check if {i + 2} + {i + 2} = {2 * (i + 2)}".encode())
            assignment = (
                {"Review": {"brief": digest(brief.read_bytes())}}
                if review
                else {"Dot": {"left": [i + 2], "right": [i + 2]}}
            )
            assignments.append([rows[worker], assignment])
        prefix = ticker + (" rejected" if reject else "")
        view = self.query("Subnet", asset=asset(ticker))
        version = view["subnet"]["version"]
        self.tx(
            prefix + " open",
            "owner",
            {
                "Subnet": {
                    "OpenRound": {
                        "id": asset(ticker),
                        "version": version,
                        "submit_until": submit_until,
                        "review_until": review_until,
                        "jobs": assignments,
                    }
                }
            },
        )
        current = self.query("Subnet", asset=asset(ticker))["round"]
        require(
            current["jobs"] == assignments, "owner terms or assignment list changed"
        )
        terms = {
            "id": asset(ticker),
            "round": current["id"],
            "version": version,
            "terms": current["terms"],
        }
        self.independent_workers(prefix, ticker, current, work_files, outputs, review)
        if review:
            for reviewer, weights in zip(
                ("r1", "r2", "r3"),
                [[0, 0]] * 3 if reject else [[65535, 0], [0, 1], [0, 0]],
            ):
                confirmed = self.query("Subnet", asset=asset(ticker))
                policy = sdk_round.public_rules(
                    confirmed["subnet"], self.work / (ticker + "-rules")
                )
                require(rows[reviewer] in policy["reviewers"], "unregistered reviewer")
                files = [
                    {
                        "worker": bytes(rows[w]).hex(),
                        "brief": brief.name,
                        "artifact": out.name,
                        "score": weight,
                    }
                    for w, brief, out, weight in zip(
                        self.workers, work_files, outputs, weights
                    )
                ]
                scores = sdk_round.scores(
                    confirmed["round"], files, self.work, self.chain.account
                )
                self.sponsor(
                    prefix + " ballot " + reviewer,
                    reviewer,
                    {"Subnet": {"VoteRound": {**terms, "scores": scores}}},
                    review_until,
                )
        else:
            self.tx(prefix + " close", "owner", {"Subnet": {"CloseRound": terms}})
        final = self.query("Subnet", asset=asset(ticker))
        last = final["last_round"]
        require(
            final["round"] is None
            and last["terms"] == terms["terms"]
            and last["verdict"] == ("Rejected" if reject else "Accepted"),
            "round remains open or settled different terms",
        )
        reward = 0 if reject else 250_000_000
        require(
            last["minted"] == reward
            and sum(v for _, v in last["miners"] + last["reviewers"])
            + last["owner_reward"]
            == reward,
            "incorrect role allocation or duplicated subsidy",
        )
        if not reject:
            expected = 62_500_000 if review else 125_000_000
            require(
                last["miners"] == [[rows[w], expected] for w in self.workers],
                "worker allocations disagree with scores",
            )
        self.events[prefix + " settlement"] = last

    def register(self, ticker, policy, split, fixed):
        if isinstance(policy, dict) and "Review" in policy:
            (self.work / (ticker + "-rules")).write_bytes(
                bytes(policy["Review"]["rules"])
            )
        base = self.query("Supply")
        self.tx(
            ticker + " register",
            "owner",
            {
                "Subnet": {
                    "Register": {
                        "id": asset(ticker),
                        "lot_size": 1000,
                        "fixed": fixed,
                        "max_burn": base["next_registration"],
                        "bootstrap_miner": None,
                        "rules": {
                            "policy": policy,
                            "split": split,
                            "admission": "Open",
                        },
                    }
                }
            },
        )
        subnet = self.query("Subnet", asset=asset(ticker))["subnet"]
        after = self.query("Supply")
        require(
            after["burned"] - base["burned"] == subnet["registration_burn"]
            and subnet["registration_burn"] >= GRAIN
            and subnet["issued"] == 0
            and subnet["fixed"] == fixed,
            "registration burn or initial supply mismatch",
        )

    def place(self, name, ticker, side, quantity, price):
        self.tx(
            name,
            "owner",
            {
                "Market": {
                    "Place": {
                        "asset": asset(ticker),
                        "side": side,
                        "quantity": quantity,
                        "price": price,
                    }
                }
            },
        )

    def book_fee(self, ticker, deadline):
        return {
            "Book": {
                "asset": asset(ticker),
                "min_price": 1000,
                "max_tokens": FEE,
                "max_change": 0,
                "valid_until": deadline,
            }
        }

    def transfer(self, who, to, qty):
        return {
            "Subnet": {
                "Transfer": {"id": asset("SCI"), "to": self.accounts[to], "amount": qty}
            }
        }

    def wait_past(self, height):
        until = time.monotonic() + self.chain.timeout
        while self.chain.head()[0] <= height:
            if time.monotonic() >= until:
                raise TimeoutError(f"finality did not pass {height}")
            time.sleep(0.4)

    def last_bid(self):
        c = self.chain
        transfer = self.transfer("worker1", "recipient", 1)
        deadline = c.head()[0] + 10
        fee = self.book_fee("SCI", deadline)
        try:
            c.prepare(self.keys["worker1"], paid(transfer, fee))
        except ValueError as err:
            require(
                "bid" in str(err).lower() or "liquidity" in str(err).lower(),
                f"unexpected empty-book refusal: {err}",
            )
            self.events["empty book"] = {"failure": str(err)}
        else:
            raise ValueError("empty order book quoted as funded")
        self.place("one funded fee bid", "SCI", "Buy", FEE, 1000)
        start = c.head()[0]
        deadline = start + 6
        fee = self.book_fee("SCI", deadline)
        signed = {}
        start_nonces = {}
        for worker in self.workers:
            preview = c.prepare(self.keys[worker], paid(transfer, fee))
            start_nonces[worker] = preview["nonce"]
            signed[worker] = local(
                c.wallet,
                "sign",
                self.keys[worker],
                data={
                    "genesis": c.genesis,
                    "nonce": preview["nonce"],
                    "action": preview["action"],
                },
            )
        for worker in self.workers:
            try:
                c.submit(signed[worker])
            except ValueError as err:
                # A successful first inclusion may already have spent the only
                # bid. Confirm exactly one settlement from finalized history below.
                self.events["pool refusal " + worker] = str(err)
        self.wait_past(deadline)
        seen = []
        for height in range(start + 1, deadline + 1):
            block = c.call("chain_getBlockHash", height)
            for name, tx in signed.items():
                row = c.query(
                    {"Receipt": {"tx": list(bytes.fromhex(tx["tx_id"]))}}, block
                )
                if row:
                    seen.append((name, height, row))
        require(
            len(seen) == 1
            and seen[0][2]["error"] is None
            and seen[0][2]["fee"] == FEE
            and seen[0][2]["asset_sold"] == FEE
            and seen[0][2]["native_change"] == 0,
            "last bid funded an unexpected number of transactions",
        )
        for worker in self.workers:
            funds = self.query("Account", account=self.accounts[worker])
            require(
                funds["nonce"] == start_nonces[worker] + int(worker == seen[0][0])
                and funds["free"] == 0,
                "losing fee claim spent funds or a participating wallet obtained unwanted SILT",
            )
        self.events["competing fee claims"] = seen
        return seen[0][0]

    def path_payment(self, worker):
        self.place("fund path and fee bid", "VEC", "Buy", FEE + 1_000, 1000)
        start = self.chain.head()[0]
        path = {
            "Market": {
                "PathPay": {
                    "sell": asset("VEC"),
                    "buy": asset("SCI"),
                    "recipient": self.accounts["recipient"],
                    "max_input": 1000,
                    "min_output": 1000,
                    "valid_until": start + 50,
                }
            }
        }
        fee = self.book_fee("VEC", start + 50)
        before = self.query("Book", asset=asset("VEC"))
        try:
            self.chain.prepare(self.keys[worker], paid(path, fee))
        except ValueError as err:
            require("ask" in str(err).lower(), f"unexpected path refusal: {err}")
            self.events["empty second leg"] = {"failure": str(err)}
        else:
            raise ValueError("path quote succeeded without an ask")
        require(
            before == self.query("Book", asset=asset("VEC")),
            "path quote changed the fee book",
        )
        self.place("fund SCI ask", "SCI", "Sell", 1000, 1000)
        result = self.tx("atomic VEC-SILT-SCI payment", worker, path, fee)
        quote = result["preflight"]["path_quote"]
        require(
            quote["input"] == 1000
            and quote["output"] == 1000
            and result["receipt"]["asset_sold"] == FEE,
            "routed payment used unexpected fills",
        )

    def service(self, worker, endpoint):
        c = self.chain
        self.tx(
            "fund provider",
            "owner",
            {"Transfer": {"to": self.accounts["provider"], "amount": 30 * FEE}},
        )
        fee = self.book_fee("SCI", c.head()[0] + 100)
        self.place("SCI service fee bid", "SCI", "Buy", FEE, 1000)
        terms = b"Return the SHA-384 commitment to the buyer's supplied bytes."
        window = 6
        offer = self.tx(
            "publish service",
            "provider",
            {
                "Service": {
                    "Publish": {
                        "asset": asset("SCI"),
                        "terms": digest(terms),
                        "endpoint": list(endpoint.encode()),
                        "price": 1,
                        "window": window,
                        "sponsorship": 2 * FEE,
                    }
                }
            },
        )

        def object_id(entry, kind):
            preview = entry["preflight"]
            return list(
                bytes.fromhex(
                    local(
                        c.wallet,
                        "service-id",
                        c.genesis,
                        bytes(preview["account"]).hex(),
                        str(preview["nonce"]),
                        kind,
                    )
                )
            )

        offer_id = object_id(offer, "offer")
        request = b"Smallest possible SCI invoice"

        def buy(label, fee):
            return self.tx(
                label,
                worker,
                {
                    "Service": {
                        "Buy": {
                            "offer": offer_id,
                            "request": digest(request),
                            "max_price": 1,
                            "valid_until": c.head()[0] + 40,
                        }
                    }
                },
                fee,
            )

        purchase = buy("worker buys one service grain", fee)
        order = object_id(purchase, "order")
        state = self.query("Purchase", id=order)
        require(
            state["price"] == 1 and state["request"] == digest(request),
            "purchase did not escrow one verified grain",
        )
        offer_state = self.query("Offer", id=offer_id)
        origin = bytes(offer_state["endpoint"]).decode()
        require(
            origin == endpoint and offer_state["terms"] == digest(terms),
            "unexpected service origin or terms",
        )
        reply = http_json(
            origin, "/hash", {"order": bytes(order).hex(), "input": request.hex()}
        )
        result_bytes = bytes.fromhex(reply["result"])
        require(
            result_bytes == hashlib.sha384(request).digest(),
            "service returned incorrect bytes",
        )
        result_hash = digest(result_bytes)
        self.events["service output"] = {
            "input_hex": request.hex(),
            "result_hex": reply["result"],
            "purchased_grains": 1,
        }
        proof = local(
            c.wallet,
            "accept",
            self.keys[worker],
            data={
                "genesis": c.genesis,
                "order": bytes(order).hex(),
                "result": bytes(result_hash).hex(),
            },
        )
        self.tx(
            "provider delivers",
            "provider",
            {
                "Service": {
                    "Deliver": {
                        "order": order,
                        "result": result_hash,
                        "buyer_acceptance": proof,
                    }
                }
            },
        )
        require(
            self.query("Purchase", id=order) is None
            and self.query(
                "Holding", asset=asset("SCI"), account=self.accounts["provider"]
            )["balance"]
            == 1,
            "provider did not receive exactly one grain",
        )
        before = self.query(
            "Holding", asset=asset("SCI"), account=self.accounts[worker]
        )["balance"]
        second = buy("buy for timeout", "Service")
        timed = object_id(second, "order")
        self.wait_past(self.query("Purchase", id=timed)["deadline"])
        self.tx(
            "sponsored refund",
            worker,
            {"Service": {"Refund": {"order": timed}}},
            "Service",
        )
        require(
            self.query("Purchase", id=timed) is None
            and self.query("Subnet", asset=asset("SCI"))["services"] == 0
            and self.query(
                "Holding", asset=asset("SCI"), account=self.accounts[worker]
            )["balance"]
            == before
            and self.query("Account", account=self.accounts[worker])["free"] == 0,
            "service refund or zero-SILT custody disagrees",
        )

    def nomination(self):
        who = self.accounts["nominator"]
        self.tx(
            "fund nominator", "owner", {"Transfer": {"to": who, "amount": 60 * FEE}}
        )
        record = self.chain.send(
            self.keys["nominator"],
            {"Nominate": {"amount": 50 * FEE, "targets": [self.accounts["owner"]]}},
        )
        account = self.chain.query({"Account": {"account": who}}, record["block"])
        require(
            account["stake"]["nomination"] == [50 * FEE, [self.accounts["owner"]]],
            "nomination was not recorded",
        )
        self.events["nominate"] = {
            "record": record,
            "free_before_next_session": account["free"],
        }

    def active_batch(self):
        c = self.chain
        height, block = c.head()
        signers = ("owner", "provider")
        nonces = {
            name: c.query({"Account": {"account": self.accounts[name]}}, block)["nonce"]
            for name in signers
        }
        txs, expected = [], []
        for i in range(8):
            for name in signers:
                nonce = nonces[name] + i
                txs.append(
                    local(
                        c.wallet,
                        "sign",
                        self.keys[name],
                        data={
                            "genesis": c.genesis,
                            "nonce": nonce,
                            "action": paid(
                                {
                                    "Transfer": {
                                        "to": self.accounts["recipient"],
                                        "amount": 1,
                                    }
                                }
                            ),
                        },
                    )
                )
                expected.append((self.accounts[name], nonce))
        start = time.monotonic()
        for signed in txs:
            c.submit(signed)
        with ThreadPoolExecutor(max_workers=4) as executor:
            records = list(
                executor.map(lambda tx: c.wait(tx, height, True, block), txs)
            )
        elapsed = time.monotonic() - start
        heights = Counter(r["height"] for r in records)
        require(
            [(r["receipt"]["account"], r["receipt"]["nonce"]) for r in records]
            == expected
            and all(r["receipt"]["error"] is None for r in records),
            "a signed active-load call failed or executed twice",
        )
        signer_counts = {
            h: len(
                {bytes(r["receipt"]["account"]) for r in records if r["height"] == h}
            )
            for h in heights
        }
        require(
            max(signer_counts.values()) == len(signers),
            "active-load trial did not include independently signed calls in one block",
        )
        self.events["active load"] = {
            "signed_calls": len(records),
            "calls_per_finalized_block": dict(heights),
            "unique_signers_per_block": signer_counts,
            "seconds_from_first_submit_to_all_observed": elapsed,
            "receipts": records,
        }

    def execute(self):
        for worker in self.workers:
            require(
                self.query("Account", account=self.accounts[worker])["free"] == 0,
                "expected zero-SILT worker",
            )
        self.register("VEC", "Dot", {"miner": 10000, "owner": 0, "reviewers": 0}, True)
        self.register(
            "SCI",
            {
                "Review": {
                    "rules": list(
                        b"Score submitted arithmetic observations independently. Zero means reject."
                    ),
                    "reviewers": [self.accounts[x] for x in ("r1", "r2", "r3")],
                    "threshold": 2,
                }
            },
            {"miner": 5000, "owner": 0, "reviewers": 5000},
            False,
        )
        self.nomination()
        self.finish_round("VEC")
        self.finish_round("SCI", True)
        self.finish_round("SCI", True, True)
        require(
            self.query("Subnet", asset=asset("SCI"))["subnet"]["issued"] == 250_000_000,
            "rejected research issued extra SCI",
        )
        worker = self.last_bid()
        self.path_payment(worker)
        with hash_service(self.chain, self.accounts["provider"]) as endpoint:
            self.service(worker, endpoint)
        self.active_batch()
        nom = self.query("Account", account=self.accounts["nominator"])
        start = self.events["nominate"]["free_before_next_session"]
        require(
            nom["stake"]["active_exposure"] == 50 * FEE and nom["free"] > start,
            "the independent nominator did not receive SILT staking income",
        )
        self.events["nominator earnings"] = {
            "silt_grains": nom["free"] - start,
            "account_state": nom,
        }
        return {
            "genesis": self.chain.genesis,
            "finalized": self.chain.head(),
            "accounts": self.accounts,
            "events": self.events,
            "supply": self.query("Supply"),
        }


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--wallet", default="silt-wallet")
    p.add_argument("--rpc", default="http://127.0.0.1:9944")
    p.add_argument("--genesis", required=True)
    p.add_argument("--owner-key", type=Path, required=True)
    p.add_argument(
        "--keys-dir",
        type=Path,
        required=True,
        help="new directory for this disposable run",
    )
    p.add_argument("--timeout", type=int, default=180)
    p.add_argument("--output", type=Path, required=True)
    args = p.parse_args()
    trial = Run(args)
    try:
        report = trial.execute()
    except Exception as error:
        partial = {
            "complete": False,
            "error": str(error),
            "genesis": trial.chain.genesis,
            "accounts": trial.accounts,
            "events": trial.events,
        }
        with args.output.with_suffix(".incomplete.json").open("x") as f:
            json.dump(partial, f, indent=2)
            f.write("\n")
        raise
    with args.output.open("x") as f:
        json.dump(report, f, indent=2)
        f.write("\n")
    print(
        json.dumps(
            {
                "output": str(args.output),
                "finalized": report["finalized"],
                "events": len(report["events"]),
            }
        )
    )


if __name__ == "__main__":
    main()
