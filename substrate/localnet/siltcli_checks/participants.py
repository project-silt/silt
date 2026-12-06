"""Exercise participant, work-key and custody commands on a disposable NPoS chain."""
from common import run_scenario
from personal_rehearsal import wait_for
from sdk_wallet import require
from subnet_output import text_receipt_block


def exercise(s):
    symbol = "SEATS"
    asset = list(symbol.encode())
    identities = {"operator": s.operator}
    for name in ("child", "entrant", "cold", "hot", "successor"):
        identities[name] = s.cli(name, "wallet", "create", "--unencrypted")
        s.cli("operator", "transfer", "0.1", "--to-account", name)

    def address(name):
        return identities[name]["address"]

    def account(name):
        return list(bytes.fromhex(identities[name]["account"]))

    def call(name, verb, *args):
        return s.cli(name, "subnet", verb, symbol, *args)

    def reject(name, verb, message, *args):
        try:
            call(name, verb, *args)
        except RuntimeError as error:
            require(message in str(error), f"unexpected {verb} failure: {error}")
        else:
            raise AssertionError(f"{verb} unexpectedly succeeded")

    def query(variant, block=None, **fields):
        return s.chain.query({variant: dict(asset=asset, **fields)}, block)

    def roster(block):
        return {tuple(member["account"]) for member in query("SubnetEpoch", block)["members"] if member}

    def graph_row(graph, name):
        return next(row for row in graph["neurons"] if row["hotkey"] == address(name))

    def text_custody(verb, *args):
        rendered = s.text("operator", "subnet", verb, symbol, *args)
        return text_receipt_block(s.chain, rendered)

    quote = s.cli("operator", "subnet", "create-cost")
    require(quote["open"] and quote["burn_grains"] == 10**9, "first registration quote differs from the floor")
    created = call("operator", "create", "--mode", "Null", "--tempo", "10", "--permits", "1",
                   "--lot-grains", "1", "--max-burn", "1")
    netuid = query("Netuid", created["block"])
    require(netuid is not None, "created subnet has no numeric ID")
    limits = s.cli("operator", "subnets", "uid-limits")
    require(limits["null"]["roster"] >= 6 and limits["null"]["permits"] > 0, "unexpected Null UID limits")
    require("scoring targets" in s.text("operator", "subnet", "uid-limits"), "UID limits display missing capacities")
    policy = call("operator", "set-roster-policy", "--capacity", "6", "--when-full", "replace",
                  "--immunity-blocks", "20", "--protect-owner-uids", "1")
    saved = query("RosterPolicy", policy["block"])
    require(saved["capacity"] == 6 and saved["replacement"]["immunity_blocks"] == 20
            and saved["replacement"]["owner_protected"] == 1
            and s.cli("operator", "subnets", "roster-policy", "--netuid", str(netuid)) == saved,
            "roster policy query disagrees with the signed change")
    s.note("rosterPolicy", saved)
    require("Newcomer immunity" in s.text("operator", "subnet", "roster-policy", symbol), "roster display missing immunity")

    for name, verb in (("operator", "enroll"), ("child", "register"), ("entrant", "claim-uid")):
        enrolled = call(name, verb)
        require(tuple(account(name)) in roster(enrolled["block"]), f"{verb} left {name} outside the epoch roster")
    resigned = call("entrant", "resign")
    require(tuple(account("entrant")) not in roster(resigned["block"]), "resigned account retained its UID")

    call("cold", "prepare-hotkey", address("hot"))
    call("cold", "cancel-hotkey")
    reject("hot", "accept-hotkey", "coldkey has not proposed", address("cold"))
    call("cold", "prepare-hotkey", address("hot"))
    accepted = call("hot", "accept-hotkey", address("cold"))
    graph = s.cli("operator", "subnets", "show", "--netuid", str(netuid), "--block", str(accepted["height"]), "--keys")
    row = graph_row(graph, "hot")
    stable = row["staking_address"]
    require(row["custody_address"] == address("cold") and stable not in (address("hot"), address("cold"))
            and graph["hash"] == accepted["block"], "linked hotkey, custody or historical block differs")
    commission = call("cold", "hotkey-commission", stable, "5")
    validators = query("SubnetValidators", commission["block"], after=None, limit=16)
    observed = next(entry["take"] for who, entry in validators["entries"] if who == s.chain.account(stable))
    require(observed == 500 * 65535 // 10000, "linked operator's published commission differs")
    axon = call("hot", "serve-axon", "--ip", "192.0.2.5", "--port", "8091", "--version", "7")
    advertised = graph_row(call("operator", "metagraph", "--block", str(axon["height"])), "hot")["axon"]
    require(advertised["ip"] == "192.0.2.5" and advertised["port"] == 8091
            and advertised["version"] == 7 and advertised["block"] == axon["height"],
            "metagraph endpoint differs from the signed advertisement")
    s.note("linkedUid", dict(uid=row["uid"], publishedCommission=observed, endpoint=advertised))
    require(address("hot") in s.text("cold", "subnet", "show", symbol, "--keys")
            and "192.0.2.5:8091" in s.text("operator", "subnets", "metagraph", symbol),
            "human metagraph output omitted the work key or advertised endpoint")

    shares = [45875, 19660]
    call("operator", "set-mechanisms", "70,30")
    s.cli("operator", "subnets", "set-children", "--netuid", str(netuid),
          address("operator"), address("child") + "=50")
    call("child", "child-take", address("child"), "25")
    expected_links = [[(2**64 - 1) // 2, account("child")]]
    expected_take = 2500 * 65535 // 10000

    def scheduled_state():
        height, block = s.chain.head()
        return (height, query("Mechanisms", block)["split"],
                query("ChildKeys", block, operator=account("operator"))["active"]["children"],
                query("ChildKeys", block, operator=account("child"))["active"]["take"])

    activated = wait_for(scheduled_state, lambda state: state[1:] == (shares, expected_links, expected_take),
                         "split, child relationship and take to activate at an epoch boundary")
    require(call("child", "mechanisms")["split"] == shares
            and call("child", "children", address("operator"))["active"]["children"] == expected_links
            and call("child", "children", address("child"))["active"]["take"] == expected_take,
            "public childkey and mechanism commands disagree with finalized state")
    s.note("epochActivation", dict(height=activated[0], split=shares, childFraction=expected_links[0][0], childTake=expected_take))
    require("Active shares" in s.text("child", "subnet", "mechanisms", symbol)
            and address("child") in s.text("child", "subnet", "children", symbol, address("operator")),
            "human reports omitted the split or child")
    retired = call("cold", "retire-hotkey", stable)
    require(all(member["account"] != s.chain.account(stable) for member in query("Neurons", retired["block"])),
            "retired work key still appears in discovery")

    offered_at = text_custody("offer-custody", "--to", address("successor"))
    require(query("CustodyOffer", offered_at, role="SubnetOwner")["to"] == account("successor"),
            "human offer receipt did not point to the active handover")
    cleared_at = text_custody("cancel-custody")
    require(query("CustodyOffer", cleared_at, role="SubnetOwner") is None,
            "human cancellation receipt did not point to a cleared handover")
    s.note("textCustodyReceipts", {"offered": offered_at, "cleared": cleared_at})
    call("operator", "offer-custody", "--to", address("successor"))
    offered = call("successor", "custody-offer")
    require(offered["from"] == account("operator") and offered["to"] == account("successor"),
            "offer reports different controllers")
    require(address("successor") in s.text("operator", "subnet", "custody-offer", symbol), "custody offer hides successor")
    reject("entrant", "accept-custody", "no matching handover", "--from", address("operator"))
    call("operator", "cancel-custody")
    require(call("successor", "custody-offer") is None, "revoked custody offer is still active")
    call("operator", "offer-custody", "--to", address("successor"))
    moved = call("successor", "accept-custody", "--from", address("operator"))
    require(query("Subnet", moved["block"])["subnet"]["owner"] == account("successor")
            and query("CustodyOffer", moved["block"], role="SubnetOwner") is None, "ownership transfer did not settle")
    s.note("ownerHandover", dict(height=moved["height"], owner=address("successor"), offerCleared=True))


if __name__ == "__main__":
    run_scenario("participants", exercise)
