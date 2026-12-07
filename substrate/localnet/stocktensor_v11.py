"""Discover a real Stocktensor miner through Silt and collect a verified v11 grade."""
from concurrent.futures import ThreadPoolExecutor
from decimal import Decimal
import json
from pathlib import Path
import tempfile
import time
from types import SimpleNamespace
from urllib.parse import urlparse
import uuid

from compat_axon import _docker, _tx
from sdk_wallet import require
from silt_subtensor import subnet_graph

IMAGE = "silt-stocktensor-worker:0bd6b69"
SOURCE = "0bd6b6913620322c631a12f8c22701c486b299c2"
DRIVER = Path(__file__).resolve().with_name("stocktensor_worker.py")


def _args(wallet, network, output):
    # Only this disposable actor's operational hotkey is visible to its worker.
    return ["--pull=never", "--network", network, "--rm", "--read-only", "--tmpfs", "/tmp:rw,noexec,nosuid",
            "--cap-drop", "ALL",
            "--mount", f"type=bind,src={DRIVER},dst=/driver.py,readonly",
            "--mount", f"type=bind,src={output},dst=/receipt",
            "--mount", f"type=bind,src={Path(wallet.hotkey_file.path).resolve()},dst=/keys/practice/hotkeys/worker,readonly"]


def _discover(transport, netuid, miner, started, enrollment):
    require(started["hotkey"] == miner.hotkey.ss58_address, "miner announced a different hotkey")
    axon = SimpleNamespace(external_ip=started["ip"], external_port=started["port"], wallet=miner)
    signer = enrollment["keys"]["miner"]["work"] if enrollment else miner
    served = _tx(transport.serve_axon(netuid, axon, wallet=signer, version=0, protocol=4))
    directory = subnet_graph(transport.chain, netuid, served["height"], served["block"])["neurons"]
    by_hotkey = {row["hotkey"]: row for row in directory}
    hot = enrollment["roster"]["miner"]["hotkey"] if enrollment else started["hotkey"]
    cold = enrollment["roster"]["miner"]["coldkey"] if enrollment else miner.coldkeypub.ss58_address
    participant = by_hotkey[hot]
    uid = participant["uid"]
    endpoint = participant["axon"]
    require(participant["coldkey"] == cold and endpoint and
            (endpoint["ip"], endpoint["port"]) == (started["ip"], started["port"]),
            "finalized directory does not identify the running miner")
    mapped = {}
    binding = None
    if enrollment:
        from stocktensor_identity import ROLES, statement, bind
        rows = enrollment["roster"]
        actors = enrollment["transports"]
        transport_keys = {role: actors[role].hotkey.ss58_address for role in ROLES}
        for role, row in rows.items():
            current = by_hotkey.get(row["hotkey"])
            require(current and current["uid"] == row["uid"] and current["coldkey"] == row["coldkey"],
                    "Silt enrollment changed before worker discovery")
            mapped[row["hotkey"]] = transport_keys[role]
        manifest = statement(transport.chain.genesis, netuid, served["block"], rows, transport_keys)
        keys = {role: enrollment["keys"][role]["work"] for role in ROLES}
        binding = bind(transport.chain.wallet, enrollment["directory"], manifest, keys, actors)
    neurons = []
    for participant in directory:
        key = participant["hotkey"]
        if enrollment and key not in mapped:
            continue
        endpoint = participant["axon"]
        address = f"{endpoint['ip']}:{endpoint['port']}" if endpoint else None
        neurons.append(dict(uid=participant["uid"], hotkey=mapped.get(key, key), endpoint=address,
                            validator_permit=participant["validator_permit"]))
    return uid, served, dict(netuid=netuid, neurons=neurons, directory_block=served["block"]), binding


def replay(bundle):
    """Verify public miner forecasts, bundle signatures and fixture prices without a key or network."""
    return _docker("run", "--pull=never", "--network", "none", "--rm", "-i", "--mount",
                   f"type=bind,src={DRIVER},dst=/driver.py,readonly", IMAGE, "verify",
                   data=json.dumps(bundle), timeout=60)


def _check_request(request, snapshot, uid, miner, validator):
    require(request["sdk"] == "11.1.0" and request["source"] == SOURCE,
            "unexpected Stocktensor revision or Bittensor version")
    require(any(n["hotkey"] == validator and n["validator_permit"] for n in snapshot["neurons"]) and
            any(n["hotkey"] == miner and n["endpoint"] and n["uid"] == uid for n in snapshot["neurons"]),
            "work keys do not match finalized participants")
    bundle = request["bundle"]
    require(request["directoryBlock"] == snapshot["directory_block"] and bundle["netuid"] == snapshot["netuid"] and
            bundle["validator"] == validator and set(bundle["weights"]) == {miner} and
            Decimal(bundle["weights"][miner]) == Decimal(str(request["score"])) > 0,
            "signed bundle belongs to another directory, subnet, validator, miner or weight")
    digest = replay(bundle)
    require(request["validator_hotkey"] == validator and request["miner_hotkey"] == miner and
            request["miner_uid"] == uid and request["weights"] == [[uid, request["score"]]] and
            request["verification"] == digest and request["commitment"] == f"stx1:{bundle['epoch']}:{digest}",
            "Stocktensor weight request disagrees with registered roles, grading or replay")


def _acknowledge(callback_dir, result):
    temp = callback_dir / "weight-result.tmp"
    temp.write_text(json.dumps(result))
    temp.replace(callback_dir / "weight-result.json")


def _submit_while_running(validator_job, validator_out, callback_dir, validate, submit_grade):
    request_file = validator_out / "weight-request.json"
    try:
        deadline = time.monotonic() + 65
        while not request_file.is_file():
            if validator_job.done():
                validator_job.result()
                raise RuntimeError("validator exited before making a weight request")
            require(time.monotonic() < deadline, "validator did not request weights before the deadline")
            time.sleep(.05)
        request = json.loads(request_file.read_text())
        validate(request)
        # One request and exactly one broadcast per rehearsal. A failure after
        # broadcast has an unknown outcome until the node can prove finality.
        grade = submit_grade(request)
        require(grade.get("height", 0) > 0 and all(grade.get(k) for k in ("block", "extrinsic_hash", "tx_id")),
                "Silt returned an incomplete finalized grade receipt")
        _acknowledge(callback_dir, dict(finalized=True, directoryBlock=request["directoryBlock"],
                                        verification=request["verification"], grade=grade))
    except BaseException:
        _acknowledge(callback_dir, dict(finalized=False))
        raise
    validator_job.result()
    observed = json.loads((validator_out / "graded.json").read_text())
    require(observed == dict(**request, grade=grade), "validator did not acknowledge the finalized grade")
    return observed


def historical_worker(transport, netuid, miner_wallet, validator_wallet, *, submit_grade, enrollment=None):
    require(urlparse(transport.chain_endpoint).hostname in ("localhost", "127.0.0.1", "::1"),
            "this rehearsal requires a loopback node")
    network = "silt-stock-" + uuid.uuid4().hex
    miner_container = network + "-miner"
    with tempfile.TemporaryDirectory(prefix="silt-stock-round-") as tmp:
        miner_out, validator_out = Path(tmp).resolve() / "miner", Path(tmp).resolve() / "validator"
        callback_dir = Path(tmp).resolve() / "callback"
        miner_out.mkdir()
        validator_out.mkdir()
        callback_dir.mkdir()
        _docker("network", "create", "--internal", network)
        try:
            _docker("run", "-d", "--name", miner_container, *_args(miner_wallet, network, miner_out),
                    IMAGE, "mine", validator_wallet.hotkey.ss58_address)
            try:
                deadline = time.monotonic() + 45
                started = miner_out / "started.json"
                while not started.is_file():
                    require(time.monotonic() < deadline, "Stocktensor miner did not start")
                    time.sleep(.1)
                uid, served, snapshot, binding = _discover(transport, netuid, miner_wallet, json.loads(started.read_text()), enrollment)
                def validate(request):
                    _check_request(request, snapshot, uid, miner_wallet.hotkey.ss58_address, validator_wallet.hotkey.ss58_address)

                def submit(request):
                    return submit_grade(dict(**request, serve=served))

                with ThreadPoolExecutor(max_workers=1) as pool:
                    job = pool.submit(_docker, "run", "-i", *_args(validator_wallet, network, validator_out),
                                      "--mount", f"type=bind,src={callback_dir},dst=/callback,readonly",
                                      IMAGE, "grade", data=json.dumps(snapshot), timeout=325)
                    result = _submit_while_running(job, validator_out, callback_dir, validate, submit)
            finally:
                _docker("stop", "--time", "2", miner_container)
        finally:
            _docker("network", "rm", network)
    if binding:
        result["transportBinding"] = binding
    return dict(**result, serve=served, commitmentStorage="public off-chain receipt")
