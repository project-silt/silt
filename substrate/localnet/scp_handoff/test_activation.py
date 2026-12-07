"""Exercise detached operator authorization, using disposable keys only."""

import base64
from copy import deepcopy
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from activation import ARTIFACTS, SPKI, manifest, payload, verify


def disposable_approvals(build, history, destination, version=41):
    plan = manifest(build, history, version)
    authority = {"threshold": 3, "publicKeys": {}}
    signatures = {}
    with tempfile.TemporaryDirectory() as directory:
        temp = Path(directory)
        for i in range(4):
            key = temp / str(i)
            subprocess.run(
                ["openssl", "genpkey", "-algorithm", "ML-DSA-65", "-out", key],
                check=True,
            )
            der = subprocess.check_output(
                ["openssl", "pkey", "-in", key, "-pubout", "-outform", "DER"]
            )
            if not der.startswith(SPKI):
                raise ValueError("wrong operator key type")
            authority["publicKeys"][str(i)] = base64.b64encode(
                der[len(SPKI) :]
            ).decode()
        message = temp / "plan"
        message.write_bytes(payload(plan, authority))
        for i in range(3):
            sig = subprocess.check_output(
                [
                    "openssl",
                    "pkeyutl",
                    "-sign",
                    "-rawin",
                    "-in",
                    message,
                    "-inkey",
                    temp / str(i),
                ]
            )
            signatures[str(i)] = base64.b64encode(sig).decode()
    approval = {"plan": plan, "signatures": signatures}
    for name, data in (
        ("history", history),
        ("authority", authority),
        ("approvals", approval),
    ):
        with (destination / (name + ".json")).open("x") as f:
            json.dump(data, f)
    return authority, approval


class TestPrivateApproval(unittest.TestCase):
    def test_bonded_founder_binds_one_public_key(self):
        from roster_commitment import bonded_founder, commitment
        pk = base64.b64encode(bytes([37]) * 1952).decode()
        founding = dict(threshold=1, publicKeys={"founder": pk})
        self.assertEqual(bonded_founder(founding), commitment(founding))
        for bad in (dict(founding, threshold=2), dict(founding, publicKeys={"second": pk}),
                    dict(founding, successor={}), dict(founding, publicKeys={"founder": "bad"})):
            with self.assertRaises(ValueError):
                bonded_founder(bad)

    def test_signatures_and_local_inputs(self):
        with tempfile.TemporaryDirectory() as directory:
            build = Path(directory)
            for name in ARTIFACTS:
                (build / name).write_bytes(name.encode())
            record = (
                b"a" * 32
                + (10).to_bytes(4, "little")
                + b"b" * 32
                + b"c" * 32
                + b"d" * 32
            )
            (build / "transition.scale").write_bytes(record)
            history = dict(
                genesis="0x" + record[:32].hex(),
                bestPowHash="0x" + record[36:68].hex(),
                through=10,
                blocksChecked=11,
                canonicalHashSequenceSha256="ab" * 32,
            )
            authority, approval = disposable_approvals(build, history, build)
            self.assertEqual(
                verify(build, history, authority, approval)["threshold"], 3
            )
            changed = deepcopy(approval)
            changed["plan"]["lastPowHeight"] -= 1
            with self.assertRaises(ValueError):
                verify(build, history, authority, changed)
            changed = deepcopy(approval)
            changed["signatures"].pop("1")
            with self.assertRaises(ValueError):
                verify(build, history, authority, changed)
            changed = deepcopy(approval)
            changed["signatures"]["1"] = changed["signatures"]["0"]
            with self.assertRaises(ValueError):
                verify(build, history, authority, changed)
            (build / "bridge.wasm").write_bytes(b"other")
            with self.assertRaises(ValueError):
                verify(build, history, authority, approval)


if __name__ == "__main__":
    if len(sys.argv) in (4, 5):
        build, receipt, destination = map(Path, sys.argv[1:4])
        destination.mkdir(mode=0o700)
        disposable_approvals(
            build,
            json.loads(receipt.read_bytes())["sourceBackup"],
            destination,
            int(sys.argv[4]) if len(sys.argv) == 5 else 41,
        )
    else:
        unittest.main()
