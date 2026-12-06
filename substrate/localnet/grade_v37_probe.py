"""Submit signed legacy grading calls on the disposable v37 network."""
import json
import os
from pathlib import Path
import subprocess
import sys

from sdk_steward_rotation import rejected, validity
from sdk_wallet import local, require


def _legacy_envelopes(chain, netuid, actor):
    # Use the historical writer as an independent client. The running node and
    # the current wallet do not need the old drand binding.
    clients = Path(__file__).resolve().parents[1] / "clients"
    script = (
        "import json, sys\n"
        "from silt_timed_grades import seal\n"
        "genesis, netuid, actor = json.load(sys.stdin)\n"
        "print(json.dumps([seal(genesis, netuid, actor, [1], [65535], 0, 1000, m)"
        " for m in (0, 1)]))"
    )
    result = subprocess.run(
        [os.environ.get("SILT_LEGACY_GRADE_PYTHON", sys.executable), "-c", script],
        cwd=clients, input=json.dumps([chain.genesis, netuid, actor]),
        text=True, capture_output=True, check=True,
    )
    return json.loads(result.stdout)


def probe_new_timed(chain, keypath, asset, netuid):
    """Check each legacy wire entry point and a valid future-nonce control."""
    height, block = chain.head()
    version = chain.call("state_getRuntimeVersion", block)
    require((version["specName"], version["specVersion"]) == ("silt-pq", 37),
            "timed-grade probe requires the disposable v37 runtime")
    actor = list(bytes.fromhex(local(chain.wallet, "address", keypath)["account"]))
    account = {"Account": {"account": actor}}
    before = chain.query(account, block)
    nonce = before["nonce"]
    primary, secondary = _legacy_envelopes(chain, netuid, actor)

    def sign(call, number):
        action = {"Paid": {"fee": "Native", "call": {"Epoch": call}}}
        return local(chain.wallet, "sign", keypath,
                     data={"genesis": chain.genesis, "nonce": number, "action": action})

    commit = {"CommitWeights": {"asset": asset, "commit_hash": primary["commit_hash"]}}
    control = validity(chain, sign(commit, nonce + 1)["extrinsic"], block)
    require(control.startswith("0x00"), "future-nonce salted commitment control rejected")
    calls = {
        "primary": {"CommitTimedWeights": {"asset": asset, **primary}},
        "wrappedPrimary": {"MechanismGrade": {
            "asset": asset, "mechanism": 0, "grade": {"Timed": primary}}},
        "secondary": {"MechanismGrade": {
            "asset": asset, "mechanism": 1, "grade": {"Timed": secondary}}},
        "delegated": {"CommitTimedMechanismWeightsFor": {
            "asset": asset, "mechanism": 1, "hotkey": actor, **secondary}},
    }
    checks = {}
    for name, call in calls.items():
        for number, suffix in ((nonce, "CurrentNonce"), (nonce + 1, "FutureNonce")):
            label = name + suffix
            rejected(chain, sign(call, number), checks, label)
            require(checks[label]["taggedQueueResult"] == "0x010000",
                    f"{label} must specifically return InvalidTransaction::Call")
    end_height, end_block = chain.head()
    after = chain.query(account, end_block)
    require((nonce, before["free"]) == (after["nonce"], after["free"]),
            "rejected timed grades spent funds or advanced the validator nonce")
    return dict(genesis=chain.genesis, startHeight=height, startBlock=block,
                endHeight=end_height, endBlock=end_block, nonce=nonce,
                freeUnchanged=before["free"], futureSaltedCommitAdmissible=True, checks=checks)
