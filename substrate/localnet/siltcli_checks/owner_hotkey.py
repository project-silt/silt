"""Compare owner designation, unaffected participants and subnet-scoped rate limits."""
from common import run_scenario


def exercise(s):
    chain = s.chain
    assert s.report["spec"] == 36
    owner = s.cli("owner", "wallet", "create", "--unencrypted")
    candidate = s.cli("other", "wallet", "create", "--unencrypted")
    original = s.cli("owner/default", "wallet", "show")
    replacement = s.cli("other/default", "wallet", "show")
    s.cli("operator","transfer","3.2","--to",owner["address"])
    s.cli("operator","transfer","0.01","--to",candidate["address"])
    original_key = chain.account(original["address"])
    target = chain.account(replacement["address"])

    def create(max_burn):
        tx = s.cli("owner","tx","register-subnet","--max-burn",max_burn,"--yes")
        receipt = chain.query({"LastSubnetRegistration":{"owner":chain.account(owner["address"])}},tx["block"])
        return receipt["netuid"], receipt["asset"]

    def set_key(wallet, netuid, identity):
        return s.cli(wallet,"sudo","set","--netuid",str(netuid),"--name","sn_owner_hotkey",
                     "--value",identity,"--yes")

    def denied(wallet, uid, address, fragments):
        try:
            set_key(wallet, uid, address)
        except RuntimeError as error:
            assert any(s in str(error).lower() for s in fragments), error
            return str(error).splitlines()[-1]
        raise AssertionError("an unauthorized or too-early designation succeeded")

    def watch(netuid, block=None):
        return chain.query({"SubnetOwnerHotkey":{"netuid":netuid}},block)

    n, asset = create("1")
    orig = watch(n)
    assert orig["hotkey"] == original_key and orig["uid"] == 0, orig
    assert orig["last_updated"] is None and orig["rate_limit"] == 201_600, orig
    wrong = denied("other", n, replacement["address"], ["owner"])
    assert watch(n) == orig
    tx = set_key("owner",n,replacement["address"])
    before_block = chain.call("chain_getHeader", tx["block"])["parentHash"]
    prev = chain.query({"SubnetEpoch":{"asset":asset}},before_block)
    nxt = chain.query({"SubnetEpoch":{"asset":asset}},tx["block"])
    assert nxt["members"] == prev["members"]
    assert chain.query({"Subnet":{"asset":asset}},tx["block"])["subnet"]["owner"] == chain.account(owner["address"])
    after = watch(n, tx["block"])
    assert after["hotkey"] == target and after["uid"] is None and after["last_updated"] == tx["height"]
    assert after["next_allowed"] == tx["height"] + after["rate_limit"]
    holder = s.cli("other","query","subnet-owner-hotkey","--netuid",str(n))
    info = s.cli("other","sudo","get","--netuid",str(n),"--name","sn_owner_hotkey")
    assert holder["designation"] == info["designation"] == after, (holder, info, after)
    repeated = denied("owner",n,replacement["address"],["rate", "eligible", "next", "wait"])
    assert watch(n) == after
    second, second_asset = create("2")
    assert second_asset != asset and second != n
    same = set_key("owner",second,original["address"])
    state = watch(second,same["block"])
    assert state["uid"] == 0 and state["last_updated"] == same["height"]
    blocked = denied("owner",second,replacement["address"],["rate", "eligible", "next", "wait"])
    assert watch(second) == state and watch(n) == after
    s.note("designatedHotkey",dict(netuid=n,second=second,initial=orig,new=after,block=tx["block"],nonOwner=wrong,
                                   repeat=repeated,sameKeyBlock=same["block"],afterSame=state,blockedAfterSame=blocked,
                                   read=holder,ownerParameter=info["designation"]))


if __name__ == "__main__":
    run_scenario("owner-hotkey", exercise)
