"""A blocking, read-only subset of Bittensor v11's named reads on Silt.

    client = SiltReads(transport, block=120)  # or omit block to pin the current finalized head
    uid = client.read("uid", hotkey_ss58=worker, netuid=1)
    amount = client.staking.get(owner, worker, 1)

The optional Bittensor Balance type represents subnet alpha; amount.rao counts
Silt grains (1,000,000,000 per alpha). The staking read takes the original
Bittensor coldkey and hotkey addresses. SILT chain nominations are separate.
Silt's reveal period counts local subnet epochs. Its value is zero while
manual commit/reveal is disabled.
To refresh, construct a new snapshot. Each operation on this instance uses
its original finalized hash. Supported names follow the migration guide and
query catalog at https://www.bittensor.com/docs/migration and /docs/query.
"""
from numbers import Integral
from types import SimpleNamespace

from sdk_wallet import require


class SiltReads:
    def __init__(self, transport, block=None):
        self._chain = transport.chain
        self.height, self.block_hash = transport._snapshot(block)
        self.neurons = SimpleNamespace(uid=self._uid, netuids_for_hotkey=self._netuids)
        self.staking = SimpleNamespace(get=self._stake, stake=self._stake)
        self.subnets = SimpleNamespace(commit_reveal_enabled=self._commit_reveal_enabled)
        self.hyperparameters = SimpleNamespace(reveal_period=self._reveal_period)

    def read(self, name, **params):
        reads = {
            "uid": self._uid,
            "netuids_for_hotkey": self._netuids,
            "stake": self._stake,
            "commit_reveal_enabled": self._commit_reveal_enabled,
            "reveal_period": self._reveal_period,
        }
        require(isinstance(name, str) and name in reads, "unsupported Silt named read")
        return reads[name](**params)

    def _query(self, name, **params):
        return self._chain.query({name: params}, self.block_hash)

    def _asset(self, netuid):
        require(isinstance(netuid, Integral) and not isinstance(netuid, bool) and 0 < netuid < 2**64,
                "Silt subnet reads require a positive numeric netuid")
        return self._query("SubnetSymbol", netuid=int(netuid))

    def _address(self, address, linked=False):
        require(isinstance(address, str) and address.startswith("5"), "expected a prefix-42 SS58 address")
        return self._chain.account(("bittensor:" if linked else "") + address)

    def _member_uid(self, asset, public):
        for row in self._query("Neurons", asset=asset) or ():
            if (row["hot_public"] or row["hotkey"]) == public:
                return row["uid"]
        return None

    def _uid(self, hotkey_ss58, netuid):
        public, asset = self._address(hotkey_ss58), self._asset(netuid)
        return self._member_uid(asset, public) if asset is not None else None

    def _netuids(self, hotkey_ss58):
        public = self._address(hotkey_ss58)
        after, result, seen = None, [], set()
        while True:
            page = self._query("Subnets", after=after, limit=32)
            for asset in page["ids"]:
                if self._member_uid(asset, public) is not None:
                    netuid = self._query("Netuid", asset=asset)
                    if netuid is not None:
                        result.append(netuid)
            if page["next_after"] is None:
                return sorted(result)
            after = page["next_after"]
            key = bytes(after)
            require(key not in seen, "repeated subnet directory cursor")
            seen.add(key)

    def _stake(self, coldkey_ss58, hotkey_ss58, netuid):
        from bittensor.utils.balance import Balance

        asset = self._asset(netuid)
        require(asset is not None, "unknown subnet")
        holder = self._address(coldkey_ss58, linked=True)
        validator = self._address(hotkey_ss58, linked=True)
        position = self._query("SubnetPosition", asset=asset, holder=holder, validator=validator)
        return Balance.from_rao(position["stake"], netuid=int(netuid))

    def _reveal_period(self, netuid):
        asset = self._asset(netuid)
        require(asset is not None, "unknown subnet")
        return self._query("WeightCommitments", asset=asset, validator=[0] * 32)["policy"]["period"]

    def _commit_reveal_enabled(self, netuid):
        return self._reveal_period(netuid) > 0
