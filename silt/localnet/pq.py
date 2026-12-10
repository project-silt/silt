"""Post-quantum dev signer for the localnet scripts (TEST KEYS ONLY; silt/localnet/PQ-SIGNING.md).

Silt refuses every classical signer (silt/NPOS.md 6.6), so substrateinterface's sr25519
`Keypair` can no longer sign. Scripts compose calls with substrateinterface as before and hand
the call bytes to `silt_pq` (sdk/bittensor-core/examples/silt_pq.rs), which signs as the fixed
ML-DSA-65 dev key of a URI and submits.

    from pq import PqSigner, submit
    alice = PqSigner("//Alice")
    submit(s, alice, "Balances", "transfer_keep_alive", {"dest": to, "value": 10**9})

`silt_pq` is found at $SILT_PQ (default /bin-vol/silt_pq: mount the node binary volume).
"""
import hashlib
import json
import os
import subprocess

SILT_PQ = os.environ.get("SILT_PQ", "/bin-vol/silt_pq")


def dev_seed(uri: str) -> bytes:
    """Master seed of a dev URI: blake2_256("silt/dev-uri/v1" || uri). Public: test keys only."""
    return hashlib.blake2b(b"silt/dev-uri/v1" + uri.encode(), digest_size=32).digest()


def _run(*args):
    p = subprocess.run([SILT_PQ, *args], capture_output=True, text=True)
    try:
        out = json.loads(p.stdout.strip().splitlines()[-1])
    except (ValueError, IndexError):
        raise RuntimeError(f"silt_pq {args[0]} failed: {p.stdout} {p.stderr}") from None
    return out


class PqSigner:
    """A fixed ML-DSA-65 dev key (no registration needed). `uri` is `//Name//path` or a
    0x-prefixed 32-byte master seed."""

    def __init__(self, uri: str):
        self.uri = uri
        self.ss58_address = _run("address", uri)["ss58"]

    def submit_call(self, url: str, call_hex: str, finalized: bool = False) -> dict:
        """Sign and submit encoded call bytes; returns silt_pq's JSON (success, block_number,
        message, error). A pool rejection (e.g. Custom error 28) has success false."""
        args = ["submit", url, self.uri, call_hex] + (["--finalized"] if finalized else [])
        return _run(*args)

    def __repr__(self):
        return f"PqSigner({self.uri!r}, {self.ss58_address})"


def call_hex(s, module, fn, params, sudo=False):
    call = s.compose_call(call_module=module, call_function=fn, call_params=params)
    if sudo:
        call = s.compose_call(call_module="Sudo", call_function="sudo", call_params={"call": call})
    return call.data.to_hex()


def submit(s, who: PqSigner, module, fn, params, sudo=False, quiet=False):
    """Compose module.fn(params) (wrapped in Sudo.sudo if sudo), sign as `who`, submit and wait
    for inclusion. Exits on failure. For sudo, also checks that the inner call succeeded."""
    r = who.submit_call(s.url, call_hex(s, module, fn, params, sudo))
    ok = r["success"]
    if ok and sudo:  # Sudo.sudo succeeds as a transaction even if the inner call fails
        block = s.get_block_hash(r["block_number"])
        events = s.get_events(block)
        ok = any(e.value["event"]["event_id"] == "Sudid" and "Ok" in str(e.value["event"]["attributes"])
                 for e in events)
    if not quiet:
        print(f"  {'sudo ' if sudo else ''}{module}.{fn}: {'ok' if ok else (r.get('message') or 'inner call failed')}",
              flush=True)
    if not ok:
        raise SystemExit(1)
    return r
