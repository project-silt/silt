"""Rehearse the v24-to-v25 alpha stake storage migration on a fresh local Docker network."""

import argparse
import hashlib
import json
import os
import time
from pathlib import Path
from types import SimpleNamespace

import sdk_live_upgrade as live
from sdk_market_soak import ASSET, Market, book, paid, public
from sdk_market_soak_node import launch, stop
from sdk_upgrade_custody import VARIABLE, capture, check_reward_balances, signed_rewards, storage_pages
from sdk_wallet import Chain, local, require
from silt_cli_status import Scale

OLD = "SiltDelegation.Members"
NEW = "SiltDelegation.MemberSharesV2"
# twox_128("SiltDelegation") ++ twox_128("MemberLayoutComplete")
COMPLETE = "0x103ee8456b2bd0d2bfa2115482b2ddc4ee10d77b5496d9d18699d8e71dbc6038"
MAKERS = 16
EXIT_STORES = {"SiltSubnets.Holdings", "SiltDelegation.Pools", "SiltDelegation.TotalStaked"}
CHANGING_STORES = VARIABLE | EXIT_STORES | {OLD, NEW}


def digest(value):
    data = json.dumps(value, sort_keys=True, separators=(",", ":")).encode("ascii")
    return hashlib.sha256(data).hexdigest()


def compact_u128(reader):
    first = reader.number(1)
    mode = first & 3
    if mode != 3:
        width = 1 << mode
        value = (first | (reader.number(width - 1) << 8)) >> 2
        require(mode == 0 or value >= 1 << (8 * (width // 2) - 2), "noncanonical compact integer")
        return value
    width = 4 + first // 4
    require(width <= 16, "compact integer exceeds u128")
    value = reader.number(width)
    require(value >= max(1 << 30, 1 << (8 * (width - 1))), "noncanonical compact big integer")
    return value


def members(chain, prefixes, block):
    physical, values, sizes = {}, {}, {}
    for store in (OLD, NEW):
        prefix = prefixes[store]
        rows = {}
        total = 0
        for page in storage_pages(chain.endpoint, block, store, prefix):
            for key, data in page:
                suffix = key[len(prefix) :]
                require(suffix not in values, "logical member appears at two physical keys")
                reader = Scale(data)
                position = tuple(
                    reader.number(16) if store == OLD else compact_u128(reader) for _ in range(3)
                )
                reader.finish()
                rows[suffix] = position
                values[suffix] = position
                total += len(reader.data)
        physical[store] = rows
        sizes[store] = total
    return physical, values, sizes


class MigrationMarket(Market):
    def prepare(self, count):
        keys = super().prepare(count)
        validator = self.actors[keys[1]]
        self.batch(
            [
                (key, paid("Delegation", "Stake", asset=ASSET, validator=validator, amount=300_000 + i))
                for i, key in enumerate(keys)
                if i not in (1, 2)
            ],
            "additional-subnet-stake",
        )
        # Keep a nonzero historical withdrawal to catch field swaps and history resets.
        self.batch(
            [(keys[4], paid("Delegation", "Withdraw", asset=ASSET, validator=validator, amount=17))],
            "prior-partial-withdrawal",
        )
        return keys


def signed_exit(market, prefixes):
    b = market.chain.head()[1]
    roster = json.loads((market.home / "accounts.json").read_text())
    seal = json.loads((market.home / "before-actions.json").read_text())
    # Select a row near the end of the old iteration order. Preserve the nonces of
    # the pre-signed bid owner and the full-exit witness used after the migration.
    exclude = [roster[k] for k in ("nominator", "alphaBacker", "alphaValidator")]
    exclude.append(seal["cancelBid"]["owner"])
    layouts, _, _ = members(market.chain, prefixes, b)
    options = {
        bytes(owner).hex(): index for index, owner in enumerate(roster["makers"]) if owner not in exclude
    }
    candidates = [suffix for suffix in sorted(layouts[OLD]) if suffix[-64:] in options]
    require(
        len(candidates) >= 2 and len(layouts[NEW]) >= 1, "need both layouts with several live legacy holders"
    )
    suffix = candidates[-1]
    index = options[suffix[-64:]]
    op = paid("Delegation", "Withdraw", asset=ASSET, validator=roster["alphaValidator"], amount=None)
    tx = market.batch([(market.home / "makers" / f"{index}.key", op)], "withdraw-during-migration")[0]
    tx["memberSuffix"] = suffix
    return tx


def public_holdings(chain, positions, block):
    """Bind raw member histories to public stake and spendable balances for every holder."""
    holdings = {}
    for key, (shares, deposited, withdrawn) in positions.items():
        owner, validator = list(bytes.fromhex(key[-64:])), list(bytes.fromhex(key[-128:-64]))
        p = chain.query({"SubnetPosition": {"asset": ASSET, "holder": owner, "validator": validator}}, block)
        require(
            (int(p["shares"]), int(p["deposited"]), int(p["withdrawn"])) == (shares, deposited, withdrawn),
            "public position disagrees with raw member shares or history",
        )
        holdings[key] = (
            chain.query({"Holding": {"asset": ASSET, "account": owner}}, block)["balance"],
            p["stake"],
        )
    return holdings


def prove(chain, decoder, prefixes, activation, exit_tx, post):
    h = activation["activationHeight"]
    boundary = {row["height"]: row for row in activation["checkpoints"]}
    # One legacy row per block. An old holder's own transaction moves a second row.
    first, last = h - 1, h + MAKERS
    live.wait_height(chain.endpoint, last)
    before = None
    baseline = None
    observed = []
    changed = exit_tx["memberSuffix"]
    exit_height = exit_tx["height"]
    fee = exit_tx["fee"]
    require(h + 1 < exit_height < last, "holder must withdraw after migration starts and before it finishes")
    partial_history = False
    for n in range(first, last + 1):
        state = capture(chain, decoder, prefixes, n)
        b = state["block"]
        require(
            state["wasmSha256"] == boundary[h - 1 if n < h else h]["wasmSha256"],
            "runtime code differs from committed release",
        )
        if n in boundary:
            require(
                (b, state["stateRoot"]) == (boundary[n]["block"], boundary[n]["stateRoot"]),
                "custody checkpoint differs from finalized upgrade",
            )
        layouts, positions, sizes = members(chain, prefixes, b)
        old, compact = layouts[OLD], layouts[NEW]
        require(
            state["independentAlphaPositions"]
            == sum(key[-64:] != key[-128:-64] and pos[0] > 0 for key, pos in positions.items()),
            "aggregate independent position count disagrees with underlying holder keys",
        )
        marker = chain.call("state_getStorage", COMPLETE, b)
        expected_done = n > h and before is not None and not before["physical"][OLD]
        require(marker == ("0x" if expected_done else None), "migration completion marker at wrong height")
        require(len(positions) == MAKERS, "lost or duplicated holder keys")
        holdings = public_holdings(chain, positions, b)
        funded_book = book(chain, b)
        if n == first:
            require(
                len(old) == MAKERS and not compact and state["version"] == 24, "predecessor layout differs"
            )
            partial_history = any(t[2] > 0 for t in positions.values())
            require(partial_history, "missing prior withdrawal history")
            baseline = dict(
                positions=positions.copy(),
                holdings=holdings.copy(),
                staked=state["custody"]["subnets"]["SOAK"]["staked"],
                orders=digest(funded_book),
                unchanged={k: v for k, v in state["digests"].items() if k not in CHANGING_STORES},
            )
        else:
            require(
                state["version"] == 25 and state["parent"] == before["state"]["block"],
                "changed chain or version",
            )
            require(
                digest(funded_book) == baseline["orders"]
                and all(state["digests"][k] == v for k, v in baseline["unchanged"].items()),
                "orders, index, native bond, nominations or other custody record changed",
            )
            if n != exit_height:
                for store in EXIT_STORES:
                    require(
                        state["digests"][store] == before["state"]["digests"][store],
                        f"custody changed without a signed withdrawal in {store}",
                    )
            if n == h:
                require(before["physical"] == layouts, "predecessor moved stake before successor executed")
            else:
                previous_old = set(before["physical"][OLD])
                removed = previous_old - set(old)
                require(
                    set(old) <= previous_old and set(before["physical"][NEW]) <= set(compact),
                    "migration regressed a physical row",
                )
                expected = set(sorted(previous_old)[:1])
                if n == exit_height:
                    require(
                        changed in previous_old and changed not in expected and len(old) > 0,
                        "withdrawal must touch an unmigrated row before baseline copying reaches it",
                    )
                    expected.add(changed)
                require(
                    removed == expected,
                    "migration did not copy exactly its bounded legacy row and any touched position",
                )
            signed_fee = fee if n == exit_height else 0
            body, credits = signed_rewards(chain, state, signed_fee)
            require(
                len(body["extrinsics"]) == 1 + int(n in (h, exit_height)), "unexpected economic transaction"
            )
            if signed_fee:
                credits[changed[-64:]] = credits.get(changed[-64:], 0) - signed_fee
            check_reward_balances(before["state"]["free"], state["free"], credits)
        expected_pos = baseline["positions"].copy()
        expected_holdings = baseline["holdings"].copy()
        exited_alpha = baseline["holdings"][changed][1]
        if n >= exit_height:
            _, deposited, withdrawn = expected_pos[changed]
            expected_pos[changed] = (0, deposited, withdrawn + exited_alpha)
            liquid, stake = expected_holdings[changed]
            expected_holdings[changed] = (liquid + stake, 0)
        require(
            positions == expected_pos and holdings == expected_holdings,
            "member value, history or spendable alpha differs",
        )
        require(
            state["custody"]["subnets"]["SOAK"]["staked"]
            == baseline["staked"] - (exited_alpha if n >= exit_height else 0),
            "stake collateral differs",
        )
        observed.append(
            dict(
                height=n,
                block=b,
                stateRoot=state["stateRoot"],
                runtime=state["version"],
                legacyRows=len(old),
                compactRows=len(compact),
                legacyValueBytes=sizes[OLD],
                compactValueBytes=sizes[NEW],
                migrationComplete=expected_done,
                normalizedPositionsSha256=digest(positions),
            )
        )
        before = {"state": state, "physical": layouts}
    require(not old and len(compact) == MAKERS and expected_done, "migration incomplete")
    for name in ("fill", "cancel", "alphaExit"):
        require(
            chain.call("chain_getBlockHash", post[name]["height"]) == post[name]["block"],
            "settlement fork differs",
        )
    return {
        "checkpoints": observed,
        "ordersSha256": baseline["orders"],
        "stakeBeforeGrains": baseline["staked"],
        "escrowAfterMigration": state["custody"]["custody"],
        "inFlightWithdrawal": {
            "height": exit_height,
            "holder": changed[-64:],
            "alphaReceivedGrains": exited_alpha,
            "feeGrains": fee,
        },
        "openOrdersPerSide": state["orders"]["SOAK"],
        "preservedNonzeroWithdrawalHistory": partial_history,
        "unchangedStores": baseline["unchanged"],
    }


def restart(container, endpoint, genesis):
    live.docker("stop", "--time", "45", container)
    live.docker("start", container)
    deadline = time.monotonic() + 90
    while True:
        try:
            live.required_genesis(endpoint, genesis)
            return
        except OSError:
            if time.monotonic() >= deadline:
                raise
            time.sleep(0.5)


def run(args):
    path = args.home.resolve()
    chain_dir = path / "chain"
    path.mkdir(parents=True, mode=0o700, exist_ok=False)
    validator_started = False
    observer = None
    try:
        launch(chain_dir, args.image, args.wallet, True, successor_version=25)
        validator_started = True
        meta = json.loads((chain_dir / "connection.json").read_text())
        observer = live.start_observer(
            SimpleNamespace(
                rpc=meta["endpoint"],
                genesis=meta["genesis"],
                image=meta["image"],
                network=meta["network"],
                author=meta["container"],
                anchor=meta["anchor"],
                data=path / "pruned",
                spec=chain_dir / "chain.json",
                pruning="256",
            )
        )
        public(path / "observer.json", observer)
        market_args = SimpleNamespace(
            home=chain_dir,
            wallet=args.wallet,
            observer_db=path / "pruned",
            observer_rpc=observer["rpc"],
            accounts=MAKERS,
            per_side=4,
            equilibrium_blocks=2,
        )
        market = MigrationMarket(market_args)
        setup = market.run(market_args)
        public(path / "workload.json", setup)
        prefixes = local(str(args.decoder), "prefixes-v25")
        gate = live.enact(SimpleNamespace(rpc=meta["endpoint"], genesis=meta["genesis"], image=meta["image"]))
        public(path / "activation.json", gate)
        exit_tx = signed_exit(market, prefixes)
        public(path / "migration-withdrawal.json", exit_tx)
        h = gate["activationHeight"]
        at, block = market.chain.head()
        layouts, _, _ = members(market.chain, prefixes, block)
        require(layouts[OLD] and layouts[NEW], "restart requires a partially migrated database")
        restart(meta["container"], meta["endpoint"], meta["genesis"])
        live.wait_height(meta["endpoint"], at + 1)
        restored, _, _ = members(market.chain, prefixes, block)
        require(
            market.chain.call("chain_getBlockHash", at) == block and restored == layouts,
            "signer lost its partially migrated history after restart",
        )
        recovered = {
            "finalizedBeforeStop": at,
            "block": block,
            "legacyRows": len(layouts[OLD]),
            "compactRows": len(layouts[NEW]),
            "finalizedAfterRestart": market.chain.head()[0],
        }
        live.wait_height(meta["endpoint"], h + MAKERS + 1)
        post = Market(market_args).post()
        public(path / "post.json", post)
        live.wait_height(observer["rpc"], post["alphaExit"]["height"])
        # Restart the pruning observer using the exact same database and verify
        # both the historical transition and the latest finalized position.
        restart(observer["container"], observer["rpc"], meta["genesis"])
        live.wait_height(observer["rpc"], post["alphaExit"]["height"] + 1)
        reader = Chain(str(args.wallet), observer["rpc"], meta["genesis"])
        audit = prove(market.chain, str(args.decoder), prefixes, gate, exit_tx, post)
        from_observer = prove(reader, str(args.decoder), prefixes, gate, exit_tx, post)
        require(audit == from_observer, "observer has a different migration or custody history")
        return dict(
            scope="Local Docker; one archive validator and a restarted 256-block pruning observer; both full sync.",
            genesis=meta["genesis"],
            image=meta["image"],
            activation=gate,
            fundedOrdersPerSide=setup["ordersPerSide"],
            receiptsBeforeUpgrade=setup["finalizedTransactions"],
            custody=audit,
            signerRestartDuringMigration=recovered,
            post=post,
            identicalPeerAuditSha256=digest(audit),
        )
    finally:
        try:
            if observer:
                live.stop_observer(path / "observer.json", path / "pruned")
        finally:
            if validator_started:
                stop(chain_dir)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True)
    parser.add_argument("--wallet", required=True, type=Path)
    parser.add_argument("--decoder", required=True, type=Path)
    parser.add_argument("--home", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    os.umask(0o077)
    require(not args.output.exists() and args.output.parent.exists(), "choose a fresh output")
    result = run(args)
    public(args.output, result)
    print(
        json.dumps({k: result[k] for k in ("genesis", "fundedOrdersPerSide", "identicalPeerAuditSha256")}),
        flush=True,
    )
