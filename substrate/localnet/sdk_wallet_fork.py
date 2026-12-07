"""Cross-restore two wallets and settle transfers and an alpha-paid order on a disposable v20 node."""
import argparse
import hashlib
import json
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile

from sdk_graded_work import ROOT, practice_node, wait_for
from sdk_wallet import local, require
from wallet_fork_browser import browser_pages, until

ASSET = list(b"GAMMA")
FEE = 1_000_000
FUND = 100_000_000
TRANSFER = FUND - FEE


def prepare_market(chain, home):
    command = [sys.executable, str(ROOT / "substrate/clients/siltcli"), "--wallet-bin", chain.wallet,
               "--home", str(home / "wallets"), "--rpc", chain.endpoint, "--genesis", chain.genesis,
               "--account", "operator", "--json", "subnet"]
    try:
        chain.query({"Subnet": {"asset": ASSET}})
    except ValueError as error:
        if str(error) != "unknown subnet":
            raise
        subprocess.run([*command, "create", "GAMMA", "--mode", "Null", "--tempo", "8",
                        "--lot-grains", "1000", "--max-burn", "1"], check=True, stdout=subprocess.DEVNULL)
    owner = chain.query({"Subnet": {"asset": ASSET}})["subnet"]["owner"]
    if not chain.query({"Holding": {"asset": ASSET, "account": owner}})["registered_miner"]:
        for cmd in (["enroll", "GAMMA"], ["commission", "GAMMA", "5"]):
            subprocess.run([*command, *cmd], check=True, stdout=subprocess.DEVNULL)


def account_at(chain, actor, block):
    account = chain.query({"Account": {"account": actor}}, block)
    holding = chain.query({"Holding": {"asset": ASSET, "account": actor}}, block)
    return dict(silt=account["free"], nonce=account["nonce"], gamma=holding["balance"])


def finalized(page, chain, profile, starting_nonce, button, password_input, password, category):
    key = "pending:" + chain.genesis + ":" + profile["account"]
    page.js("delete window.auditPending[" + json.dumps(key) + "]")
    page.fill(password_input, password)
    page.click(button)
    pending = until(lambda: page.js("window.auditPending[" + json.dumps(key) + "]"), "UI signed " + category)
    require(pending["account"] == profile["account"] and str(pending["nonce"]) == str(starting_nonce),
            "wallet signed for a different account or nonce")
    result = chain.wait(pending, pending["height"], True, pending["block"])
    receipt = result["receipt"]
    require(result["finalized"] and receipt["error"] is None and receipt["fee"] == FEE and
            bytes(receipt["account"]).hex() == profile["account"], "runtime receipt differs")
    receipt_key = category + "Receipt:" + chain.genesis + ":" + profile["account"]
    ui = until(lambda: page.js("chrome.storage.local.get(" + json.dumps(receipt_key) + ").then(x => x[" +
                              json.dumps(receipt_key) + "]).then(r => r?.height === " + str(result["height"]) + " ? r : null)"),
               "wallet recorded " + category + " receipt")
    require(ui["height"] == result["height"] and ui["block"] == result["block"] and ui["error"] is None,
            "UI receipt is at a different block")
    return dict(height=result["height"], block=result["block"], tx=result["tx_id"],
                extrinsic=result["extrinsic_hash"], fee=receipt["fee"],
                alphaSold=receipt["asset_sold"], nativeChange=receipt["native_change"])


def transfer(page, chain, profile, password, recipient):
    actor = list(bytes.fromhex(profile["account"]))
    receiver = list(bytes.fromhex(recipient["account"]))
    page.click("#send-open")
    page.fill("#send-to", recipient["address"])
    page.fill("#send-amount", "0.099")
    page.click("#send-review")
    until(lambda: page.visible("#send-confirm"), "reviewed transfer")
    record = finalized(page, chain, profile, 0, "#send-confirm", "#send-password", password, "send")
    parent = chain.call("chain_getHeader", record["block"])["parentHash"]
    before, after = (account_at(chain, actor, block) for block in (parent, record["block"]))
    destination_before, destination_after = (account_at(chain, receiver, block) for block in (parent, record["block"]))
    require((before["silt"], after["silt"], after["nonce"]) == (FUND, 0, 1)
            and destination_after["silt"] - destination_before["silt"] == TRANSFER, "transfer balance mismatch")
    record.update(senderBefore=before["silt"], senderAfter=after["silt"], recipientCredit=TRANSFER)
    return record


def alpha_order(page, chain, sender, password, operator):
    actor = list(bytes.fromhex(sender["account"]))
    send = lambda action: chain.send(operator, {"Paid": {"fee": "Native", "call": action}})
    send({"Subnet": {"Transfer": {"id": ASSET, "to": actor, "amount": 500_000_000}}})
    page.click('nav [data-view="markets"]')
    if not page.visible("#trade-ask"):
        page.click("#advanced-view")
    page.click("#trade-ask")
    page.expect("#trade-available", "Available 0.5 GAMMA")
    page.fill("#trade-quantity", "0.1")
    page.fill("#trade-price", "0.2")
    # Inspect the UI's RPC traffic count without changing the node, quotes, or signatures.
    page.js("""window.auditSubmitCount=0; const originalFetch=window.fetch;
       window.fetch=function(url, options) {
         if (options?.body && JSON.parse(options.body).method==='author_submitExtrinsic') window.auditSubmitCount++;
         return originalFetch.apply(this, arguments);
       }""")
    h0, b0 = chain.head()
    before = account_at(chain, actor, b0)
    require(before == dict(silt=0, nonce=1, gamma=500_000_000), "fixture needs an alpha-only wallet")
    require(not chain.query({"Book": {"asset": ASSET}}, b0)["bids"], "expected an empty book")
    page.click("#trade-review")
    reason = until(lambda: page.text("#error") if page.visible("#error") else None, "empty book explanation")
    require("bid" in reason.lower() and not page.visible("#trade-submit"), f"Unexpected empty book review: {reason}")
    h1, b1 = wait_for(chain.head, lambda head: head[0] >= h0+2, "unchanged balance across finality")
    require(account_at(chain, actor, b1) == before and page.js("window.auditSubmitCount") == 0, "failed preflight changed state")
    empty = dict(reason=reason, submissions=0, before=before, heightBefore=h0, heightAfter=h1)
    for quantity, price in ((2_000_000, 133), (6_860_000, 107)):
        send({"Market": {"Place": {"asset": ASSET, "side": "Buy", "price": price, "quantity": quantity}}})
    page.click("#trade-review")
    until(lambda: page.visible("#trade-submit"), "funded fee review")
    terms = page.text("#trade-terms")
    require("0.00886 GAMMA" in terms and "0.107 SILT" in terms, "fee maximum or price missing from review")
    record = finalized(page, chain, sender, 1, "#trade-submit", "#trade-password", password, "trade")
    after = account_at(chain, actor, record["block"])
    book = chain.query({"Book": {"asset": ASSET}}, record["block"])
    require(after == dict(silt=20, nonce=2, gamma=391_140_000) and record["alphaSold"] == 8_860_000
            and record["nativeChange"] == 20 and not book["bids"] and page.js("window.auditSubmitCount") == 1,
            "fee-funded order accounting differs")
    require(len(book["asks"]) == 1 and book["asks"][0]["remaining"] == 100_000_000 and
            book["asks"][0]["price"] == 200 and book["asks"][0]["owner"] == actor, "missing funded ask")
    record.update(before=before, after=after, gammaInNewAsk=100_000_000)
    return {"emptyBook": empty, "funded": record}


def alpha_transfer(page, chain, profile, recipient, password, operator):
    actor = list(bytes.fromhex(profile["account"]))
    receiver = list(bytes.fromhex(recipient["account"]))
    chain.send(operator, {"Paid": {"fee": "Native", "call": {"Subnet": {"Transfer": {
        "id": ASSET, "to": actor, "amount": 10_000_001}}}}})
    chain.send(operator, {"Paid": {"fee": "Native", "call": {"Market": {"Place": {
        "asset": ASSET, "side": "Buy", "quantity": 10_000_000, "price": 100}}}}})
    page.click('nav [data-view="wallet"]')
    page.click("#send-open")
    page.js("const asset=document.querySelector('#send-asset');asset.value='GAMMA';"
            "asset.dispatchEvent(new Event('change',{bubbles:true}))")
    page.fill("#send-to", recipient["address"])
    page.fill("#send-amount", "0.000000001")
    page.click("#send-review")
    until(lambda: page.visible("#send-confirm"), "one-grain GAMMA transfer review")
    terms = page.text("#send-terms")
    require("0.01 GAMMA maximum" in terms and recipient["address"] in terms, "alpha send terms differ")
    record = finalized(page, chain, profile, 1, "#send-confirm", "#send-password", password, "send")
    parent = chain.call("chain_getHeader", record["block"])["parentHash"]
    before, after = (account_at(chain, actor, at) for at in (parent, record["block"]))
    dest_before, dest_after = (account_at(chain, receiver, at) for at in (parent, record["block"]))
    require(after["silt"] == before["silt"] == 0 and before["gamma"] == 10_000_001 and after["gamma"] == 0
            and dest_after["gamma"] - dest_before["gamma"] == 1 and record["alphaSold"] == 10_000_000,
            "alpha send balance, fee, or recipient differs")
    record.update(before=before, after=after, recipientCreditGrains=1)
    return record


def run(base, home, chain, operator, meta, binary, original, fork):
    require(chain.call("state_getRuntimeVersion")["specVersion"] == 20, "v20 fixture required")
    prepare_market(chain, home)
    operator_key = home / "wallets/accounts/operator/wallet.key"
    owner = list(bytes.fromhex(operator["account"]))
    wait_for(lambda: chain.query({"Holding": {"asset": ASSET, "account": owner}})["balance"],
             lambda value: value >= 500_000_000, "GAMMA owner rewards")
    recipient = local(chain.wallet, "keygen", base / "recipient.key")
    password = secrets.token_urlsafe(22)
    report = dict(scope="Two unpacked extensions side by side in a fresh Chromium profile on a disposable single-validator Silt Docker chain. User-facing forms create, export, restore, review and sign. A separate native client verifies finalized receipts and balance deltas.",
                  runtime=20, genesis=chain.genesis, image=meta["image"], accounts={}, transfers={})
    build_inventory = fork / "silt-talisman-build.json"
    report["buildInventorySha256"] = hashlib.sha256(build_inventory.read_bytes()).hexdigest()
    hash_picker = hashlib.sha256()
    for path in sorted(p for p in fork.rglob("*") if p.is_file()):
        hash_picker.update(path.relative_to(fork).as_posix().encode() + b"\0" + hashlib.sha256(path.read_bytes()).digest())
    report["extensionTreeSha256"] = hash_picker.hexdigest()
    with browser_pages(binary, base, (original, fork)) as (reference, page):
        page.connect_node(chain)
        page.arm_receipts()
        for scheme in ("sr25519", "ml-dsa-65"):
            profile, backup = reference.backup(base, password, scheme)
            page.restore(backup, password, profile)
            require(not profile["linked"] if scheme == "ml-dsa-65" else profile["address"] != profile["linked"],
                    "linked address must be distinct from Silt receiving address")
            report["accounts"][scheme] = profile
            chain.send(operator_key, {"Transfer": {"to": list(bytes.fromhex(profile["account"])), "amount": FUND}})
            report["transfers"][scheme] = transfer(page, chain, profile, password, recipient)
            print(f"{scheme} backup restored; transfer finalized at {report['transfers'][scheme]['height']}", flush=True)
            page.click('nav [data-view="wallet"]')
        report["gamma"] = alpha_order(page, chain, profile, password, operator_key)
        print(f"Empty book rejected. Funded GAMMA order finalized at {report['gamma']['funded']['height']}", flush=True)
        page.click('nav [data-view="wallet"]')
        sr = report["accounts"]["sr25519"]
        selector = '#fork-sidebar button[title="' + sr["address"] + '"]'
        page.click(selector)
        until(lambda: page.profile() == sr, "switched fork account")
        page.click('nav [data-view="wallet"]')
        report["gamma"]["oneGrainTransfer"] = alpha_transfer(page, chain, sr, recipient, password, operator_key)
    require(report["buildInventorySha256"] == hashlib.sha256(build_inventory.read_bytes()).hexdigest(),
            "wallet build changed during the rehearsal")
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wallet", required=True, type=Path)
    parser.add_argument("--browser", required=True, type=Path)
    parser.add_argument("--fork", type=Path, default=ROOT / "dist/silt-talisman-wallet")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if args.output.exists():
        parser.error("choose an unused receipt path")
    source = ROOT / "tools/browser-extension"
    with tempfile.TemporaryDirectory(prefix="silt-wallet-fork-") as temp:
        directory = Path(temp).resolve()
        with practice_node(directory / "node", "silt-sdk:subnet-v20", args.wallet.resolve()) as (chain, owner, meta):
            report = run(directory, directory / "node", chain, owner, meta, args.browser, source, args.fork.resolve())
    with args.output.open("x") as stream:
        stream.write(json.dumps(report, indent=2) + "\n")
