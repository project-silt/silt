"""Export Siltapp's read-only market snapshot at one finalized block."""
import argparse
import json
import os
from pathlib import Path
import re
import sys
from tempfile import NamedTemporaryFile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools" / "market-ui"))
from sdk_market import NativeMarkets
from sdk_wallet import Chain, supports_runtime

FIXTURE = ROOT / "tools" / "market-ui" / "verified-depth.json"
EVIDENCE = ("https://github.com/project-silt/silt/blob/"
            "ea35fd27dfb1fecf54b4baabf96f60da111b71f2/tools/market-ui/verified-depth.json")


def as_grains(value):
    if not isinstance(value, str) or not re.fullmatch(r"(0|[1-9][0-9]*)(\.[0-9]{1,9})?", value):
        raise ValueError("invalid token amount")
    whole, _, fraction = value.partition(".")
    return str(int(whole) * 1_000_000_000 + int(fraction.ljust(9, "0")))


def convert(state, source, network, genesis, netuids):
    markets = []
    for item in state["markets"]:
        visible = item.get("visibleOrdersPerSide")
        def complete(count):
            return visible is None or int(item[count]) <= visible
        markets.append(dict(symbol=item["symbol"], netuid=netuids.get(item["symbol"]),
                            lotGrains=as_grains(item["lotSize"]), bids=item["bids"], asks=item["asks"],
                            bidComplete=complete("bidOrders"), askComplete=complete("askOrders")))
    return dict(schema=1, source=source, network=network, genesis=genesis,
                hash=state["finalizedHash"], height=state["finalizedHeight"],
                feeGrains=as_grains(state["fee"]), evidenceUrl=EVIDENCE if source == "recorded" else None,
                markets=markets)


def observer_snapshot(chain, tickers):
    state = NativeMarkets(chain, tickers).state()
    block = state["finalizedHash"]
    if not supports_runtime(chain.call("state_getRuntimeVersion", block), 22):
        raise ValueError("use a supported Silt runtime with paged market reads")
    netuids = {}
    for item in state["markets"]:
        asset = item["symbol"]
        netuid = chain.query({"Netuid": {"asset": list(asset.encode("ascii"))}}, block)
        if type(netuid) is not int or netuid < 1:
            raise ValueError(f"node returned no registered subnet ID for {asset}")
        netuids[asset] = str(netuid)
    return convert(state, "observer", chain.call("system_chain"), chain.genesis, netuids)


def write_snapshot(snapshot, target):
    text = json.dumps(snapshot, indent=2, allow_nan=False) + "\n"
    if target is None:
        sys.stdout.write(text)
        return
    # Place the complete file on the destination filesystem before swapping it.
    with NamedTemporaryFile(mode="w", encoding="utf-8", dir=target.parent, delete=False) as stream:
        temp = Path(stream.name)
        try:
            stream.write(text)
            stream.flush()
            os.fsync(stream.fileno())
        except BaseException:
            temp.unlink(missing_ok=True)
            raise
    try:
        os.replace(temp, target)
    finally:
        temp.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--genesis", help="expected observer genesis from the signed release")
    group.add_argument("--recorded", action="store_true", help="regenerate the included localnet snapshot")
    parser.add_argument("--rpc", default="http://127.0.0.1:9944", help="Silt observer HTTP(S) RPC endpoint")
    parser.add_argument("--wallet", default="silt-wallet", help="public SCALE codec binary")
    parser.add_argument("--ticker", action="append", default=[], help="select a registered subnet (repeatable)")
    parser.add_argument("--output", type=Path, help="replace this snapshot atomically; defaults to standard output")
    args = parser.parse_args()
    if any(not re.fullmatch(r"[A-Z][A-Z0-9]{1,11}", ticker) or ticker == "SILT" for ticker in args.ticker):
        parser.error("invalid subnet ticker")
    if args.recorded:
        if args.ticker:
            parser.error("--ticker is for observer exports")
        data = json.loads(FIXTURE.read_text())
        snapshot = convert(data, "recorded", data["network"], data["evidence"]["genesis"], {})
    else:
        if args.output is not None and args.output.resolve() == Path(__file__).resolve().with_name("snapshot.json"):
            parser.error("keep the recorded example intact; choose a separate output file")
        snapshot = observer_snapshot(Chain(args.wallet, args.rpc, args.genesis), args.ticker)
    write_snapshot(snapshot, args.output)


if __name__ == "__main__":
    main()
