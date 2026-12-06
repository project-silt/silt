"""Compare read-only runtime APIs at a finalized block on two pinned private builds."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "clients"))
from silt_cli_status import Scale
from sdk_wallet import Chain, require, rpc

CATALOG = HERE.parent / "parity_catalog"
ALICE = "d43593c715fdd31c61141abd04a99fd6822c8558854ccde39a5684e7a56da27d"
SYSTEM_ACCOUNTS = "0x26aa394eea5630e07c48ae0c9558cef7b99d880ec681799c0cf30e8886371da9"
LIMIT = 4 * 1024 * 1024


def read_core(wire, expected):
    d = Scale(wire, byte_limit=LIMIT)

    def string():
        return bytes(d.take(d.length(256))).decode()

    version = dict(
        specName=string(),
        implName=string(),
        authoringVersion=d.number(4),
        specVersion=d.number(4),
        implVersion=d.number(4),
    )
    apis = [["0x" + d.take(8).hex(), d.number(4)] for _ in range(d.length(255))]
    version.update(transactionVersion=d.number(4), systemVersion=d.number(1))
    d.finish()
    for key, value in version.items():
        actual = expected.get(key, expected.get("stateVersion") if key == "systemVersion" else None)
        require(actual == value, f"Core and node RPC disagree on {key}")
    require(expected["apis"] == apis, "Core and node RPC disagree on API versions")
    return {**version, "apiCount": len(apis)}


def unwrap_metadata(wire, optional=False):
    d = Scale(wire, byte_limit=LIMIT)
    if optional:
        require(d.flag(), "advertised metadata version is absent")
    data = bytes(d.take(d.length(LIMIT)))
    d.finish()
    require(data[:4] == b"meta" and len(data) > 5, "invalid runtime metadata")
    return data


def measure(name, call, funded_account, account_at, genesis):
    anchor = json.loads((CATALOG / f"{name}-anchor.json").read_bytes())
    height_hash = call("chain_getFinalizedHead")
    header = call("chain_getHeader", height_hash)
    runtime = call("state_getRuntimeVersion", height_hash)
    code = call("state_getStorageHash", "0x3a636f6465", height_hash)
    require(
        runtime["specVersion"] == anchor["spec"] and code == anchor.get("code", anchor.get("codeHash")),
        "expected private comparison runtime",
    )
    height = int(header["number"], 16)

    def api(method, data="0x"):
        return call("state_call", method, data, height_hash)

    core = read_core(api("Core_version"), runtime)
    d = Scale(api("Metadata_metadata_versions"))
    versions = [d.number(4) for _ in range(d.length(32))]
    d.finish()
    require(15 in versions and len(set(versions)) == len(versions), "invalid declared metadata versions")
    current = unwrap_metadata(api("Metadata_metadata"))
    require(current == bytes.fromhex(call("state_getMetadata", height_hash)[2:]), "default metadata mismatch")
    v15 = api("Metadata_metadata_at_version", "0x0f000000")
    expected = json.loads((CATALOG / f"{name}-metadata.json").read_bytes())["sha256"]
    require(
        hashlib.sha256(unwrap_metadata(v15, optional=True)).hexdigest() == expected,
        "wrong pinned v15 metadata",
    )
    require(
        255 not in versions and api("Metadata_metadata_at_version", "0xff000000") == "0x00",
        "unsupported metadata version must return None",
    )
    price = bytes.fromhex(api("SubnetRegistrationRuntimeApi_get_network_registration_cost")[2:])
    require(len(price) == 8, "expected a u64 native registration quote")
    empty = api("SubnetRegistrationRuntimeApi_get_mech_weight_delegate", "0xffff00" + "00" * 32)
    require(empty == "0x00", "missing subnet delegate must return None")
    nonce_method = "SiltApi_account_nonce" if name == "silt38" else "AccountNonceApi_account_nonce"
    nonces = {}
    for account in (funded_account, "f0" * 32):
        data = bytes.fromhex(api(nonce_method, "0x" + account)[2:])
        nonce = int.from_bytes(data, "little")
        require(
            len(data) in (4, 8) and nonce == account_at(account, height_hash),
            "account state and nonce API disagree",
        )
        nonces[account] = dict(nonce=nonce, wireBytes=len(data))
    require(nonces["f0" * 32]["nonce"] == 0, "unused test account already has transactions")
    return dict(
        genesis=genesis,
        block=height_hash,
        height=height,
        stateRoot=header["stateRoot"],
        code=code,
        core=core,
        metadataVersions=versions,
        defaultMetadataVersion=current[4],
        pinnedV15Sha256=expected,
        unsupportedMetadata255=None,
        registrationCostAtoms=int.from_bytes(price, "little"),
        absentDelegate=None,
        nonceMethod=nonce_method,
        nonces=nonces,
    )


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--silt-network", type=Path, required=True)
    p.add_argument("--wallet", type=Path, required=True)
    p.add_argument("--bittensor-port", type=int, required=True)
    p.add_argument("--output", type=Path, required=True)
    args = p.parse_args()
    state = json.loads((args.silt_network / "network.json").read_bytes())
    require(
        state["ready"]
        and state["chain_id"].startswith("silt_private_")
        and state["transport"] == "pq-tls-v1"
        and urlsplit(state["endpoint"]).hostname == "127.0.0.1",
        "private loopback Silt launcher required",
    )
    os.environ["SILT_RPC_CERT"] = str(args.silt_network / state["rpc_certificate"])
    os.environ["SILT_PQ_RPC_BIN"] = str(args.wallet.with_name("silt-pq-rpc"))
    chain = Chain(str(args.wallet), state["endpoint"], state["genesis"])

    def silt_account(account, block):
        return chain.query({"Account": {"account": list(bytes.fromhex(account))}}, block)["nonce"]

    silt = measure("silt38", chain.call, state["nodes"]["v1"]["account"], silt_account, chain.genesis)

    def bt(method, *params):
        return rpc(f"http://127.0.0.1:{args.bittensor_port}", method, list(params))

    def bt_account(account, block):
        key = SYSTEM_ACCOUNTS + hashlib.blake2b(bytes.fromhex(account), digest_size=16).hexdigest() + account
        row = bt("state_getStorage", key, block)
        return int.from_bytes(bytes.fromhex(row[2:10]), "little") if row else 0

    reference = measure("local499", bt, ALICE, bt_account, bt("chain_getBlockHash", 0))
    args.output.write_text(
        json.dumps(
            dict(
                scope="Read-only, pinned single finalized block per private chain",
                silt=silt,
                bittensor=reference,
                upstreamMethodsCompared=[
                    "Core.version",
                    "Metadata.metadata",
                    "Metadata.metadata_at_version",
                    "Metadata.metadata_versions",
                    "SubnetRegistrationRuntimeApi.get_network_registration_cost",
                    "SubnetRegistrationRuntimeApi.get_mech_weight_delegate",
                    "AccountNonceApi.account_nonce",
                ],
            ),
            indent=2,
        )
        + "\n"
    )


if __name__ == "__main__":
    main()
