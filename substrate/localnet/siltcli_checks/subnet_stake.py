"""Exercise btcli-style subnet stake commands against funded Silt bids and asks."""
from common import run_scenario
from personal_rehearsal import wait_for


def exercise(s):
    maker = s.cli("maker", "wallet", "create", "--unencrypted")
    holder = s.cli("holder", "wallet", "create", "--unencrypted")
    hot = s.cli("maker/default", "wallet", "show")
    s.cli("operator", "transfer", "1.5", "--to", maker["address"])
    s.cli("operator", "transfer", "0.1", "--to", holder["address"])
    created = s.cli("maker", "subnet", "create", "BOOK", "--tempo", "8", "--lot-grains", "1000", "--yes")
    uid = created["registration"]["netuid"]
    ref = ["--netuid", str(uid), "--hotkey", hot["address"]]
    asset = list(b"BOOK")
    owner = list(bytes.fromhex(maker["account"]))
    trader = list(bytes.fromhex(holder["account"]))
    target = list(bytes.fromhex(hot["account"]))
    s.cli("maker", "sudo", "start", "--netuid", str(uid), "--yes")
    wait_for(lambda: s.chain.query({"Holding": dict(asset=asset, account=owner)})["balance"],
             lambda balance: balance >= 50_000_000, "funded subnet-owner alpha")

    def order(kind, amount, price):
        call = {kind: dict(asset=asset, quantity=amount, price=price)}
        key = s.home / "wallets/accounts/maker/wallet.key"
        result = s.chain.send(key, {"Paid": {"fee": "Native", "call": {"Market": call}}})
        assert result["finalized"] and result["receipt"]["error"] is None

    stable = next(row["account"] for row in s.chain.query({"Neurons": {"asset": asset}})
                  if row["hotkey"] == target)

    def position(block):
        original = s.chain.query({"SubnetPosition": dict(asset=asset, holder=trader, validator=stable)}, block)
        by_hotkey = s.chain.query({"SubnetPosition": dict(asset=asset, holder=trader, validator=target)}, block)
        assert by_hotkey == original
        return original

    def funds(block):
        return s.chain.query({"Account": {"account": trader}}, block)["free"]

    before, tip = s.chain.head()
    for flags in (["--dry-run"], ["--yes"]):
        try:
            s.cli("holder", "stake", "add", *ref, "--amount", "0.01", *flags)
        except RuntimeError as error:
            assert "insufficient funded orders" in str(error)
        else:
            raise AssertionError("an empty book accepted a subnet stake")
    assert funds(tip) == funds(s.chain.head()[1])
    lot = s.chain.query({"Subnet": {"asset": asset}})["subnet"]["lot_size"]
    order("PassiveSell", 50_000_000, lot)
    order("PassiveBuy", 20_000_000, lot // 2)
    preview = s.cli("holder", "stake", "add", *ref, "--amount", "0.01", "--dry-run")
    assert preview["state"] == "preview" and preview["total_grains"] == preview["fee_grains"] + 10_000_000
    bought = s.cli("holder", "stake", "add", *ref, "--amount", "0.01", "--yes")
    parent = s.chain.call("chain_getHeader", bought["block"])["parentHash"]
    before_buy, after_buy = position(parent), position(bought["block"])
    assert int(after_buy["deposited"]) - int(before_buy["deposited"]) == 10_000_000
    assert int(after_buy["shares"]) > int(before_buy["shares"])
    assert funds(parent) - funds(bought["block"]) == 10_000_000 + bought["receipt"]["fee"]
    listing = s.cli("holder", "stake", "list", "--coldkey", holder["address"])
    owned = next(row for row in listing["positions"] if row["netuid"] == uid)
    assert owned["hotkey"] == hot["address"] and owned["registered"] and owned["coldkey"] == holder["address"]
    assert owned["stakeGrains"] == position(listing["block"])["stake"]
    assert owned["bestBidValueGrains"] == owned["stakeGrains"] * (lot // 2) // lot
    all_positions = s.cli("holder", "stake", "list", "--all")
    same = next(row for row in all_positions["positions"] if row["coldkey"] == holder["address"] and row["netuid"] == uid)
    assert same["stakeGrains"] == position(all_positions["block"])["stake"]
    sold = s.cli("holder", "stake", "remove", *ref, "--amount", "0.004", "--yes")
    parent = s.chain.call("chain_getHeader", sold["block"])["parentHash"]
    before_sell, after_sell = position(parent), position(sold["block"])
    assert int(after_sell["withdrawn"]) - int(before_sell["withdrawn"]) == 4_000_000
    assert int(after_sell["shares"]) < int(before_sell["shares"])
    assert funds(sold["block"]) - funds(parent) == 2_000_000 - sold["receipt"]["fee"]
    s.note("fundedStake", dict(emptyBookBlock=before, netuid=uid, buy=bought["block"], sell=sold["block"],
                               boughtAlpha=10_000_000, soldAlpha=4_000_000, saleProceeds=2_000_000,
                               redeemableChangeOnBuy=after_buy["stake"] - before_buy["stake"],
                               redeemableChangeOnSale=after_sell["stake"] - before_sell["stake"],
                               workKeyAndStablePoolAgree=True, listingBlock=listing["block"],
                               allWalletsBlock=all_positions["block"], listedPosition=owned))


if __name__ == "__main__":
    run_scenario("subnet-stake", exercise)
