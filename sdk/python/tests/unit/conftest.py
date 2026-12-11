"""Unit-suite settings.

Silt v2 refuses classical signers (sr25519, ed25519, ecdsa) from genesis, and siltcli
refuses them before signing. The inherited unit suite drives fake chains with classical
dev keys to test everything else (fees, policy, batching, multisig), so it opts out here.
The refusal itself is tested in test_pq_only.py, which clears this setting. The role
tests (tests/silt_roles) never opt out: they run on a real Silt v2 chain with PQ keys.
"""

from __future__ import annotations

import os

from bittensor.sp_core import CLASSICAL_SIGNERS_ENV

os.environ[CLASSICAL_SIGNERS_ENV] = "1"

# The SDK defaults to silt-testnet and checks its genesis hash on connect (W7 I-9). The
# suite's fake chains are not that chain, so code run without a network uses `local` here;
# the default and the genesis check are tested in test_networks.py.
os.environ.setdefault("BT_NETWORK", "local")
