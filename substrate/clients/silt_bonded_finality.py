"""Stream private bonded SCP proofs to the native wallet, rooted in an operator-supplied anchor."""
import json
from pathlib import Path
import subprocess

from sdk_wallet import extrinsic_bytes, local, normalize_hash, require, supports_bonded_reads

TERMINAL = 400_000
ENGINE = bytes.fromhex("53534350")


def verify(chain, anchor, height, address=None):
    # The operator selects this file independently of the witness-serving endpoint.
    trust = json.loads(Path(anchor).read_bytes())
    require(normalize_hash(trust["genesis"]) == chain.genesis, "anchor and endpoint genesis differ")
    final, _ = chain.head()
    require(TERMINAL < height <= final, "choose a finalized private SCP height above 400000")
    tip = chain.call("chain_getBlockHash", height)
    version = chain.call("state_getRuntimeVersion", tip)
    require(supports_bonded_reads(version),
            "bonded verification requires private SCP v43 through v45")
    key = local(chain.wallet, "scp-bonded-roster-key")
    with subprocess.Popen([str(chain.wallet), "verify-scp-bonded-history", str(anchor), str(height)],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as process:
        try:
            for h in range(TERMINAL + 1, height + 1):
                ref = chain.call("chain_getBlockHash", h)
                rec = chain.call("chain_getBlock", ref)
                hdr = rec["block"]["header"]
                proofs = [p for engine, p in rec.get("justifications") or []
                          if extrinsic_bytes(engine, limit=4) == ENGINE]
                require(len(proofs) == 1, "missing unique SCP certificate")
                cert = extrinsic_bytes(proofs[0], limit=1024 * 1024)
                first = h == TERMINAL + 1
                entry = {"header": hdr, "certificate": json.loads(cert) if first else "0x" + cert.hex(),
                         "parentRoster": None if first else chain.call("state_getReadProof", [key], hdr["parentHash"])}
                process.stdin.write(json.dumps(entry, separators=(",", ":")).encode() + b"\n")
            process.stdin.close()
        except BrokenPipeError:
            pass
        except BaseException:
            process.kill()
            raise
        error = process.stderr.read().decode(errors="replace").strip()
        require(process.wait() == 0, error or "wallet rejected the bonded history")
        result = json.load(process.stdout)
    require(result["height"] == height and result["block"] == tip, "wallet and endpoint disagree on target")
    if address:
        from silt_cli_status import decode_bonded_status
        account = local(chain.wallet, "decode-address", address)["account"]
        rotated = version["specVersion"] in (45, 46, 47)
        keys = local(chain.wallet, "scp-rotation-account-keys" if rotated else "scp-bonded-account-keys", account)
        rows = local(chain.wallet, "verify-scp-rotation-account-state" if rotated else "verify-scp-bonded-account-state", tip, account, data={
            "header": chain.call("chain_getHeader", tip), "state": chain.call("state_getReadProof", keys, tip)})
        result["account"] = {"id": account, "freeGrains": rows["freeGrains"], "bondedAt": rows["bondedAt"],
                             **decode_bonded_status(rows["roster"], rows["credits"], height, account, runtime_version=version["specVersion"], rotation=rows)}
    return result
