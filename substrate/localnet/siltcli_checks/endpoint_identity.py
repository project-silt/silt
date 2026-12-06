"""Exercise v36 serving and owner workflows using Silt CLI and stock btcli reads."""
import json
import os
import shutil
import subprocess

from common import run_scenario
from personal_rehearsal import wait_for

# run_scenario removes inherited Silt account and network settings before starting its own chain.
STOCK_CLIENTS = [os.environ.get("SILT_STOCK_BTCLI") or shutil.which("btcli")]
if upstream_client := os.environ.get("SILT_UPSTREAM_BTCLI"):
    STOCK_CLIENTS.append(upstream_client)


def rejected(scenario, wallet, words, expected):
    try:
        scenario.cli(wallet, *words)
    except RuntimeError as error:
        message = str(error)
        assert any(word in message.lower() for word in expected), message
        return message.splitlines()[-1]
    raise AssertionError(f"{words[:2]} unexpectedly succeeded")


def stock_read(client, endpoint, *words):
    url = endpoint.replace("http://", "ws://", 1).replace("https://", "wss://", 1)
    args = ["--network", url, "--fallback-endpoints", "none", "--archive-endpoints", "none", "--json"]
    env = {key: value for key, value in os.environ.items() if not key.startswith("BT_")}
    env.update(BT_NETWORK=url, BT_FALLBACK_ENDPOINTS="none", BT_ARCHIVE_ENDPOINTS="none")
    value = subprocess.run([client, *words, *args], capture_output=True,
                           env=env, text=True, timeout=90)
    if value.returncode:
        raise RuntimeError(f"{client} failed {' '.join(words)}: {value.stderr} {value.stdout}")
    return json.loads(value.stdout)


def exercise(s):
    assert s.report["spec"] == 36
    chain = s.chain
    assert all(STOCK_CLIENTS), "install btcli or specify SILT_STOCK_BTCLI"
    _, block = chain.head()
    direct = chain.call("state_call", "SubnetRegistrationRuntimeApi_get_network_registration_cost", "0x", block)
    assert int.from_bytes(bytes.fromhex(direct.removeprefix("0x")), "little") == 1_000_000_000
    stock = []
    failures = []
    for client in STOCK_CLIENTS:
        version = subprocess.check_output([client, "--version"], text=True).strip()
        try:
            reply = stock_read(client, chain.endpoint, "subnet", "create-cost")
        except RuntimeError as error:
            failures.append(str(error))
            stock.append(dict(cli=version, error=str(error)))
        else:
            assert float(reply["tao"]) == 1, reply
            stock.append(dict(cli=version, reply=reply))
    s.note("stockCreateCost", dict(stateCall=direct, clients=stock))

    wallet = s.cli("owner", "wallet", "create", "--unencrypted")
    hot = s.cli("owner/default", "wallet", "show")
    s.cli("operator", "transfer", "1.5", "--to", wallet["address"])
    s.cli("operator", "transfer", "0.03", "--to", hot["address"])
    values = dict(subnet_name="Original", github_repo="https://example.org/repo", subnet_contact="team@example.org",
                  subnet_url="https://example.org", discord="sample", description="initial",
                  logo_url="https://example.org/icon", additional="extra")
    flags = [word for name, value in values.items() for word in ("--" + name.replace("_", "-"), value)]
    created = s.cli("owner", "subnet", "create", "--max-burn", "1", "-H", "default", *flags, "--yes")
    cold_key = chain.account(wallet["address"])
    hot_key = chain.account(hot["address"])
    receipt = chain.query({"LastSubnetRegistration": {"owner": cold_key}}, created["block"])
    uid = receipt["netuid"]
    asset = receipt["asset"]
    if not failures:
        for client, entry in zip(STOCK_CLIENTS, stock):
            symbols = stock_read(client, chain.endpoint, "query", "token-symbols")
            assert symbols[str(uid)] == bytes(asset).decode(), symbols
            updated = stock_read(client, chain.endpoint, "subnet", "create-cost")
            assert 1 < float(updated["tao"]) <= 2, updated
            schedule = stock_read(client, chain.endpoint, "query", "subnet-start-schedule", "--netuid", str(uid))
            unknown = stock_read(client, chain.endpoint, "query", "subnet-start-schedule", "--netuid", "65535")
            assert schedule["registered_at"] == created["height"] and schedule["netuid"] == uid, schedule
            assert schedule["start_call_delay"] == 0 and schedule["earliest_start_block"] == created["height"]
            # The upstream read applies the storage default, even for an unregistered netuid.
            assert unknown["registered_at"] == 0 and unknown["earliest_start_block"] == 0, unknown
            entry.update(symbols=symbols, afterRegistration=updated, schedule=schedule, unknownSchedule=unknown)
    ref = ["--netuid", str(uid)]
    role = ["-H", "default"]
    def profile(block=None):
        raw = chain.query({"SubnetIdentity": {"netuid": uid}}, block)
        return {key: bytes(value).decode() for key, value in raw.items()}
    def stock_profile(stage, expected):
        for client, entry in zip(STOCK_CLIENTS, stock):
            identity = stock_read(client, chain.endpoint, "sudo", "get-identity", str(uid))
            assert identity == expected, (stage, identity)
            entry.setdefault("identity", {})[stage] = identity

    assert profile(created["block"]) == values
    stock_profile("atRegistration", values)
    patch = s.cli("owner", "sudo", "set-identity", *ref, "--name", "Patched", "--yes")
    assert profile(patch["block"]) == dict(values, subnet_name="Patched")
    stock_profile("afterEdit", dict(values, subnet_name="Patched"))
    replaced = s.cli("owner", "tx", "set-subnet-identity", *ref, "--subnet-name", "Updated", "--description", "second", "--yes")
    final = dict.fromkeys(values, "")
    final.update(subnet_name="Updated", description="second")
    assert profile(replaced["block"]) == final
    stock_profile("afterReplacement", final)
    s.note("stockIdentity", dict(netuid=uid, clients=[dict(cli=entry["cli"], stages=sorted(entry["identity"]))
                                                    for entry in stock]))
    queried = s.cli("owner", "query", "subnet-identity", *ref)
    assert queried["identity"] == final
    wrong = rejected(s, "operator", ["tx","set-subnet-identity",*ref,"--subnet-name","Other","--yes"], ["owner"])
    assert profile() == final
    s.note("identity", dict(netuid=uid, initial=values, overwritten=final, create=created["block"],
                            patch=patch["block"], replace=replaced["block"], nonOwner=wrong))

    query = {"Serving": {"asset": asset, "hotkey": hot_key}}
    def view(block=None):
        return chain.query(query, block)
    initial = view()
    assert initial["rate_limit"] == 50 and all(initial[k] is None for k in ("certificate","prometheus","axon")), initial
    cert = "0x01" + "ab" * 32
    tls = s.cli("owner", "axon", "set", *ref, *role, "--ip", "192.0.2.7", "--port", "8091", "--tls", "--certificate", cert, "--yes")
    first = view(tls["block"])
    assert first["certificate"] == {"algorithm": 1, "public_key": [171]*32}, first
    assert first["axon"][0] == tls["height"] and first["axon"][1]["port"] == 8091
    refused = rejected(s,"owner",["axon","set",*ref,*role,"--ip","192.0.2.8","--port","8092","--yes"],
                       ["limit", "wait", "eligible at block"])
    assert view() == first
    metrics = s.cli("owner","tx","serve-prometheus",*ref,*role,"--ip","2001:db8::7","--port","9001","--yes")
    monitored = view(metrics["block"])
    assert monitored["prometheus"][0] == metrics["height"] and monitored["prometheus"][1]["port"] == 9001
    assert monitored["prometheus"][1]["ip_type"] == 6 and monitored["axon"] == first["axon"]
    rejected(s, "owner", ["tx","serve-prometheus",*ref,*role,"--ip","192.0.2.9","--port","9002","--yes"],
             ["limit", "wait", "eligible at block"])
    assert view() == monitored
    setter = ["sudo","set",*ref,"--name","serving_rate_limit","--value","3","--yes"]
    rejected(s,"operator",setter,["owner"])
    changed = s.cli("owner",*setter)
    assert view(changed["block"])["rate_limit"] == 3
    wait_for(lambda: chain.head()[0], lambda height: height >= tls["height"] + 3, "updated serving interval")
    reset = s.cli("owner", "axon", "reset", *ref, *role, "--yes")
    cleared = view(reset["block"])
    assert cleared["axon"][1]["port"] == 1 and not any(cleared["axon"][1]["ip"])
    assert cleared["certificate"] == first["certificate"] and cleared["prometheus"] == monitored["prometheus"]
    s.cli("owner","axon","show",*ref,"--hotkey",hot["address"])
    s.note("serving",dict(netuid=uid, hotkey=hot["address"],initial=initial,
                          first=first, afterMetrics=monitored, afterReset=cleared,
                          rateChange=changed["block"], rejectedEarly=refused))
    s.report["runtimeCodeHash"] = chain.call("state_getStorageHash", "0x3a636f6465", chain.genesis)
    assert not failures, failures


if __name__ == "__main__":
    run_scenario("endpoint-identity-v36", exercise)
