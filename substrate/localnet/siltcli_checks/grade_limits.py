"""Verify canonical read-only grading limits and explicit Silt owner governance on a fresh chain."""
import subprocess

from common import run_scenario
from endpoint_identity import STOCK_CLIENTS, stock_read
from personal_rehearsal import wait_for


def exercise(s):
    chain = s.chain
    keys = {key: s.cli(key, "wallet", "create", "--unencrypted")["address"]
            for key in ("owner", "visitor")}
    s.cli("operator", "transfer", "1.1", "--to", keys["owner"])
    s.cli("operator", "transfer", "0.01", "--to", keys["visitor"])
    created = s.cli("owner", "tx", "register-subnet", "LIMITS", "--tempo", "8", "--max-burn", "1", "--yes")
    base = {"asset": list(b"LIMITS")}
    uid = chain.query({"Netuid": base}, created["block"])
    ref = ["--netuid", str(uid)]
    start = s.cli("owner", "sudo", "start", *ref, "--yes")

    def state(block=None):
        return chain.query({"GradePolicy": base}, block)

    silt_symbols = s.cli("visitor", "query", "token-symbols")
    assert silt_symbols == {"0": "SILT", str(uid): "LIMITS"}
    raw = []
    for executable in STOCK_CLIENTS:
        symbols = stock_read(executable, chain.endpoint, "query", "token-symbols")
        assert symbols == silt_symbols
        low = chain.head()[0]
        native = s.cli("visitor", "query", "subnet-start-schedule", *ref)
        stock = stock_read(executable, chain.endpoint, "query", "subnet-start-schedule", *ref)
        high = chain.head(False)[0]
        assert set(stock) == set(native)
        assert {k:v for k,v in native.items() if k != "current_block"} == {k:v for k,v in stock.items() if k != "current_block"}
        assert all(low <= row["current_block"] <= high for row in (native, stock))
        raw.append(dict(cli=subprocess.check_output([executable, "--version"], text=True).strip(),
                        stockSymbols=symbols, nativeSymbols=silt_symbols, stockSchedule=stock, nativeSchedule=native,
                        finalizedBefore=low, bestAfter=high))
    s.note("stockNativeRaw", raw)

    def schedule(wallet, limits):
        return s.cli(wallet, "subnet", "schedule-grade-policy", *ref,
                     "--min-allowed-weights", str(limits["min_allowed_weights"]),
                     "--max-weights-limit", str(limits["max_weights_limit"]),
                     "--weights-rate-limit", str(limits["weights_rate_limit"]), "--yes")

    rejected = []

    def reject(wallet, name, value, expected, group=None):
        account = {"Account": {"account": chain.account(keys[wallet])}}
        nonce = chain.query(account)["nonce"]
        previous = state()
        try:
            if group:
                s.cli(wallet, group, "set", *ref, "--name", name, "--value", str(value), "--yes")
            else:
                schedule(wallet, {**previous["active"], name: value})
        except RuntimeError as error:
            message = str(error)
            assert expected in message, message
        else:
            raise AssertionError((wallet, name, value))
        assert nonce == chain.query(account)["nonce"] and previous == state(), (wallet, name, value)
        rejected.append(dict(wallet=wallet, entry=group or "subnet schedule-grade-policy", name=name, value=value,
                             nonce=nonce, error=message.splitlines()[-1]))

    limits = {"max_weights_limit": 65535, "weights_rate_limit": 2**32 - 1}
    for name, maximum in limits.items():
        for group in ("sudo", "hparams"):
            read = s.cli("visitor", group, "get", *ref, "--name", name)
            assert read["owner_settable"] is False and read["parameters"] == {name: state()["active"][name]}
            for role in ("owner", "visitor"):
                reject(role, name, 7, "owner-unsettable", group)
        reject("owner", name, -1, "invalid coverage")
        reject("owner", name, maximum + 1, "invalid coverage")

    accepted = []
    for name, value, alias in (("max_weights_limit", 0, "sudo"), ("weights_rate_limit", 2**32 - 1, "hparams"),
                               ("max_weights_limit", 65535, "hparams"), ("weights_rate_limit", 0, "sudo")):
        old = state()["active"]
        expected = {**old, name: value}
        tx = schedule("owner", expected)
        included = state(tx["block"])
        assert included["active"] == old and included["pending"][0] == expected, included
        wait_for(state, lambda row: row == {"active": expected, "pending": None}, "grade change at epoch")
        read = s.cli("visitor", alias, "get", *ref, "--name", name)
        assert read["parameters"] == {name: value} and read["pending"] == {}
        accepted.append(dict(name=name, value=value, effectiveBy=read["height"], effectiveBlock=read["block"],
                             before=old, atInclusion=included, height=tx["height"], block=tx["block"],
                             extrinsic=tx["extrinsic_hash"]))
    s.report["runtimeCodeHash"] = chain.call("state_getStorageHash", "0x3a636f6465", chain.genesis)
    s.note("gradeLimits", dict(netuid=uid, created=created["block"], start=start["block"],
                               rejected=rejected, changes=accepted))


if __name__ == "__main__":
    run_scenario("owner-grade-limits", exercise)
