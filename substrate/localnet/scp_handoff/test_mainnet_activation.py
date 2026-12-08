import base64
from pathlib import Path
from unittest.mock import patch
from hashlib import sha256
import tempfile
import unittest

from mainnet_activation import FIRST_LEGACY_ELECTION, GENESIS, bonded_plan, prepare, transition_template, MAINNET_SCP_SPEC
from roster_commitment import commitment


class MainnetPlan(unittest.TestCase):
    def test_boundary_and_roster_binding(self):
        keys = {label: base64.b64encode(bytes([i]) * 1952).decode()
                for i, label in enumerate(("founder", "second", "third", "fourth"), 1)}
        with tempfile.TemporaryDirectory() as tmp:
            build = Path(tmp)
            for name in ("bridge.wasm", "successor.wasm", "silt-sdk-node"):
                (build / name).write_bytes(name.encode())
            for count, threshold in [(1, 1), (2, 2), (3, 2), (4, 3)]:
                founding = dict(publicKeys=dict(list(keys.items())[:count]), threshold=threshold)
                hist = dict(genesis=GENESIS, through=27000, bestPowHash="0x" + "12"*32,
                            blocksChecked=27001, canonicalHashSequenceSha256="ab"*32)
                (build / "predecessor.wasm").write_bytes(b"fixture")
                with patch("mainnet_activation.FOUNDING_WASM", sha256(b"fixture").hexdigest()):
                    plan = prepare(build, hist, founding, 300000)
                    self.assertEqual(plan["foundingRosterCommitment"], commitment(founding))
                    self.assertEqual((plan["lastPowHeight"], plan["firstScpHeight"]), (400000, 400001))
                    for invalid in [27000, FIRST_LEGACY_ELECTION]:
                        with self.assertRaises(ValueError):
                            prepare(build, hist, founding, invalid)
                    with self.assertRaises(ValueError):
                        prepare(build, dict(hist, genesis="private"), founding, 300000)
                with self.assertRaises(ValueError):
                    prepare(build, hist, founding, 300000)

    def test_actual_private_successor_cannot_be_staged(self):
        founding = {"threshold": 1, "publicKeys": {"founder": base64.b64encode(bytes(1952)).decode()}}
        history = dict(genesis=GENESIS, through=27000, bestPowHash="0x" + "12"*32,
                       blocksChecked=27001, canonicalHashSequenceSha256="ab"*32)
        with tempfile.TemporaryDirectory() as name:
            build = Path(name)
            (build/"predecessor.wasm").write_bytes(b"fixture")
            for artifact in ("bridge.wasm", "silt-sdk-node"):
                (build/artifact).write_bytes(b"fixture")
            def wasm(spec):
                field = spec.encode()
                version = bytes([len(field)*4]) + field + b"\x04x" + bytes(4) + (MAINNET_SCP_SPEC).to_bytes(4, "little") + bytes(4)
                section = bytes([15]) + b"runtime_version" + version
                return b"\0asm\x01\0\0\0\0" + bytes([len(section)]) + section
            with patch("mainnet_activation.FOUNDING_WASM", sha256(b"fixture").hexdigest()):
                (build/"successor.wasm").write_bytes(wasm("silt-scp-lab"))
                with self.assertRaisesRegex(ValueError, "private rehearsal"):
                    bonded_plan(build, history, founding, 300000)
                (build/"successor.wasm").write_bytes(wasm("silt-pq"))
                with self.assertRaisesRegex(ValueError, "does not embed"):
                    bonded_plan(build, history, founding, 300000)
                (build/"bridge.wasm").write_bytes(b"\0asm\x01\0\0\0" + transition_template(founding, 300000) + wasm("silt-pq"))
                with self.assertRaisesRegex(ValueError, "does not embed"):
                    bonded_plan(build, history, founding, 300001)
                self.assertEqual(bonded_plan(build, history, founding, 300000)["successorRuntime"]["specVersion"], MAINNET_SCP_SPEC)
