"""Check the public notice boundary against the production-policy Wasm in a Docker rehearsal image."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess

from sdk_steward_rotation import STEWARDS


ROOT = Path(__file__).resolve().parents[2]
WASM = "/usr/local/share/silt/production-notice-v26.wasm"
MINIMUM = 57_600


def check(image):
    digest = subprocess.check_output(
        ["docker", "image", "inspect", "--format", "{{.Id}}", image], text=True,
    ).strip()
    run = ["docker", "run", "--pull=never", "--network", "none", "--rm", "-i", digest]
    checksum = subprocess.check_output([*run, "sha256sum", WASM], text=True).split()[0]
    base = json.loads((ROOT / "packages/silt-testnet/sdk-testnet-spec.json").read_text())
    # These identifiers are inert: no keys are generated and no node starts with this spec.
    members = [[n] * 32 for n in (1, 2, 3)]
    cases = []
    for notice in (6, MINIMUM - 1, MINIMUM, MINIMUM + 1):
        parameters = dict(base, release_stewards=dict(members=members, notice_blocks=notice))
        built = subprocess.run(
            [*run, "silt-sdk-node", "build-spec", "--parameters", "/dev/stdin", "--runtime-wasm", WASM],
            input=json.dumps(parameters), text=True, capture_output=True, timeout=60,
        )
        if notice < MINIMUM:
            if built.returncode == 0 or "invalid release steward configuration" not in built.stderr:
                raise ValueError(f"expected a genesis policy rejection for notice {notice}: {built.stderr[-500:]}")
        else:
            built.check_returncode()
            store = json.loads(built.stdout)["genesis"]["raw"]["top"]
            state = bytes.fromhex(store[STEWARDS].removeprefix("0x"))
            expected = b"".join(bytes(m) for m in members) + notice.to_bytes(4, "little") + bytes(16)
            code = bytes.fromhex(store["0x3a636f6465"].removeprefix("0x"))
            if state != expected or hashlib.sha256(code).hexdigest() != checksum:
                raise ValueError("accepted genesis has unexpected authority, counters, notice or Wasm")
        cases.append(dict(noticeBlocks=notice, accepted=built.returncode == 0))
    return dict(image=digest, wasmSha256=checksum, cases=cases)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", required=True)
    print(json.dumps(check(parser.parse_args().image), indent=2))
