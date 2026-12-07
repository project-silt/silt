"""Owner activation, UID policy and mechanism boundaries on the private SCP runtime."""


def exercise(
    cli, tx, query, rpc, rows, record, base, n, owner, hot, address, refused, wait
):
    def head():
        return rpc("chain_getFinalizedHead")

    def parent(b):
        return rpc("chain_getHeader", b)["parentHash"]

    def q(name, b):
        return query({name: base}, b)

    def key(w):
        return list(bytes.fromhex(w["account"]))

    def schedule(b):
        value = query({"SubnetStartSchedule": {"netuid": n}}, b)
        if value:
            return {
                k: value[k]
                for k in (
                    "registered_at",
                    "start_call_delay",
                    "earliest_start_block",
                    "first_emission_block",
                )
            }

    created = rows["create"]
    at_birth = schedule(created["hash"])
    assert schedule(parent(created["hash"])) is None
    assert at_birth == dict(
        registered_at=created["height"],
        start_call_delay=0,
        earliest_start_block=created["height"],
        first_emission_block=None,
    )
    start = ["sudo", "start", "--netuid", str(n)]
    refused("foreign-start", "owner/default", key(hot), start, schedule, "owner")

    def activated(h, b):
        active = schedule(b)
        assert active["first_emission_block"] == h + 1
        return dict(atRegistration=at_birth, before=schedule(parent(b)), after=active)

    tx("owner-start", "owner", start, activated)
    refused("duplicate-start", "owner", key(owner), start, schedule, "already started")

    def seats(b):
        return [
            {k: member[k] for k in ("uid", "account", "hotkey")}
            for member in q("Neurons", b)
        ]

    def roster(b):
        return dict(policy=q("RosterPolicy", b), seats=seats(b))

    def capacity(size):
        return [
            "subnet",
            "set-roster-policy",
            "PARITY",
            "--capacity",
            str(size),
            "--when-full",
            "wait",
        ]

    def change(label, who, args, snapshot):
        return tx(
            label,
            who,
            args,
            lambda h, b: dict(before=snapshot(parent(b)), after=snapshot(b)),
        )

    change("capacity-three", "owner", capacity(3), roster)
    wallets = {}
    for who in ("miner", "entrant"):
        wallets[who] = cli(who, "wallet", "create", "--unencrypted")
        tx(
            "fund-" + who,
            "funder",
            [
                "wallet",
                "transfer",
                "--dest",
                wallets[who]["address"],
                "--amount",
                "0.5",
            ],
            lambda h, b: query({"Account": {"account": key(wallets[who])}}, b)["free"],
        )

    register = ["subnet", "register", "--netuid", str(n)]
    joined = change("register-miner", "miner", register, roster)["after"]["seats"]
    assert [s["uid"] for s in joined] == [0, 1]
    stable = joined[1]["account"]

    def stake(b):
        return query(
            {"SubnetPosition": dict(base, holder=key(owner), validator=stable)}, b
        )

    staked = change(
        "stake-on-miner",
        "owner",
        ["subnet", "stake", "PARITY", address(stable), "0.001"],
        stake,
    )
    assert int(staked["after"]["shares"]) > 0 and staked["after"]["stake"] > 0
    assert (
        change("capacity-two", "owner", capacity(2), roster)["after"]["seats"] == joined
    )
    refused(
        "occupied-shrink",
        "owner",
        key(owner),
        capacity(1),
        roster,
        "occupied UID|capacity",
    )
    refused(
        "foreign-capacity", "miner", key(wallets["miner"]), capacity(3), roster, "owner"
    )
    refused(
        "full-roster",
        "entrant",
        key(wallets["entrant"]),
        register,
        roster,
        "full|capacity|vacan",
    )

    def mode(b):
        return q("SubnetEpoch", b)["config"]["mode"]

    def switched(h, b):
        effective = wait(head, lambda tip: mode(tip) == "Null", "Null mode activation")
        return dict(
            previous=mode(parent(b)),
            mode=mode(effective),
            effectiveHash=effective,
            seats=seats(effective),
        )

    tx(
        "switch-null",
        "owner",
        [
            "subnet",
            "mode",
            "--netuid",
            str(n),
            "--mode",
            "Null",
            "--tempo",
            "3",
            "--permits",
            "1",
        ],
        switched,
    )
    refused(
        "null-occupied-shrink",
        "owner",
        key(owner),
        capacity(1),
        roster,
        "occupied UID|capacity",
    )

    def backed(b):
        return dict(roster=roster(b), stake=stake(b))

    retired = change(
        "voluntary-retirement",
        "miner",
        ["subnet", "retire-hotkey", "PARITY", address(stable)],
        backed,
    )
    assert retired["after"]["roster"]["seats"] == joined[:1]

    def preserved(value):
        assert value["stake"] >= staked["after"]["stake"] and all(
            value[k] == staked["after"][k] for k in ("shares", "deposited", "withdrawn")
        )

    preserved(retired["after"]["stake"])
    reduced = change("vacant-shrink", "owner", capacity(1), backed)
    assert reduced["after"]["roster"]["policy"]["capacity"] == 1
    preserved(reduced["after"]["stake"])
    refused("zero-capacity", "owner", key(owner), capacity(0), roster, "ceiling")

    def mechanisms(b):
        return q("Mechanisms", b)

    def split(label, amounts):
        args = ["subnet", "set-mechanisms", "PARITY", ",".join(amounts)]
        count = len(amounts)

        def capture(h, b):
            end = wait(
                head,
                lambda tip: (
                    len(mechanisms(tip)["split"]) == count
                    and mechanisms(tip)["pending"] is None
                ),
                "mechanism activation",
            )
            effective = mechanisms(end)
            assert sum(effective["split"]) == 65535
            return dict(
                before=mechanisms(parent(b)),
                included=mechanisms(b),
                effective=effective,
                effectiveHash=end,
                uidLimits=query({"UidLimits": base}, end),
                roster=roster(end),
            )

        return tx(label, "owner", args, capture)

    split("eight-mechanisms", ["12.5"] * 8)
    refused(
        "nine-mechanisms",
        "owner",
        key(owner),
        ["subnet", "set-mechanisms", "PARITY", "12,11,11,11,11,11,11,11,11"],
        mechanisms,
        "one to eight",
    )
    refused(
        "foreign-mechanisms",
        "miner",
        key(wallets["miner"]),
        ["subnet", "set-mechanisms", "PARITY", "60,40"],
        mechanisms,
        "owner",
    )

    def last_lane(b):
        return query({"MechanismTerms": dict(base, mechanism=7)}, b)

    evidence = wait(
        head, lambda tip: last_lane(tip) is not None, "eighth mechanism settlement"
    )
    rows["eighth-lane-settled"] = dict(
        hash=evidence,
        height=int(rpc("chain_getHeader", evidence)["number"], 16),
        through=last_lane(evidence)["through"],
    )
    record()
    final = split("retire-seven-mechanisms", ["100"])
    assert last_lane(final["effectiveHash"]) is None
    refused(
        "retired-lane-grade",
        "owner/default",
        key(hot),
        ["subnet", "weights", "PARITY", "0=1", "--mechanism", "7"],
        last_lane,
        "mechanism|lane",
    )
