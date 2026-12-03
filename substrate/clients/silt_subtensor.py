"""Subnet operations on Silt with Bittensor UID, wallet and axon conventions."""

import ipaddress
import math
import operator
from dataclasses import dataclass
from numbers import Integral
from pathlib import Path

from sdk_wallet import PQ_SPEC_NAME, Chain, check_targets, local, normalize_hash, require, supports_runtime, supports_sdk, uid_limits


def resolve(chain, ref, block):
    require(not isinstance(ref, bool), "expected a numeric subnet ID or a ticker")
    if isinstance(ref, str) and ref.isascii() and ref.isdigit():
        ref = int(ref)
    if isinstance(ref, Integral) and not isinstance(ref, bool):
        ref = int(ref)
        require(0 < ref < 2**64, "netuid must be a positive u64")
        asset = chain.query({"SubnetSymbol": {"netuid": ref}}, block)
        require(asset is not None, "unknown subnet netuid")
        return asset, ref
    asset = list(ref.encode("ascii")) if isinstance(ref, str) else list(ref)
    return asset, chain.query({"Netuid": {"asset": asset}}, block)


def stake_accounts(chain, block, coldkey, hotkey):
    require(all(isinstance(address, str) and address.startswith("5") for address in (coldkey, hotkey)),
            "expected prefix-42 SS58 custody and work addresses")
    runtime = chain.call("state_getRuntimeVersion", block)
    prefix = "" if runtime["specName"] == PQ_SPEC_NAME else "bittensor:"
    return dict(holder=chain.account(prefix + coldkey), validator=chain.account(prefix + hotkey))


def mechanism_state(chain, asset, block, mechid=0, spec_version=None):
    require(type(mechid) is int and 0 <= mechid < 8, "invalid grading mechanism")
    if mechid == 0:
        return chain.query({"SubnetEpoch":{"asset":asset}},block)
    if spec_version is None:
        spec_version = chain.call("state_getRuntimeVersion", block)["specVersion"]
    require(supports_sdk(spec_version,18), "secondary mechanisms require SDK v18")
    epoch=chain.query({"MechanismEpoch":{"asset":asset,"mechanism":mechid}},block)
    require(epoch is not None,"this mechanism is not active on the subnet")
    return epoch


def mechanism_split(chain, asset, block, spec_version):
    if spec_version < 18 or asset is None:
        return 1, None
    split = chain.query({"Mechanisms": {"asset": asset}}, block)["split"]
    if len(split) == 1:
        return 1, None  # Single-mechanism subnets have no explicit split on chain.
    total = sum(split)
    return len(split), [round(weight / total * 100) for weight in split]


def subnet_graph(chain, ref, height, block, *, include_metrics=False, mechid=0):
    asset, netuid = resolve(chain, ref, block)
    base = {"asset": asset}
    version = chain.call("state_getRuntimeVersion", block)
    epoch = mechanism_state(chain, asset, block, mechid, version["specVersion"])
    require(epoch is not None, "subnet has no active epoch mechanism")
    directory = chain.query({"Neurons": base}, block)
    require(directory is not None, "subnet directory unavailable")
    last = epoch["last"]
    require(supports_runtime(version, 16),
            "unsupported Silt runtime for metagraph reads")
    limits = uid_limits(chain, asset, block, version["specVersion"])["current"]
    count, emissions = mechanism_split(chain, asset, block, version["specVersion"])
    per_mechanism = count > 1 or mechid != 0
    metrics = None
    if include_metrics and not per_mechanism:
        # blake2b-64("SiltApi"). Read the capability at the same historical hash.
        apis = version["apis"]
        if any(name == "0x72e46ebc44a855fe" and version >= 3 for name, version in apis):
            values = chain.query({"NeuronMetrics": base}, block)
            require(values is not None, "epoch metagraph metrics unavailable")
            metrics = dict(values)
    effective = chain.query({"ScoringStake":base},block) if version["specVersion"] >= 18 else None
    terms = chain.query({"MechanismTerms":dict(base,mechanism=mechid)},block) if per_mechanism else None
    if per_mechanism:
        last = terms
        if include_metrics and terms is not None:
            metrics = dict(enumerate(terms["metrics"]))
    payouts = (
        {bytes(account): (miner, dividend) for account, miner, dividend in last["payouts"]} if last else {}
    )
    addresses = {}
    if len(directory) > 32:
        # A large linked roster can expose four different IDs per participant.
        # Encode the distinct accounts in one native wallet process for the whole snapshot.
        accounts = sorted({bytes(item[field]) for item in directory
                           for field in ("account", "hotkey", "coldkey", "hot_public", "cold_public")
                           if item.get(field)})
        values = local(chain.wallet, "encode-addresses", data=[list(account) for account in accounts])
        require(len(values) == len(accounts), "incomplete subnet address directory")
        addresses = {key.hex(): addr for key, addr in zip(accounts, values)}

    def address(account):
        key = bytes(account).hex()
        if key not in addresses:
            addresses[key] = local(chain.wallet, "decode-address", key)["address"]
        return addresses[key]

    rows = []
    for item in directory:
        uid = item["uid"]
        member = epoch["members"][uid]
        require(member and member["account"] == item["account"], "metagraph UID differs from epoch member")
        key = item["account"]
        hot = address(item.get("hot_public") or item.get("hotkey") or key)
        cold_account = item.get("coldkey") or key
        cold = address(item.get("cold_public") or cold_account)
        axon = None
        if item["axon"]:
            advertised, endpoint = item["axon"]
            packed = bytes(endpoint["ip"])
            ip = str(ipaddress.ip_address(packed[-4:] if endpoint["ip_type"] == 4 else packed))
            axon = dict(
                ip=ip,
                port=endpoint["port"],
                ip_type=endpoint["ip_type"],
                version=endpoint["version"],
                protocol=endpoint["protocol"],
                block=advertised,
            )
        mined, gross = (
            payouts.get(bytes(key), (0, 0)) if last and member["registered"] < last["through"] else (0, 0)
        )
        has_terms = bool(terms and member["registered"] < terms["through"])
        scores = item["scores"] if not per_mechanism else (terms["scores"][uid] if has_terms else (0, 0))
        rows.append(
            dict(
                uid=uid,
                hotkey=hot,
                coldkey=cold,
                hotkey_type="Bittensor sr25519" if item.get("hot_public") else "Silt account",
                coldkey_type="Bittensor sr25519" if item.get("cold_public") else "Silt account",
                staking_address=address(key),
                custody_address=address(cold_account),
                axon=axon,
                stake_grains=effective[uid] if effective is not None else item["stake"],
                own_pool_grains=item["stake"],
                validator_permit=member["permitted"],
                last_update=member["updated"],
                active=member["updated"] + epoch["config"]["activity_cutoff"] >= height,
                registered=member["registered"],
                weights=member["weights"],
                bonds=member["bonds"],
                scores=scores,
                consensus=epoch["consensus"][uid] if uid < len(epoch["consensus"]) else 0,
                miner_grains=mined,
                dividend_grains=gross,
            )
        )
        if include_metrics:
            if per_mechanism and not has_terms:
                rows[-1]["display"] = dict(incentive=0, dividends=0, validator_trust=0, emission=0)
            elif metrics is not None:
                require(uid in metrics, "metagraph metrics missing registered UID")
                rows[-1]["display"] = metrics[uid]
            else:
                rows[-1]["display"] = None
    return dict(
        netuid=netuid,
        symbol=bytes(asset).decode("ascii"),
        block=height,
        hash=block,
        config=epoch["config"],
        size=len(epoch["members"]),
        limits=limits,
        mechanism_count=count,
        emissions_split=emissions,
        through=epoch["through"],
        neurons=rows,
    )


def endpoint_data(ip, port, version, protocol=4):
    addr = ipaddress.ip_address(ip)
    require(
        0 < port <= 65535 and 0 <= version < 2**32 and 0 <= protocol <= 255,
        "invalid axon port, version or protocol",
    )
    return dict(
        ip_type=addr.version,
        ip=list(addr.packed.rjust(16, b"\0")),
        port=port,
        version=version,
        protocol=protocol,
    )


def emitted_weights(uids, weights):
    # Mirror bittensor.utils.weight_utils.convert_weights_and_uids_for_emit,
    # including Python's ties-to-even rounding and omission of zero entries.
    ids, scores = [operator.index(i) for i in uids], [float(w) for w in weights]
    require(
        len(ids) == len(scores) <= 65535 and len(set(ids)) == len(ids),
        "expected distinct paired UIDs and weights",
    )
    require(
        all(0 <= i <= 65535 for i in ids) and all(math.isfinite(w) and w >= 0 for w in scores),
        "invalid UID or nonfinite/negative weight",
    )
    maximum = max(scores, default=0)
    if maximum == 0:
        return []
    row = [(uid, round(w / maximum * 65535)) for uid, w in zip(ids, scores)]
    return [(uid, w) for uid, w in row if w]


@dataclass
class Result:
    success: bool
    message: str
    receipt: dict = None

    def __iter__(self):
        return iter((self.success, self.message))

    def __bool__(self):
        return self.success


class Metagraph:
    """A finalized NumPy metagraph, indexed by the on-chain UID.

    Iterate over uids to skip released slots. S, AS and total_stake are alpha
    backing; TS is zero because chain nominations give no subnet voting power.
    E is the last epoch's per-UID emission indicator in alpha. Yuma weights
    the combined miner and validator scores by the participant budget; Null
    reports the actual gross payout. payout_grains always records the actual
    miner payment plus gross dividends, before distribution to backers.
    Historical epochs with no stored display terms have NaN for E, I, D and Tv.
    W and burn_weights together describe the whole submitted vote. B contains
    the chain's u16 bond values. Read these matrices with lite=False.
    """

    def __init__(self, subtensor, netuid, lite=True, block=None, mechid=0):
        self.mechid = mechid
        self.subtensor, self.netuid, self.lite = subtensor, netuid, lite
        self.sync(block=block)

    def sync(self, block=None, lite=None, subtensor=None):
        import numpy as np
        from bittensor.core import settings
        from bittensor.core.chain_data import AxonInfo

        if subtensor is not None:
            self.subtensor = subtensor
        if lite is not None:
            self.lite = lite
        height, h = self.subtensor._snapshot(block)
        g = subnet_graph(self.subtensor.chain, self.netuid, height, h, include_metrics=True, mechid=self.mechid)
        n = g["size"]
        self.netuid, self.block, self.n = g["netuid"], np.asarray(height), np.asarray(n)
        self.uid_limits = g["limits"]
        self.mechanism_count = g["mechanism_count"]
        self.emissions_split = g["emissions_split"]
        self.network, self.symbol = self.subtensor.network, g["symbol"]
        self.version = np.array([settings.version_as_int], dtype=np.int64)
        self.tempo, self.last_step = g["config"]["tempo"], g["through"]
        self.blocks_since_last_step = height - self.last_step
        self.uids = np.array([r["uid"] for r in g["neurons"]], dtype=np.int64)
        self.num_uids = len(self.uids)
        self.hotkeys, self.coldkeys, self.axons = [""] * n, [""] * n, [None] * n
        self.validator_permit, self.active = np.zeros(n, dtype=bool), np.zeros(n, dtype=np.int64)
        self.last_update = np.zeros(n, dtype=np.int64)
        self.block_at_registration = np.zeros(n, dtype=np.int64)
        self.S, self.C, self.I, self.D, self.E, self.Tv = (np.zeros(n, dtype=np.float32) for _ in range(6))
        self.stake = self.total_stake = self.alpha_stake = self.AS = self.S
        self.tao_stake = self.TS = np.zeros(n, dtype=np.float32)
        self.consensus, self.incentive, self.dividends, self.emission = self.C, self.I, self.D, self.E
        self.validator_trust = self.Tv
        self.payout_grains = np.zeros(n, dtype=np.int64)
        self.W = self.B = self.burn_weights = None
        if not self.lite:
            self.W, self.B = (np.zeros((n, n), dtype=np.float32) for _ in range(2))
            self.burn_weights = np.zeros(n, dtype=np.float32)
        self.weights, self.bonds = self.W, self.B
        for r in g["neurons"]:
            u = r["uid"]
            self.hotkeys[u], self.coldkeys[u] = r["hotkey"], r["coldkey"]
            ep = r["axon"] or dict(ip="0.0.0.0", port=0, ip_type=4, version=0, protocol=4)
            self.axons[u] = AxonInfo(
                hotkey=r["hotkey"], coldkey=r["coldkey"], **{k: v for k, v in ep.items() if k != "block"}
            )
            self.S[u] = r["stake_grains"] / 1e9
            self.C[u] = r["consensus"] / 65535
            self.payout_grains[u] = r["miner_grains"] + r["dividend_grains"]
            display = r["display"]
            if display is None:
                self.I[u] = self.D[u] = self.Tv[u] = self.E[u] = np.nan
            else:
                self.I[u] = display["incentive"] / 65535
                self.D[u] = display["dividends"] / 65535
                self.Tv[u] = display["validator_trust"] / 65535
                self.E[u] = display["emission"] / 1e9
            self.block_at_registration[u] = r["registered"]
            self.last_update[u], self.active[u], self.validator_permit[u] = (
                r["last_update"],
                r["active"],
                r["validator_permit"],
            )
            if not self.lite:
                total = sum(w for _, w in r["weights"])
                for dest, w in r["weights"]:
                    if dest == 65535:
                        self.burn_weights[u] = w
                    else:
                        self.W[u, dest] = w
                if total:
                    self.W[u] /= np.float32(total)
                    self.burn_weights[u] /= np.float32(total)
                self.B[u, : len(r["bonds"])] = r["bonds"]
        return self

    @property
    def addresses(self):
        return [axon.ip_str() if axon is not None else "" for axon in self.axons]

    def metadata(self):
        from bittensor.core import settings

        return dict(
            netuid=self.netuid,
            n=self.n.item(),
            block=self.block.item(),
            network=self.network,
            version=settings.__version__,
        )

    def prepare_weights(self, uids, weights, *, on_empty="uniform"):
        """Normalize scored targets for this snapshot. Call set_weights separately.

        A zero-input row follows the SDK's uniform fallback across enrolled UIDs.
        Use on_empty="clear" for an empty vote. If every positive UID is vacant,
        return an empty row. Check recorded hotkeys when grading across UID reuse.
        The burn UID 65535 appears only if explicitly given positive weight.
        """
        import numpy as np

        require(on_empty in ("uniform", "clear"), "on_empty must be uniform or clear")
        ids, values = [operator.index(i) for i in uids], [float(w) for w in weights]
        require(
            len(ids) == len(values) and len(set(ids)) == len(ids), "expected distinct paired UIDs and weights"
        )
        require(all(i == 65535 or 0 <= i < self.n for i in ids), "unknown weight target outside this roster")
        require(all(math.isfinite(w) and w >= 0 for w in values), "invalid nonfinite or negative weight")
        enrolled = set(self.uids.tolist())
        row = [(i, w) for i, w in zip(ids, values) if w > 0 and (i in enrolled or i == 65535)]
        if not row and not any(values) and on_empty == "uniform":
            row = [(i, 1.0) for i in self.uids]
        check_targets([i for i, _ in row], self.uid_limits)
        ids = np.array([i for i, _ in row], dtype=np.int64)
        largest = max((w for _, w in row), default=1.0)
        scores = np.array([w / largest for _, w in row], dtype=np.float32)
        if scores.size:
            scores /= scores.sum()
        return ids, scores


class SiltSubtensor:
    """Silt transport for Bittensor workers. Supply the operator's expected genesis."""

    def __init__(self, endpoint, genesis, wallet_bin="silt-wallet", timeout=180):
        self.chain = Chain(wallet_bin, endpoint, genesis, timeout)
        self.chain_endpoint = endpoint
        self.network = "silt"

    def _snapshot(self, block=None):
        height, h = self.chain.head()
        if block is not None:
            require(
                isinstance(block, Integral) and not isinstance(block, bool) and 0 <= block <= height,
                "block must be a finalized height",
            )
            block = int(block)
            height, h = block, normalize_hash(self.chain.call("chain_getBlockHash", block))
        v = self.chain.call("state_getRuntimeVersion", h)
        require(
            supports_runtime(v, 16),
            "subnet compatibility requires Silt SDK v16",
        )
        self._last_snapshot = (height, h)
        return height, h

    def uid_limits(self, netuid=None, block=None):
        """Read the global capacities and the active subnet limits at one finalized block."""
        _, h = self._snapshot(block)
        asset = resolve(self.chain, netuid, h)[0] if netuid is not None else None
        version = self.chain.call("state_getRuntimeVersion", h)["specVersion"]
        return uid_limits(self.chain, asset, h, version)

    def get_current_block(self):
        return self.chain.head()[0]

    @property
    def block(self):
        return self.get_current_block()

    def get_block_hash(self, block=None):
        return self._snapshot(block)[1]

    def _epoch_state(self, netuid, block):
        height, h = self._snapshot(block)
        asset = self._symbol(netuid, h)
        state = self.chain.query({"SubnetEpoch": {"asset": asset}}, h) if asset is not None else None
        return height, state

    def subnet_exists(self, netuid, block=None):
        _, h = self._snapshot(block)
        return self._symbol(netuid, h) is not None

    def _symbol(self, netuid, h):
        require(
            isinstance(netuid, Integral) and not isinstance(netuid, bool) and 0 <= netuid < 2**64,
            "expected a numeric subnet ID",
        )
        return self.chain.query({"SubnetSymbol": {"netuid": int(netuid)}}, h)

    def get_subnet_validator_permits(self, netuid, block=None):
        _, state = self._epoch_state(netuid, block)
        return [bool(row and row["permitted"]) for row in state["members"]] if state else None

    def tempo(self, netuid, block=None):
        _, state = self._epoch_state(netuid, block)
        return state["config"]["tempo"] if state else None

    def blocks_since_last_step(self, netuid, block=None):
        height, state = self._epoch_state(netuid, block)
        return height - state["through"] if state else None

    def grade_policy(self, netuid, block=None, block_hash=None, reuse_block=False):
        _, h = self._read_snapshot(block, block_hash, reuse_block)
        asset = self._symbol(netuid, h)
        if asset is None:
            return None
        if self.chain.call("state_getRuntimeVersion", h)["specVersion"] >= 18:
            return self.chain.query({"GradePolicy": {"asset": asset}}, h)
        epoch = self.chain.query({"SubnetEpoch": {"asset": asset}}, h)
        return ({"active": {"min_allowed_weights": 0, "max_weights_limit": 65535, "weights_rate_limit": 0},
                 "pending": None} if epoch is not None else None)

    def min_allowed_weights(self, netuid, block=None, block_hash=None, reuse_block=False):
        policy = self.grade_policy(netuid, block, block_hash, reuse_block)
        return policy["active"]["min_allowed_weights"] if policy else None

    def max_weight_limit(self, netuid, block=None, block_hash=None, reuse_block=False):
        policy = self.grade_policy(netuid, block, block_hash, reuse_block)
        return policy["active"]["max_weights_limit"] / 65535 if policy else None

    def weights_rate_limit(self, netuid, block=None, block_hash=None, reuse_block=False):
        policy = self.grade_policy(netuid, block, block_hash, reuse_block)
        return policy["active"]["weights_rate_limit"] if policy else None

    def commit_reveal_enabled(self, netuid, block=None, block_hash=None, reuse_block=False):
        _, at = self._read_snapshot(block, block_hash, reuse_block)
        asset = self._symbol(netuid, at)
        if asset is None:
            return False
        policy = self.chain.query({"WeightCommitments":{"asset":asset, "validator":[0]*32}}, at)["policy"]
        return bool(policy["period"])

    def metagraph(self, netuid, *args, lite=None, block=None, mechid=None):
        # 9.x takes (netuid, lite, block, mechid); 10.x takes (netuid, mechid, lite, block).
        options = {"lite": lite, "block": block, "mechid": mechid}
        names = (
            ("lite", "block", "mechid") if args and isinstance(args[0], bool) else ("mechid", "lite", "block")
        )
        if len(args) > len(names):
            raise TypeError("too many positional metagraph arguments")
        for name, value in zip(names, args):
            if options[name] is not None:
                raise TypeError(f"multiple values for {name}")
            options[name] = value
        mechid = 0 if options["mechid"] is None else options["mechid"]
        require(type(mechid) is int and 0 <= mechid < 8, "invalid grading mechanism")
        lite = options["lite"] if options["lite"] is not None else True
        return Metagraph(self, netuid, lite, options["block"], mechid) if mechid else Metagraph(self, netuid, lite, options["block"])

    def get_uid_for_hotkey_on_subnet(self, hotkey_ss58, netuid, block=None):
        height, h = self._snapshot(block)
        graph = subnet_graph(self.chain, netuid, height, h)
        return next((r["uid"] for r in graph["neurons"] if r["hotkey"] == hotkey_ss58), None)

    def get_all_subnets_netuid(self, block=None):
        _, h = self._snapshot(block)
        ids, after = [], None
        while True:
            page = self.chain.query({"Subnets": {"after": after, "limit": 32}}, h)
            for a in page["ids"]:
                netuid = self.chain.query({"Netuid": {"asset": a}}, h)
                if netuid is not None:
                    ids.append(netuid)
            after = page["next_after"]
            if after is None:
                return sorted(ids)

    get_subnets = get_all_subnets_netuid

    def get_total_subnets(self, block=None):
        return len(self.get_subnets(block))

    def subnetwork_n(self, netuid, block=None):
        _, h = self._snapshot(block)
        asset, _ = resolve(self.chain, netuid, h)
        epoch = self.chain.query({"SubnetEpoch": {"asset": asset}}, h)
        return sum(row is not None for row in epoch["members"]) if epoch else 0

    def weights(self, netuid, block=None, mechid=0):
        _, h = self._snapshot(block)
        asset, _ = resolve(self.chain, netuid, h)
        epoch = mechanism_state(self.chain,asset,h,mechid)
        return (
            [(uid, [tuple(w) for w in row["weights"]]) for uid, row in enumerate(epoch["members"]) if row]
            if epoch
            else []
        )

    def bonds(self, netuid, block=None, mechid=0):
        _, h = self._snapshot(block)
        asset, _ = resolve(self.chain, netuid, h)
        epoch = mechanism_state(self.chain,asset,h,mechid)
        return (
            [
                (uid, [(i, w) for i, w in enumerate(row["bonds"]) if w])
                for uid, row in enumerate(epoch["members"])
                if row
            ]
            if epoch
            else []
        )

    def get_stake(self, coldkey_ss58, hotkey_ss58, netuid, block=None):
        """Return a Bittensor Balance for the custody and validator addresses in this runtime."""
        from bittensor.utils.balance import Balance

        _, h = self._snapshot(block)
        asset, number = resolve(self.chain, netuid, h)
        position = self.chain.query(
            {
                "SubnetPosition": dict(
                    asset=asset,
                    **stake_accounts(self.chain, h, coldkey_ss58, hotkey_ss58),
                )
            },
            h,
        )
        return Balance.from_rao(position["stake"], netuid=number)

    def is_hotkey_registered(self, hotkey_ss58, netuid=None, block=None):
        if netuid is not None:
            return self.get_uid_for_hotkey_on_subnet(hotkey_ss58, netuid, block) is not None
        height, h = self._snapshot(block)
        for number in self.get_all_subnets_netuid(height):
            asset, _ = resolve(self.chain, number, h)
            if self.chain.query({"SubnetEpoch": {"asset": asset}}, h) is not None:
                if self.get_uid_for_hotkey_on_subnet(hotkey_ss58, number, height) is not None:
                    return True
        return False

    def is_hotkey_registered_on_subnet(self, hotkey_ss58, netuid, block=None):
        return self.get_uid_for_hotkey_on_subnet(hotkey_ss58, netuid, block) is not None

    def is_hotkey_registered_any(self, hotkey_ss58, block=None):
        return self.is_hotkey_registered(hotkey_ss58, block=block)

    def _read_snapshot(self, block, block_hash, reuse_block):
        require(sum((block is not None, block_hash is not None, bool(reuse_block))) <= 1,
                "choose one block, block_hash or reuse_block")
        if block_hash is not None:
            wanted = normalize_hash(block_hash)
            header = self.chain.call("chain_getHeader", wanted)
            require(header is not None, "unknown block hash")
            height, at = self._snapshot(int(header["number"], 16))
            require(normalize_hash(at) == wanted, "block is outside the finalized chain")
            return height, at
        if reuse_block and getattr(self, "_last_snapshot", None):
            return self._last_snapshot
        return self._snapshot(block)

    def _mechanism_split(self, netuid, block, block_hash, reuse_block):
        _, at = self._read_snapshot(block, block_hash, reuse_block)
        version = self.chain.call("state_getRuntimeVersion", at)["specVersion"]
        asset = None
        if version >= 18:
            if isinstance(netuid, Integral):
                asset = self._symbol(netuid, at)
            else:
                asset, number = resolve(self.chain, netuid, at)
                if number is None:
                    asset = None
        return mechanism_split(self.chain, asset, at, version)

    def get_mechanism_count(self, netuid, block=None, block_hash=None, reuse_block=False):
        return self._mechanism_split(netuid, block, block_hash, reuse_block)[0]

    def get_mechanism_emission_split(self, netuid, block=None, block_hash=None, reuse_block=False):
        """Whole percentages for each active mechanism, or None for the implicit default."""
        return self._mechanism_split(netuid, block, block_hash, reuse_block)[1]

    def get_children(self, hotkey_ss58=None, netuid=None, block=None, block_hash=None, reuse_block=False, *, hotkey=None):
        from silt_childkeys import family
        try:
            require(hotkey_ss58 is None or hotkey is None, "provide one parent hotkey")
            _, at = self._read_snapshot(block, block_hash, reuse_block)
            links, _ = family(self, hotkey_ss58 or hotkey, netuid, at, False)
            return True, links, ""
        except Exception as error:
            return False, [], str(error)

    def get_children_pending(self, hotkey_ss58=None, netuid=None, block=None, block_hash=None, reuse_block=False, *, hotkey=None):
        from silt_childkeys import family
        require(hotkey_ss58 is None or hotkey is None, "provide one parent hotkey")
        _, at = self._read_snapshot(block, block_hash, reuse_block)
        return family(self, hotkey_ss58 or hotkey, netuid, at, True)

    def set_children(self, wallet, netuid=None, hotkey_ss58=None, children=None,
                     wait_for_inclusion=True, wait_for_finalization=True, raise_error=False,
                     period=None, *, hotkey=None, mev_protection=False, wait_for_revealed_execution=True, fee="Native"):
        """Authorize proportions from this operator's coldkey; they take effect at settlement."""
        from silt_childkeys import ChildDirectory
        try:
            # 9.x and the async 10.x API put the hotkey before the netuid.
            if isinstance(netuid, str) and isinstance(hotkey_ss58, Integral):
                netuid, hotkey_ss58 = hotkey_ss58, netuid
            require(hotkey_ss58 is None or hotkey is None, "provide one parent hotkey")
            require(not mev_protection and period is None, "Silt childkey transactions support direct signing with the normal Silt nonce")
            _, at = self._snapshot()
            require(self.chain.call("state_getRuntimeVersion", at)["specVersion"] >= 18, "childkeys require SDK v18")
            asset, _ = resolve(self.chain, netuid, at)
            directory = ChildDirectory(self.chain, asset, at)
            parent = directory.resolve(hotkey_ss58 or hotkey)
            require(parent is not None, "parent hotkey is not registered")
            fields = dict(operator=list(parent), children=directory.encode(parent, children))
            receipt = self._epoch(wallet, netuid, "SetChildren", fields, cold=True, fee=fee,
                                  inclusion=wait_for_inclusion, final=wait_for_finalization)
            return Result(True, "Childkeys scheduled" if receipt.get("finalized") else "Childkeys submitted", receipt)
        except Exception as error:
            if raise_error:
                raise
            return Result(False, str(error))

    def roster_policy(self, netuid, block=None):
        _, h = self._snapshot(block)
        asset, _ = resolve(self.chain, netuid, h)
        version = self.chain.call("state_getRuntimeVersion", h)["specVersion"]
        if version < 18:
            return {"capacity": None, "replacement": None}
        return self.chain.query({"RosterPolicy": {"asset": asset}}, h)

    def register(self, wallet, netuid, *, fee="Native", max_admission=0, proof_nonce=None, custody_address=None):
        """Register a node on an epoch subnet after satisfying its admission policy."""
        height, h = self._snapshot()
        runtime = self.chain.call("state_getRuntimeVersion", h)
        version = runtime["specVersion"]
        key_file = isinstance(wallet, (str, Path))
        require(key_file or runtime["specName"] != PQ_SPEC_NAME, "Silt requires an ML-DSA-65 work key file")
        require(custody_address is None or key_file, "use a Silt work key file to accept a custody invitation")
        require(type(max_admission) is int and 0 <= max_admission < 2**64
                and (proof_nonce is None or type(proof_nonce) is int and 0 <= proof_nonce < 2**64),
                "invalid maximum admission fee or proof nonce")
        require(version >= 18 or (max_admission == 0 and proof_nonce is None), "atomic admission requires SDK v18")

        def enroll(coldkey=None):
            if version >= 18:
                asset, _ = resolve(self.chain, netuid, h)
                policy_version = self.chain.query({"Subnet": {"asset": asset}}, h)["subnet"]["version"]
                fields = dict(version=policy_version, proof_nonce=proof_nonce, coldkey=coldkey,
                              max_admission=max_admission)
                return self._call(wallet, netuid, "Subnet", "RegisterUid", fields, cold=False, fee=fee)
            if coldkey is None:
                return self._epoch(wallet, netuid, "Enroll", {}, fee=fee)
            return self._epoch(wallet, netuid, "AcceptHotkey", {"coldkey": coldkey}, fee=fee)

        if key_file:
            custody = self.chain.account(custody_address) if custody_address is not None else None
            return Result(True, "UID registered", enroll(custody))
        hot, cold = wallet.hotkey.ss58_address, wallet.coldkeypub.ss58_address
        graph = subnet_graph(self.chain, netuid, height, h)
        existing = next((r for r in graph["neurons"] if r["hotkey"] == hot), None)
        if existing:
            require(existing["coldkey"] == cold, "this hotkey already belongs to another custody key")
            return Result(True, f"Already registered as UID {existing['uid']}")
        if hot == cold:
            record = enroll()
        else:
            self._epoch(
                wallet,
                netuid,
                "PrepareHotkey",
                {"hotkey": self.chain.account("bittensor:" + hot), "operator": None},
                cold=True,
                fee=fee,
            )
            record = enroll(self.chain.account("bittensor:" + cold))
        return Result(True, "UID registered", record)

    def _epoch(self, wallet, ref, name, fields, *, cold=False, fee="Native", inclusion=True, final=True):
        return self._call(
            wallet, ref, "Epoch", name, fields, cold=cold, fee=fee, inclusion=inclusion, final=final
        )

    def _call(self, wallet, ref, family, name, fields, *, cold, fee, inclusion=True, final=True):
        height, h = self._snapshot()
        asset, _ = resolve(self.chain, ref, h)
        field = "id" if family == "Subnet" else "asset"
        action = {"Paid": {"fee": fee, "call": {family: {name: {field: asset, **fields}}}}}
        if isinstance(wallet, (str, Path)):
            key = wallet
        else:
            runtime = self.chain.call("state_getRuntimeVersion", h)
            require(runtime["specName"] != PQ_SPEC_NAME, "Silt requires an ML-DSA-65 key file for subnet transactions")
            from silt_bittensor_wallet import BittensorSigner

            key = BittensorSigner.from_pair(wallet.coldkey if cold else wallet.hotkey)
        preview = self.chain.prepare(key, action, snapshot=(height, h))
        return self.chain.send_prepared(
            key, action, preview, finalized=final, wait_for_receipt=inclusion or final
        )

    def stake_alpha(self, wallet, netuid, validator, grains, *, fee="Native"):
        require(type(grains) is int and 0 < grains < 2**64, "specify positive alpha grains")
        return self._call(
            wallet,
            netuid,
            "Delegation",
            "Stake",
            dict(validator=self.chain.account(validator), amount=grains),
            cold=True,
            fee=fee,
        )

    def unstake_alpha(self, wallet, netuid, validator, grains=None, *, fee="Native"):
        require(
            grains is None or type(grains) is int and 0 < grains < 2**64,
            "specify positive alpha grains or a full exit",
        )
        return self._call(
            wallet,
            netuid,
            "Delegation",
            "Withdraw",
            dict(validator=self.chain.account(validator), amount=grains),
            cold=True,
            fee=fee,
        )

    def set_weights(
        self,
        wallet,
        netuid,
        uids,
        weights,
        version_key=0,
        wait_for_inclusion=True,
        wait_for_finalization=True,
        *,
        mechid=0,
        fee="Native",
    ):
        require(
            type(mechid) is int and 0 <= mechid < 8
            and isinstance(version_key, Integral)
            and not isinstance(version_key, bool)
            and 0 <= version_key < 2**64,
            "invalid mechanism or version key",
        )
        height, block = self._snapshot()
        version = self.chain.call("state_getRuntimeVersion", block)["specVersion"]
        row = emitted_weights(uids, weights)
        if version >= 18:
            asset, _ = resolve(self.chain, netuid, block)
            policy = self.chain.query({"WeightCommitments":{"asset":asset,"validator":[0]*32}},block)["policy"]
            if policy["period"]:
                return self._send_timelocked(wallet, netuid, asset, row, version_key, mechid, fee,
                                             wait_for_inclusion, wait_for_finalization, height, block, policy)
        fields = {"weights": row}
        if mechid:
            require(supports_sdk(version,18),"secondary mechanisms require SDK v18")
            fields["mechanism"]=mechid
        if version_key or mechid:
            fields["version_key"] = int(version_key)
        receipt = self._epoch(
            wallet,
            netuid,
            "SetMechanismWeights" if mechid else ("SetWeightsVersioned" if version_key else "SetWeights"),
            fields,
            fee=fee,
            inclusion=wait_for_inclusion,
            final=wait_for_finalization,
        )
        return Result(True, "Weights finalized" if receipt.get("finalized") else "Weights submitted", receipt)

    def commit_timelocked_weights(self, wallet, netuid, uids, weights, version_key=0, *, mechid=0, fee="Native",
                                 wait_for_inclusion=True, wait_for_finalization=True):
        """Encrypt a grading row for an independent reveal relay."""
        height, block = self._snapshot()
        asset, _ = resolve(self.chain, netuid, block)
        row = emitted_weights(uids, weights)
        return self._send_timelocked(wallet, netuid, asset, row, version_key, mechid, fee,
                                     wait_for_inclusion, wait_for_finalization, height, block, None)

    def _send_timelocked(self, wallet, netuid, asset, row, version_key, mechid, fee,
                         inclusion, final, height, block, policy):
        from silt_timed_grades import encrypted_submission
        fields = encrypted_submission(self.chain, asset, wallet, [i for i, _ in row], [w for _, w in row],
                                      version_key, height, block, mechid, policy)
        if mechid:
            fields = {"mechanism":mechid, "grade":{"Timed":fields}}
        receipt = self._epoch(wallet, netuid, "MechanismGrade" if mechid else "CommitTimedWeights",
                              fields, fee=fee, inclusion=inclusion, final=final)
        return Result(True, "Encrypted weight commitment submitted", receipt)

    def commit_weights(
        self,
        wallet,
        netuid,
        salt,
        uids,
        weights,
        mechid=0,
        version_key=0,
        *,
        wait_for_inclusion=True,
        wait_for_finalization=True,
        fee="Native",
    ):
        from silt_weight_commits import reveal_fields, wallet_hotkey, weight_hash

        require(type(mechid) is int and 0 <= mechid < 8, "invalid mechanism")
        _, h = self._snapshot()
        runtime = self.chain.call("state_getRuntimeVersion", h)
        fields = reveal_fields(wallet_hotkey(self.chain.wallet, wallet, runtime), uids, weights, salt, version_key)
        asset, number = resolve(self.chain, netuid, h)
        version = runtime["specVersion"]
        check_targets(fields["uids"], uid_limits(self.chain, asset, h, version)["current"])
        digest = weight_hash(number, fields, mechid)
        receipt = self._epoch(
            wallet,
            netuid,
            "MechanismGrade" if mechid else "CommitWeights",
            {"mechanism":mechid,"grade":{"Commit":{"commit_hash":list(digest)}}} if mechid else {"commit_hash":list(digest)},
            fee=fee,
            inclusion=wait_for_inclusion,
            final=wait_for_finalization,
        )
        return Result(True, "Weight commitment submitted", receipt)

    def reveal_weights(
        self,
        wallet,
        netuid,
        uids,
        weights,
        salt,
        mechid=0,
        *,
        version_key=0,
        wait_for_inclusion=True,
        wait_for_finalization=True,
        fee="Native",
    ):
        from silt_weight_commits import reveal_fields, wallet_hotkey

        require(type(mechid) is int and 0 <= mechid < 8, "invalid mechanism")
        _, h = self._snapshot()
        runtime = self.chain.call("state_getRuntimeVersion", h)
        fields = reveal_fields(wallet_hotkey(self.chain.wallet, wallet, runtime), uids, weights, salt, version_key)
        receipt = self._epoch(
            wallet,
            netuid,
            "MechanismGrade" if mechid else "RevealWeights",
            {"mechanism":mechid,"grade":{"Reveal":fields}} if mechid else fields,
            fee=fee,
            inclusion=wait_for_inclusion,
            final=wait_for_finalization,
        )
        return Result(True, "Weights revealed", receipt)

    def serve_axon(
        self,
        netuid,
        axon,
        wait_for_inclusion=True,
        wait_for_finalization=True,
        *,
        certificate=None,
        period=None,
        wallet=None,
        version=None,
        protocol=None,
        fee="Native",
    ):
        require(certificate is None, "Silt endpoints do not publish TLS certificates")
        require(period is None, "Silt v16 does not support a signed transaction lifetime")
        if version is None or protocol is None:
            info = axon.info() if callable(getattr(axon, "info", None)) else None
            if version is None:
                version = getattr(info, "version", 0)
            if protocol is None:
                protocol = getattr(info, "protocol", 4)
        ep = endpoint_data(axon.external_ip, axon.external_port, version, protocol)
        signer = wallet or axon.wallet
        _, h = self._snapshot()
        if isinstance(signer, (str, Path)) or hasattr(signer, "wallet_command"):
            account = bytes.fromhex(local(self.chain.wallet, "address", signer)["account"])
        else:
            runtime = self.chain.call("state_getRuntimeVersion", h)
            require(runtime["specName"] != PQ_SPEC_NAME, "supply the Silt ML-DSA-65 key file as wallet when serving an endpoint")
            account = bytes(self.chain.account("bittensor:" + signer.hotkey.ss58_address))
        asset, _ = resolve(self.chain, netuid, h)
        directory = self.chain.query({"Neurons": {"asset": asset}}, h)
        require(directory is not None, "subnet directory unavailable")
        for member in directory:
            if bytes(member["hotkey"]) == account:
                if member["axon"] is not None and member["axon"][1] == ep:
                    return Result(True, "Axon already serves the same endpoint")
                break
        receipt = self._epoch(
            signer,
            netuid,
            "ServeAxon",
            {"endpoint": ep},
            fee=fee,
            inclusion=wait_for_inclusion,
            final=wait_for_finalization,
        )
        return Result(True, "Axon finalized" if receipt.get("finalized") else "Axon submitted", receipt)
