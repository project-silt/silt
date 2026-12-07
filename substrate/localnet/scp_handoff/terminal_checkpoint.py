"""Resolve and persist the first SCP slot's parent from a local full node."""
import json
import os
import tempfile
import re

from activation import CUTOFF
from roster_commitment import bonded_founder

HASH = re.compile(r"0x[0-9a-f]{64}")


def resolve(rpc, genesis, founding, destination, *, require_mainnet_transition=False):
    commitment = bonded_founder(founding)
    if not HASH.fullmatch(genesis) or rpc("chain_getBlockHash", 0) != genesis:
        raise ValueError("terminal checkpoint RPC is on a different chain")
    terminal = rpc("chain_getBlockHash", CUTOFF)
    if terminal is None:
        return None
    if not HASH.fullmatch(terminal):
        raise ValueError("invalid terminal hash")
    block = rpc("chain_getBlock", terminal)["block"]
    header = block["header"]
    if int(header["number"], 16) != CUTOFF or not any(
        item.startswith("0x0553494c54") for item in header["digest"]["logs"]
    ):
        raise ValueError("terminal block lacks the expected PoW seal")
    key = "0x" + "3d30ea58d4dd7a2dcbceb23642252357" * 2
    if rpc("state_getStorage", key, terminal) != "0x" + commitment:
        raise ValueError("terminal state does not authorize this founding roster")
    if require_mainnet_transition:
        from mainnet_activation import GENESIS, FOUNDING_WASM, FIRST_LEGACY_ELECTION, MAINNET_SCP_SPEC

        if genesis != GENESIS:
            raise ValueError("expected the production genesis")
        version = rpc("state_getRuntimeVersion", terminal)
        if (version.get("specName"), version.get("specVersion")) != ("silt-pq", MAINNET_SCP_SPEC):
            raise ValueError("terminal block lacks the production SCP runtime")
        marker = "0x" + b"silt/private-scp/pow-transition/v1".hex()
        raw = bytes.fromhex((rpc("state_getStorage", marker, terminal) or "0x")[2:])
        height = int.from_bytes(raw[32:36], "little")
        if (len(raw) != 132 or raw[:32].hex() != genesis[2:] or not 0 < height < FIRST_LEGACY_ELECTION - 1
                or raw[68:100].hex() != FOUNDING_WASM or raw[100:].hex() != commitment
                or rpc("chain_getBlockHash", height) != "0x" + raw[36:68].hex()):
            raise ValueError("terminal history does not contain the authorized bridge record")
    if rpc("chain_getBlockHash", CUTOFF) != terminal:
        raise ValueError("terminal changed while resolving the checkpoint")
    anchor = {"genesis": genesis[2:], "terminal": terminal[2:], **founding}
    # Publish only a complete checkpoint. Another process can only keep an identical one.
    with tempfile.NamedTemporaryFile(mode="w", dir=destination.parent) as pending:
        json.dump(anchor, pending)
        pending.write("\n")
        pending.flush()
        os.fsync(pending.fileno())
        try:
            os.link(pending.name, destination)
            parent = os.open(destination.parent, os.O_RDONLY)
            try:
                os.fsync(parent)
            finally:
                os.close(parent)
        except FileExistsError:
            if json.loads(destination.read_bytes()) != anchor:
                raise ValueError("canonical terminal conflicts with the saved checkpoint")
    return anchor
