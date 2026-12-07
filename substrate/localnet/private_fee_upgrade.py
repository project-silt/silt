"""Check cold v37 grants and service orders across a precommitted private fee upgrade.

Build the candidate with build_private_fee_v38.sh, then use a fresh SILT_TESTNET_HOME
and the shipped v37 operator with silt-testnet up --stage-private-fee-v38 WASM --yes.
Use the same Wasm and network home here. The actors directory is a resumable local
wallet store. Only the output receipt and optional metadata capture are public.
"""

import argparse
import hashlib
import os
import subprocess
import time
from pathlib import Path

from sdk_live_upgrade import record
from sdk_wallet import MAX_BLOCK_ITEM_BYTES, RpcReplyLost, extrinsic_bytes, local, require
from silt_cli_status import Scale
from v37_stake_identity_edges import ASSET, finish, registered_subnet, save

SCENARIO = "Private v37 to v38 fee and custody upgrade"
ORIGINAL_CODE = "0xef402870d8e93f291b1eb17d3d31512c64fd40f80075fe2bf7046fd2f3a99638"
OLD, NEW = 1_000_000, 100_000
SPONSOR, WORKER, BUYER, PROVIDER = "successor/default", "miner/default", "trader", "entrant"
ROLES = (SPONSOR, WORKER, BUYER, PROVIDER)
PRICE = 1000
# Twox128("SiltEconomy") ++ Twox128("GrantReserves"), as in silt-custody prefixes-v38.
GRANT_RESERVES = "0x13a9cf7f9fee1f94a4d548e8da9b8a147115e284de0c54c75fd6ae85cfd3c5a7"


def digest(data):
    return "0x" + hashlib.blake2b(data, digest_size=32).hexdigest()


def wait(check, description):
    deadline = time.monotonic() + 240
    while time.monotonic() < deadline:
        try:
            result = check()
        except RpcReplyLost:
            # An observer can pause its authenticated RPC while compiling the new Wasm.
            result = None
        if result:
            return result
        time.sleep(1)
    raise TimeoutError(description)


def upgrade_receipt(chain, at):
    status = Scale(chain.call("state_call", "SiltUpgradeApi_status", "0x", at))
    version = status.number(4)
    plan = None
    if status.flag():
        plan = {"code": "0x" + status.take(32).hex(), "version": status.number(4), "from": status.number(4)}
    applied = record(status)
    status.finish()
    return version, plan, applied


def enact(fx, wasm, last_v37, metadata_output):
    chain, target = fx.chain, wasm.read_bytes()
    code = digest(target)
    require(fx.meta["private_fee_candidate"] == code and fx.report["runtimeCode"] == ORIGINAL_CODE,
            "wrong committed target or historical runtime")
    version, plan, applied = upgrade_receipt(chain, last_v37)
    require(version == 37 and plan["version"] == 38 and plan["code"] == code and not applied,
            "finalized v37 state lacks the test authorization")
    encoded = subprocess.check_output([
        "docker", "run", "--rm", "--pull=never", "--network", "none", "--mount",
        f"type=bind,source={wasm},target=/candidate.wasm,readonly", fx.meta["image"],
        "silt-sdk-node", "encode-upgrade", "--runtime-wasm", "/candidate.wasm",
    ], text=True, timeout=120).strip()
    wire = bytes.fromhex(encoded.removeprefix("0x"))
    tx = digest(wire)
    require(wire.endswith(target), "node did not encode the committed runtime")
    if upgrade_receipt(chain, chain.head()[1])[0] == 37 and not fx.report.get("upgradeSubmission"):
        try:
            require(chain.call("author_submitExtrinsic", encoded) == tx, "node returned unexpected upgrade hash")
        except RpcReplyLost:
            # The node may already have received the exact bytes. Follow the finalized receipt.
            pass
        fx.report["upgradeSubmission"] = tx
        save(fx.checkpoint, fx.report)
    applied = wait(lambda: upgrade_receipt(chain, chain.head()[1])[2], "activation did not finalize")
    height = applied["height"]
    require(applied == {"height": height, "oldVersion": 37, "newVersion": 38, "codeHash": code},
            "incorrect applied upgrade")
    wait(lambda: chain.head()[0] > height, "no block produced under new code")
    checks = []
    for n in (height - 1, height, height + 1):
        at = chain.call("chain_getBlockHash", n)
        code_hash = chain.call("state_getStorageHash", "0x3a636f6465", at)
        reg = chain.call("state_getRuntimeVersion", at)
        fee = chain.query("Supply", at)["fee"]
        body = chain.call("chain_getBlock", at)["block"]
        matches = sum(digest(extrinsic_bytes(x, limit=MAX_BLOCK_ITEM_BYTES)) == tx for x in body["extrinsics"])
        expect = (37, ORIGINAL_CODE, OLD) if n < height else (38, code, NEW)
        require((reg["specVersion"], code_hash, fee) == expect and matches == int(n == height),
                "unexpected runtime, fee or committed upgrade inclusion")
        checks.append({"height": n, "block": at, "code": code_hash, "spec": reg["specVersion"], "fee": fee,
                       "stateRoot": body["header"]["stateRoot"], "upgradeInclusions": matches})
    if metadata_output:
        at = checks[-1]["block"]
        metadata = chain.call("state_call", "Metadata_metadata_at_version", "0x0f000000", at)
        require(metadata.startswith("0x01"), "runtime did not return v15 metadata")
        save(metadata_output, {**checks[-1], "genesis": chain.genesis, "metadata": metadata})
    fx.report["upgrade"] = {"extrinsic": tx, "wasmSha256": hashlib.sha256(target).hexdigest(),
                            "candidateBytes": len(target), "applied": applied, "checkpoints": checks}
    save(fx.checkpoint, fx.report)
    return checks


def run(args):
    fx = registered_subnet(args.network, args.home, args.wallet, args.cli, SCENARIO, expected_versions=(37, 38))
    require(fx.report["runtime"] == 37 and fx.report["runtimeCode"] == ORIGINAL_CODE, "must start on shipped v37")
    c = fx.chain
    marked = fx.report.setdefault("custodyCheckpoints", {})

    def observe(at):
        supply = c.query("Supply", at)
        return {"fee": supply["fee"], "grantEscrow": supply["fee_grants"],
                "serviceEscrow": supply["service_sponsorship"], "alphaEscrow": fx.query("Subnet", at)["services"],
                "free": {r: fx.native(r, at)["free"] for r in ROLES},
                "alpha": {r: fx.query("Holding", at, account=fx.identity(r))["balance"] for r in (BUYER, PROVIDER)}}

    def signed(label, role, call, base, fee="Native", free=None, grants=0, services=0, alpha=None, escrow=0):
        row = fx.signed(label, role, {"Paid": {"fee": fee, "call": call}}, observe)
        before, after = row["stateBefore"], row["stateAfter"]
        require(not row["error"] and row["fee"] == before["fee"] == after["fee"] == base,
                f"{label}: receipt or fee differs: {row['error']}")
        for key, expected in [("free", free or {}), ("alpha", alpha or {})]:
            delta = {r: after[key][r] - value for r, value in before[key].items()}
            require(all(delta[r] == expected.get(r, 0) for r in delta), f"{label}: unexpected {key} deltas {delta}")
        amounts = (after["grantEscrow"] - before["grantEscrow"], after["serviceEscrow"] - before["serviceEscrow"],
                   after["alphaEscrow"] - before["alphaEscrow"])
        require(amounts == (grants, services, escrow), f"{label}: incorrect escrow movement {amounts}")
        require(sum((free or {}).values()) + grants + services == -base, f"{label}: unbalanced native ledger")
        require(sum((alpha or {}).values()) + escrow == 0, f"{label}: unbalanced subnet ledger")
        return row

    def marker(name, row):
        marked[name] = {"height": row["height"], "block": row["block"]}
        save(fx.checkpoint, fx.report)

    def object_id(role, row, kind):
        return list(bytes.fromhex(local(args.wallet, "service-id", c.genesis, bytes(fx.identity(role)).hex(),
                                       str(row["before"]["nonce"]), kind)))

    def grant(label, n, base, call):
        payload = local(args.wallet, "hash-call", data=call)
        issued = signed(label, SPONSOR, {"Grant": {"worker": fx.identity(WORKER), "nonce": n,
                        "call_hash": list(bytes.fromhex(payload)), "expires": c.head()[0] + 3000}}, base,
                        free={SPONSOR: -2 * base}, grants=base)
        key = {"sponsor": fx.identity(SPONSOR), "worker": fx.identity(WORKER), "nonce": n}
        terms = c.query({"Grant": key}, issued["block"])
        require(terms and bytes(terms[0]).hex() == payload, "stored grant does not bind the call")
        raw_key = bytes(key["sponsor"] + key["worker"]) + n.to_bytes(8, "little")
        address = GRANT_RESERVES + hashlib.blake2b(raw_key, digest_size=16).hexdigest() + raw_key.hex()
        raw = c.call("state_getStorage", address, issued["block"])
        reserve = int.from_bytes(bytes.fromhex(raw[2:]), "little") if raw else None
        require(reserve == (NEW if base == NEW else None), "incorrect per-grant raw reservation")
        fx.report.setdefault("perGrantStorage", {})[label] = {
            "height": issued["height"], "storageKey": address, "raw": raw, "reserved": base,
        }
        return key, issued

    def grant_settled(key, row):
        require(c.query({"Grant": key}, row["parent"]) is not None and c.query({"Grant": key}, row["block"]) is None,
                "grant did not settle exactly once")

    def publish(name, window, funds):
        row = signed(name, PROVIDER, {"Service": {"Publish": {"asset": ASSET, "terms": [9] * 48,
                     "endpoint": list(b"https://private-service.invalid"), "price": PRICE, "window": window,
                     "sponsorship": funds}}}, OLD, free={PROVIDER: -funds - OLD}, services=funds)
        return object_id(PROVIDER, row, "offer")

    def buy(name, offer, base):
        row = signed(name, BUYER, {"Service": {"Buy": {"offer": offer, "request": [7] * 48, "max_price": PRICE,
                     "valid_until": c.head()[0] + 300}}}, base, "Service", services=-base,
                     escrow=PRICE, alpha={BUYER: -PRICE})
        order = object_id(BUYER, row, "order")
        stored = c.query({"Purchase": {"id": order}}, row["block"])
        require(stored and stored["refund_fee"] == base and stored["price"] == PRICE,
                "incorrect recorded purchase reserve")
        return order, stored, row

    seed = fx.signed("seedBuyerAlpha", "owner", {"Paid": {"fee": "Native", "call": {"Subnet": {
        "Transfer": {"id": ASSET, "to": fx.identity(BUYER), "amount": 10 * PRICE}}}}})
    require(seed["fee"] == OLD and not seed["error"], "failed to seed service buyer")
    first_nonce = fx.native(WORKER, seed["block"])["nonce"]
    transfer = {"Transfer": {"to": fx.identity(BUYER), "amount": 1234}}
    legacy_use, _ = grant("oldGrantToUse", first_nonce, OLD, transfer)
    legacy_revoke, _ = grant("oldGrantToRevoke", first_nonce + 1, OLD, transfer)
    short = publish("oldShortOffer", 2, 7 * OLD)
    long = publish("oldLongOffer", 4096, 2 * OLD)
    old_refund, _, _ = buy("oldPrepaySponsoredRefund", short, OLD)
    old_native, _, _ = buy("oldPrepayNativeRefund", short, OLD)
    old_delivery, _, last = buy("oldPrepayDelivery", long, OLD)
    marker("legacyRows", last)
    checks = enact(fx, args.wasm, last["block"], args.metadata_output)
    for query in ([{"Grant": k} for k in (legacy_use, legacy_revoke)]
                  + [{"Purchase": {"id": order}} for order in (old_refund, old_native, old_delivery)]):
        states = [c.query(query, checkpoint["block"]) for checkpoint in checks]
        require(states[0] and states[0] == states[1] == states[2], "cold grant or purchase changed at upgrade")
    for checkpoint in checks:
        state = observe(checkpoint["block"])
        require(state["grantEscrow"] == 2 * OLD and state["serviceEscrow"] == 6 * OLD
                and state["alphaEscrow"] == 3 * PRICE, "upgrade changed outstanding obligations")

    current_use, mixed = grant("newGrantToUse", first_nonce + 2, NEW, transfer)
    marker("mixedGrants", mixed)
    current_revoke, _ = grant("newGrantToRevoke", first_nonce + 3, NEW, transfer)
    grant_fee = {"Grant": {"sponsor": fx.identity(SPONSOR)}}
    used = signed("useColdGrant", WORKER, transfer, NEW, grant_fee,
                  free={SPONSOR: OLD - NEW, WORKER: -1234, BUYER: 1234}, grants=-OLD)
    grant_settled(legacy_use, used)
    revoked = signed("revokeColdGrant", SPONSOR, {"Revoke": {"worker": fx.identity(WORKER), "nonce": first_nonce + 1}},
                     NEW, free={SPONSOR: OLD - NEW}, grants=-OLD)
    grant_settled(legacy_revoke, revoked)
    signed("nativeTransferNewFee", WORKER, transfer, NEW, free={WORKER: -NEW - 1234, BUYER: 1234})
    used = signed("useCurrentGrant", WORKER, transfer, NEW, grant_fee, free={WORKER: -1234, BUYER: 1234}, grants=-NEW)
    grant_settled(current_use, used)
    revoked = signed("revokeCurrentGrant", SPONSOR, {"Revoke": {"worker": fx.identity(WORKER), "nonce": first_nonce + 3}},
                     NEW, free={SPONSOR: 0}, grants=-NEW)
    grant_settled(current_revoke, revoked)
    current_order, stored, mixed = buy("newPrepaySponsoredRefund", short, NEW)
    marker("mixedServiceOrders", mixed)

    result = hashlib.sha384(b"private fulfilled service result").hexdigest()
    proof = local(args.wallet, "accept", args.home / "wallets/accounts/trader/wallet.key",
                  data={"genesis": c.genesis, "order": bytes(old_delivery).hex(), "result": result})
    delivered = signed("deliverColdPrepaidOrder", PROVIDER, {"Service": {"Deliver": {"order": old_delivery,
                       "result": list(bytes.fromhex(result)), "buyer_acceptance": proof}}}, NEW,
                       free={PROVIDER: OLD - NEW}, services=-OLD, escrow=-PRICE, alpha={PROVIDER: PRICE})
    require(c.query({"Purchase": {"id": old_delivery}}, delivered["block"]) is None, "delivered order survived")
    wait(lambda: c.head()[0] > stored["deadline"], "refund window did not expire")
    for name, order, reserve, payment, free in (
        ("refundColdSponsoredOrder", old_refund, OLD, "Service", {PROVIDER: OLD - NEW}),
        ("refundColdSeparatelyPaidOrder", old_native, OLD, "Native", {PROVIDER: OLD, BUYER: -NEW}),
        ("refundNewSponsoredOrder", current_order, NEW, "Service", {}),
    ):
        row = signed(name, BUYER, {"Service": {"Refund": {"order": order}}}, NEW, payment, free=free,
                     services=-reserve, escrow=-PRICE, alpha={BUYER: PRICE})
        require(c.query({"Purchase": {"id": order}}, row["block"]) is None, "refunded order survived")
    for label, offer, remainder in (("closeShortOffer", short, 3 * OLD - 2 * NEW), ("closeLongOffer", long, 0)):
        row = signed(label, PROVIDER, {"Service": {"Close": {"offer": offer}}}, NEW,
                     free={PROVIDER: remainder - NEW}, services=-remainder)
        require(c.query({"Offer": {"id": offer}}, row["block"]) is None, "closed offer survived")
    end = row["stateAfter"]
    require(end["grantEscrow"] == end["serviceEscrow"] == end["alphaEscrow"] == 0, "unsettled custody")
    marker("allSettled", row)
    return finish(fx, row, args.home)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for field in ("network", "home", "wallet", "cli", "wasm", "output", "metadata-output"):
        parser.add_argument("--" + field, type=lambda x: Path(x).resolve(), required=field != "metadata-output")
    options = parser.parse_args()
    os.umask(0o077)
    save(options.output, run(options))
