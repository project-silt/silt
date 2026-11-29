"""Participate in a reviewed subnet on an existing SILT chain using your own wallet."""

import hashlib
import json
import re
from pathlib import Path
from service_common import Wallet, invoke, parser, require, read_file


def asset_id(text):
    require(
        re.fullmatch(r"[A-Z][A-Z0-9]{1,11}", text) and text != "SILT",
        "invalid subnet ticker",
    )
    return list(text.encode("ascii"))


def raw_account(wallet, value):
    return list(bytes.fromhex(wallet.run("decode-address", "--address", value)))


def sha384_file(path):
    result = hashlib.sha384()
    with path.open("rb") as f:
        for part in iter(lambda: f.read(64 * 1024), b""):
            result.update(part)
    return list(result.digest())


def lookup(rows, key):
    return next((value for owner, value in rows if bytes(owner).hex() == key), 0)


class State:
    def __init__(self, w):
        self.height = w.height()
        self.ledger = w.get(f"/block/{self.height}")["ledger"]
        self.economy = w.get(f"/economy/{self.height}")

    def nonce(self, account):
        return lookup(self.ledger["nonces"], account)

    def asset(self, id_):
        v = next((s for s in self.economy["subnets"] if s["id"] == id_), None)
        require(v, "unknown subnet on this finalized chain")
        return v


def hash_call(w, call):
    return w.run("hash-call", "--call", json.dumps(call))


def validate_request(w, state, req):
    require(
        isinstance(req, dict)
        and set(req)
        == {"genesis", "account", "nonce", "call", "call_hash", "deadline"},
        "unexpected public request fields",
    )
    require(req["genesis"] == w.genesis, "request belongs to another genesis")
    account = req["account"]
    require(
        isinstance(account, str)
        and re.fullmatch(r"[0-9a-f]{64}", account)
        and type(req["nonce"]) is int
        and 0 <= req["nonce"] < 2**64,
        "invalid request account or nonce",
    )
    require(state.nonce(account) == req["nonce"], "stale participant nonce")
    call = req["call"]
    require(
        req["call_hash"] == hash_call(w, call), "request hash does not match the call"
    )
    require(
        set(call) == {"Subnet"} and len(call["Subnet"]) == 1,
        "expected a single research call",
    )
    kind, body = next(iter(call["Subnet"].items()))
    require(
        kind in ("Submit", "Vote"),
        "only task submissions and reviews can receive this grant",
    )
    net = state.asset(body["id"])["subnet"]
    task = net["active"]
    require(
        task
        and task["id"] == body["task"]
        and task["deadline"] == req["deadline"]
        and state.height < task["deadline"],
        "request is outside the active task and deadline",
    )
    policy = net["rules"]["policy"].get("Review")
    require(policy and task["assignment"].get("Review"), "expected reviewed work")
    if kind == "Submit":
        require(
            set(body) == {"id", "task", "output"}
            and set(body["output"]) == {"Artifact"},
            "unexpected submission fields",
        )
        require(
            bytes(task["worker"]).hex() == account and task["result"] is None,
            "incorrect worker or result already submitted",
        )
        artifact = body["output"].get("Artifact")
    else:
        require(
            set(body) == {"id", "task", "artifact", "approve"},
            "unexpected review fields",
        )
        require(
            isinstance(body["approve"], bool)
            and list(bytes.fromhex(account)) in policy["reviewers"],
            "incorrect reviewer",
        )
        require(
            all(bytes(v).hex() != account for v, _ in task["votes"]),
            "reviewer already voted",
        )
        artifact = body["artifact"]
        require(
            task["result"] == {"Artifact": artifact},
            "vote differs from submitted artifact",
        )
    require(
        isinstance(artifact, list) and len(bytes(artifact)) == 48,
        "expected a SHA-384 artifact commitment",
    )
    return call


def perform(w, a):
    state = State(w)
    if a.command == "status":
        result = {
            "genesis": w.genesis,
            "finalized": state.height,
            "address": w.addr["address"],
            "account": w.account,
            "nonce": state.nonce(w.account),
            "silt_grains": lookup(state.ledger["balances"], w.account),
            "next_registration_grains": state.economy["next_registration"],
        }
        if a.asset:
            v = state.asset(asset_id(a.asset))
            result.update(
                asset=a.asset,
                balance_grains=lookup(v["balances"], w.account),
                subnet=v["subnet"],
                book=v["book"],
            )
        return result
    if a.command == "fund":
        require(a.silt_grains > 0, "funding requires a positive amount")
        return w.send_call(
            {"Transfer": {"to": raw_account(w, a.to), "amount": a.silt_grains}}
        )
    if a.command == "revoke":
        return w.send_call(
            {"Revoke": {"worker": raw_account(w, a.to), "nonce": a.nonce}}
        )
    if a.command in ("grant", "execute"):
        req = json.loads(read_file(a.request))
        call = validate_request(w, state, req)
        if a.command == "grant":
            target = raw_account(w, a.to)
            require(
                bytes(target).hex() == req["account"],
                "request belongs to a different participant",
            )
            require(
                state.height < a.valid_until <= req["deadline"],
                "grant must end within the task deadline",
            )
            return w.send_call(
                {
                    "Grant": {
                        "worker": target,
                        "nonce": req["nonce"],
                        "call_hash": list(bytes.fromhex(req["call_hash"])),
                        "expires": a.valid_until,
                    }
                }
            )
        require(
            req["account"] == w.account, "request belongs to a different signing key"
        )
        return w.send_call(
            call,
            {"Grant": {"sponsor": raw_account(w, a.sponsor)}},
            expected_nonce=req["nonce"],
        )
    id_ = asset_id(a.asset)
    if a.command == "register":
        reviewers = sorted(raw_account(w, v) for v in a.reviewer)
        require(
            1 <= len(reviewers) <= 31
            and all(x != y for x, y in zip(reviewers, reviewers[1:])),
            "expected distinct reviewers",
        )
        with a.rules.open("rb") as f:
            text = f.read(8193)
        require(
            0 < len(text) <= 8192 and text.decode("utf-8").strip(),
            "rules must be 1–8192 bytes of UTF-8 text",
        )
        require(
            a.max_burn_grains >= state.economy["next_registration"],
            "registration burn currently exceeds signed maximum",
        )
        return w.send_call(
            {
                "Subnet": {
                    "Register": {
                        "id": id_,
                        "fixed": True,
                        "bootstrap_miner": None,
                        "lot_size": 1000,
                        "max_burn": a.max_burn_grains,
                        "rules": {
                            "policy": {
                                "Review": {
                                    "rules": list(text),
                                    "reviewers": reviewers,
                                    "threshold": len(reviewers),
                                }
                            },
                            "split": {"miner": 5000, "reviewers": 5000, "owner": 0},
                            "admission": "Open",
                        },
                    }
                }
            }
        )
    net = state.asset(id_)["subnet"]
    if a.command == "open":
        require(
            bytes(net["owner"]).hex() == w.account and net["active"] is None,
            "only an idle subnet's owner may open a task",
        )
        require(
            state.height < a.deadline <= state.height + 4096,
            "choose a deadline within 4096 heights",
        )
        return w.send_call(
            {
                "Subnet": {
                    "Open": {
                        "id": id_,
                        "version": net["version"],
                        "worker": raw_account(w, a.worker),
                        "deadline": a.deadline,
                        "assignment": {"Review": {"brief": sha384_file(a.brief)}},
                        "bounty": 0,
                        "fee_per_vote": 0,
                    }
                }
            }
        )
    if a.command in ("prepare-submit", "prepare-vote"):
        t = net["active"]
        require(
            t
            and t["assignment"].get("Review", {}).get("brief") == sha384_file(a.brief),
            "local brief differs from the active signed assignment",
        )
        artifact = sha384_file(a.artifact)
        if a.command == "prepare-submit":
            args = {
                "Submit": {"id": id_, "task": t["id"], "output": {"Artifact": artifact}}
            }
        else:
            args = {
                "Vote": {
                    "id": id_,
                    "task": t["id"],
                    "artifact": artifact,
                    "approve": a.approve,
                }
            }
        call = {"Subnet": args}
        req = {
            "genesis": w.genesis,
            "account": w.account,
            "nonce": state.nonce(w.account),
            "call": call,
            "call_hash": hash_call(w, call),
            "deadline": t["deadline"],
        }
        validate_request(w, state, req)
        with a.out.open("x") as f:
            json.dump(req, f, indent=2)
        return req
    if a.command == "bid":
        return w.send_call(
            {
                "Market": {
                    "Place": {
                        "asset": id_,
                        "side": "Buy",
                        "quantity": a.quantity_grains,
                        "price": a.silt_grains_per_lot,
                    }
                }
            }
        )
    fee = {
        "Book": {
            "asset": id_,
            "min_price": a.min_price,
            "max_tokens": a.max_fee_token_grains,
            "max_change": a.max_change_grains,
            "valid_until": a.valid_until,
        }
    }
    return w.send_call(
        {
            "Subnet": {
                "Transfer": {
                    "id": id_,
                    "to": raw_account(w, a.to),
                    "amount": a.token_grains,
                }
            }
        },
        fee,
    )


def main():
    p = parser(__doc__)
    commands = p.add_subparsers(dest="command", required=True)
    commands.add_parser("status").add_argument("--asset")

    def args(cmd, opts):
        sub = commands.add_parser(cmd)
        for name, kind in opts:
            sub.add_argument("--" + name, type=kind, required=True)
        return sub

    args("fund", [("to", str), ("silt-grains", int)])
    args("revoke", [("to", str), ("nonce", int)])
    reg = args("register", [("asset", str), ("rules", Path), ("max-burn-grains", int)])
    reg.add_argument("--reviewer", action="append", required=True)
    args("open", [("asset", str), ("worker", str), ("brief", Path), ("deadline", int)])
    for cmd in ["prepare-submit", "prepare-vote"]:
        sub = args(
            cmd, [("asset", str), ("brief", Path), ("artifact", Path), ("out", Path)]
        )
        if cmd == "prepare-vote":
            vote = sub.add_mutually_exclusive_group(required=True)
            vote.add_argument("--approve", dest="approve", action="store_true")
            vote.add_argument("--reject", dest="approve", action="store_false")
    args("grant", [("request", Path), ("to", str), ("valid-until", int)])
    args("execute", [("request", Path), ("sponsor", str)])
    args(
        "bid", [("asset", str), ("quantity-grains", int), ("silt-grains-per-lot", int)]
    )
    args(
        "spend",
        [
            ("asset", str),
            ("to", str),
            ("token-grains", int),
            ("min-price", int),
            ("max-fee-token-grains", int),
            ("max-change-grains", int),
            ("valid-until", int),
        ],
    )
    a = p.parse_args()
    print(json.dumps(perform(Wallet(a), a)))


if __name__ == "__main__":
    invoke(main)
