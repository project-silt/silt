"""Bittensor child-key presentation for Silt's stable operator identities."""
from decimal import Decimal, InvalidOperation
from sdk_wallet import local, require

U64_MAX = (1 << 64) - 1


class ChildDirectory:
    def __init__(self, chain, asset, block):
        self.chain = chain
        rows = chain.query({"Neurons": {"asset": asset}}, block)
        require(rows is not None, "subnet has no UID roster")
        self.operators = {}
        self.addresses = {}
        for row in rows:
            operator = bytes(row["account"])
            hot = bytes(row.get("hot_public") or row["hotkey"])
            self.operators[operator] = hot
            for key in (operator, bytes(row["hotkey"]), hot):
                self.addresses.setdefault(key, set()).add(operator)

    def resolve(self, address):
        require(isinstance(address, str) and address, "expected a public hotkey address")
        raw = bytes(self.chain.account(address))
        candidates = self.addresses.get(raw, set())
        require(len(candidates) <= 1, "ambiguous hotkey; use its stable operator address")
        return next(iter(candidates), None)

    def decode(self, children):
        if not children:
            return []
        hotkeys = [list(self.operators[bytes(operator)]) for _, operator in children]
        addresses = local(self.chain.wallet, "encode-addresses", data=hotkeys)
        require(len(addresses) == len(hotkeys), "incomplete child hotkey address list")
        return [(float(part) / float(U64_MAX), addr) for (part, _), addr in zip(children, addresses)]

    def encode(self, parent, children):
        require(isinstance(children, (list, tuple)) and len(children) <= 5, "provide up to five children")
        seen = {parent}
        encoded = []
        for ratio, hotkey in children:
            try:
                fraction = Decimal(str(ratio))
            except InvalidOperation as error:
                raise ValueError("expected a child proportion between zero and one") from error
            require(fraction.is_finite() and 0 < fraction <= 1, "child proportions must be positive and at most one")
            # Match Bittensor float_to_u64, including decimal rather than binary-float rounding.
            amount = int(fraction * U64_MAX)
            require(amount > 0, "child proportion rounds to zero")
            child = self.resolve(hotkey)
            require(child is not None, "child hotkey is not registered")
            require(child not in seen, "duplicate or self child hotkey")
            seen.add(child)
            encoded.append([amount, list(child)])
        require(sum(value for value, _ in encoded) <= U64_MAX, "child proportions exceed one")
        return encoded


def family(client, hotkey, netuid, at, pending):
    from silt_subtensor import resolve
    if client.chain.call("state_getRuntimeVersion", at)["specVersion"] < 18:
        return [], 0
    asset, _ = resolve(client.chain, netuid, at)
    directory = ChildDirectory(client.chain, asset, at)
    operator = directory.resolve(hotkey)
    if operator is None:
        return [], 0
    result = client.chain.query({"ChildKeys": {"asset": asset, "operator": list(operator)}}, at)
    if not pending:
        return directory.decode(result["active"]["children"]), 0
    next_family = result["pending"]
    if next_family is None or next_family["children"] == result["active"]["children"]:
        return [], 0
    epoch = client.chain.query({"SubnetEpoch": {"asset": asset}}, at)
    return directory.decode(next_family["children"]), epoch["through"] + epoch["config"]["tempo"]
