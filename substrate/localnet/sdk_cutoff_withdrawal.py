"""Exercise an overdue alpha exit on an isolated, single-signer SDK Docker chain."""
import argparse
import hashlib
import json
import subprocess
import sys
import tempfile
from pathlib import Path

from sdk_graded_work import LAUNCHER, ROOT, local, practice_node, require, wait_for
from sdk_custody import audit
from silt_cli_status import Scale

ASSET = list(b"LOAD099")
GRAIN = 10**9


def seed_genesis(home, env, account=None, *, fixture=None):
    """Build the same synthetic rosters as the Wasm replay, before starting a node."""
    require(not home.exists(), "the rehearsal requires a fresh temporary chain directory")
    init = "import runpy,sys; m=runpy.run_path(sys.argv[1]);\nwith m['lock'](): m['initialize']()"
    subprocess.run([sys.executable, "-c", init, str(LAUNCHER)], env=env, check=True)
    if fixture is None:
        require(account, "provide the test account when generating live rosters")
        fixture = home.parent / "rosters.scale"
        subprocess.run(["cargo", "test", "--locked", "--manifest-path", str(ROOT / "substrate/runtime/Cargo.toml"),
                        "--features", "sdk", "--lib", "build_multi_subnet_replay_fixture"],
                       env=dict(env, SILT_SCHEDULE_FIXTURE=str(fixture), SILT_LIVE_SCHEDULE_ACCOUNT=account),
                       check=True)
    records = Scale("0x" + fixture.read_bytes().hex(), byte_limit=4 * 1024 * 1024)
    raw = home / "chain.json"
    spec = json.loads(raw.read_bytes())
    top = spec["genesis"]["raw"]["top"]
    for _ in range(records.length(100_000)):
        key = "0x" + records.take(records.length(4096)).hex()
        value = "0x" + records.take(records.length(262_144)).hex()
        require(key not in top, "fixture overlaps the SDK genesis")
        top[key] = value
    records.finish()
    raw.write_text(json.dumps(spec, separators=(",", ":")) + "\n")
    meta = home / "localnet.json"
    settings = json.loads(meta.read_bytes())
    require(settings["genesis"] is None, "the fixture can only initialize a new genesis")
    settings["spec_sha256"] = hashlib.sha256(raw.read_bytes()).hexdigest()
    meta.write_text(json.dumps(settings) + "\n")


def run(directory, image, wallet):
    decoder = str(Path(wallet).with_name("silt-custody"))
    require("SiltDelegation.Exits" in local(decoder, "prefixes"),
            "build the v19 silt-custody decoder beside silt-wallet before starting the rehearsal")
    holder_key = directory / "fixture-holder.key"
    holder = local(wallet, "keygen", holder_key)
    who = list(bytes.fromhex(holder["account"]))
    home = directory / "chain"
    def prepare(home, env):
        seed_genesis(home, env, holder["account"])
    with practice_node(home, image, wallet, prepare) as (chain, _, meta):
        operator = home / "wallets/accounts/operator/wallet.key"
        chain.send(operator, {"Transfer": {"to": who, "amount": 5_000_000}})

        def observed(height):
            block = chain.call("chain_getBlockHash", height)
            epoch = chain.query({"SubnetEpoch": {"asset": ASSET}}, block)
            position = chain.query({"SubnetPosition": {"asset": ASSET, "holder": who, "validator": who}}, block)
            holding = chain.query({"Holding": {"asset": ASSET, "account": who}}, block)
            return dict(height=height, block=block, through=epoch["through"],
                        staked=position["stake"], liquid=holding["balance"])

        # All 100 one-UID Null subnets close at 45 and 57. This asset is
        # last in the deterministic deadline order, several blocks behind.
        wait_for(lambda: chain.head()[0], lambda h: h >= 57, "second reward deadline")
        at_close = observed(57)
        require((at_close["through"], at_close["staked"], at_close["liquid"]) == (45, 3 * GRAIN, 0),
                "target must be funded and overdue")
        tx = chain.send(holder_key, {"Paid": {"fee": "Native", "call": {"Delegation": {"Withdraw": {
            "asset": ASSET, "validator": who, "amount": None}}}}})
        exit_height = tx["height"]
        paid_principal = observed(exit_height)
        require(tx["receipt"]["error"] is None and tx["finalized"] and
                (paid_principal["through"], paid_principal["staked"], paid_principal["liquid"]) ==
                (45, 0, 3 * GRAIN), "signed exit must return principal before scoring")
        wait_for(lambda: chain.head()[0], lambda h: h >= 65, "delayed dividend")
        history = [observed(h) for h in range(exit_height + 1, 66)]
        payment = next(row for row in history if row["through"] == 57)
        require(all((r["liquid"], r["staked"]) == (9 * GRAIN // 2, 3 * GRAIN // 2)
                    for r in history if r["through"] == 57), "late dividend or miner reward mismatch")
        roots = {}
        for height in (exit_height, payment["height"]):
            raw = audit(chain.endpoint, decoder, height)
            require(raw["block"] == chain.call("chain_getBlockHash", height), "custody block mismatch")
            roots[height] = raw["state_root"]
        return dict(scope="One fresh Docker signer with 100 synthetic genesis rosters, normal PoW/NPoS, signed RPC exit and finalized raw custody checks",
                    image=meta["image"], genesis=chain.genesis, version=chain.call("state_getRuntimeVersion")["specVersion"],
                    cutoff=at_close, withdrawal=paid_principal, txHash=tx["extrinsic_hash"], dividend=payment,
                    auditedHeights=[exit_height, payment["height"]], auditedStateRoots=roots)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default="silt-sdk:subnet-v19")
    parser.add_argument("--wallet", required=True, type=Path, help="matching native silt-wallet beside silt-custody")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if args.output.exists():
        parser.error("choose a fresh output path")
    with tempfile.TemporaryDirectory(prefix="silt-cutoff-live-") as temp:
        receipt = run(Path(temp).resolve(), args.image, str(args.wallet.resolve()))
    with args.output.open("x") as stream:
        json.dump(receipt, stream, indent=2)
        stream.write("\n")
