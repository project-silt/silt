"""Rehearse stock Bittensor Axon/Dendrite work on a private Docker network with a Silt directory."""
import asyncio
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace
from typing import ClassVar, Optional
from unittest.mock import patch
from urllib.parse import urlparse
import uuid


def _require(condition, message):
    if not condition:
        raise ValueError(message)


def _proof(challenge, terms, answer, validator, miner):
    return json.dumps(["Silt VectorSum v1", challenge, terms, answer, validator, miner],
                      separators=(",", ":")).encode()


def _synapse_type():
    import bittensor as bt

    class VectorSum(bt.Synapse):
        required_hash_fields: ClassVar[tuple] = ("challenge", "terms")
        challenge: str = ""
        terms: list[int] = []
        answer: Optional[int] = None
        answer_signature: str = ""
        signed_request: str = ""

    return VectorSum


def verify_work(work, challenge, miner, validator):
    """Replay the public work evidence using independent wallet instances."""
    from bittensor_wallet import Keypair
    _require(work["challenge"] == challenge and work["miner"] == miner and work["validator"] == validator,
             "signed work belongs to different participants or assignment")
    terms = [3, -5, int(challenge[-4:], 16)]
    _require(work["terms"] == terms and work["answer"] == sum(terms), "replayed miner grade differs")
    digest = _synapse_type()(challenge=challenge, terms=terms).body_hash
    request = work["request"]
    parts = request["message"].split(".")
    _require(len(parts) == 5 and parts[0].isdigit() and parts[1:3] == [validator, miner]
             and parts[4] == digest == request["body_hash"], "request does not bind the assigned task")
    _require(Keypair(ss58_address=validator).verify(request["message"], request["signature"]), "invalid validator signature")
    proof = _proof(challenge, terms, work["answer"], validator, miner)
    _require(Keypair(ss58_address=miner).verify(proof, bytes.fromhex(work["answer_signature"])), "invalid miner signature")


def _worker(role, output):
    # Only the worker image needs the optional, stock Bittensor SDK.
    import bittensor as bt
    from bittensor.utils import networking
    from bittensor_wallet import Keypair, Wallet
    from importlib.metadata import version

    VectorSum = _synapse_type()
    wallet = Wallet(name="practice", hotkey="worker", path="/keys")
    address = wallet.hotkey.ss58_address
    ip = socket.gethostbyname(socket.gethostname())
    if role == "mine":
        validator = sys.argv[2]
        async def forward(synapse: VectorSum) -> VectorSum:
            _require(synapse.dendrite.hotkey == validator and len(synapse.terms) == 3, "unexpected assigned work")
            req = synapse.dendrite
            message = f"{req.nonce}.{validator}.{address}.{req.uuid}.{synapse.body_hash}"
            _require(Keypair(ss58_address=validator).verify(message, req.signature), "invalid signed request")
            synapse.signed_request = message
            synapse.answer = sum(synapse.terms)
            body = _proof(synapse.challenge, synapse.terms, synapse.answer, validator, address)
            synapse.answer_signature = wallet.hotkey.sign(body).hex()
            return synapse

        axon = bt.Axon(wallet=wallet, ip=ip, external_ip=ip, port=8091, external_port=8091)
        axon.fast_config.host = ip
        axon.attach(forward_fn=forward)
        axon.start()
        try:
            deadline = time.monotonic() + 10
            while not axon.fast_server.started:
                _require(time.monotonic() < deadline, "private miner did not start")
                time.sleep(0.02)
            info = axon.info()
            ready = {"endpoint": {k: getattr(info, k) for k in ("ip", "port", "ip_type", "hotkey", "coldkey", "version", "protocol")},
                     "bittensor": version("bittensor")}
            new = output / "started.tmp"
            new.write_text(json.dumps(ready))
            new.rename(output / "started.json")
            while True:
                time.sleep(60)
        finally:
            axon.stop()
    else:
        job = json.load(sys.stdin)
        target = bt.AxonInfo(**job["endpoint"])
        challenge = job["challenge"]
        terms = [3, -5, int(challenge[-4:], 16)]
        async def request():
            # Disable public IP discovery. Axon and Dendrite have distinct private IPs.
            with patch.object(networking, "get_external_ip", return_value=ip):
                dendrite = bt.Dendrite(wallet=wallet)
            try:
                return await dendrite.call(target, VectorSum(challenge=challenge, terms=terms),
                                           timeout=10, deserialize=False)
            finally:
                await dendrite.aclose_session()

        answer = asyncio.run(request())
        miner = target.hotkey
        _require(answer.is_success and answer.axon.hotkey == miner and answer.dendrite.hotkey == address,
                 f"miner did not return work: {answer.dendrite.status_code} {answer.dendrite.status_message}")
        _require(answer.challenge == challenge and answer.terms == terms and answer.answer == sum(terms), "incorrect miner output")
        req = answer.dendrite
        message = f"{req.nonce}.{address}.{miner}.{req.uuid}.{answer.body_hash}"
        _require(answer.signed_request == message and Keypair(ss58_address=address).verify(message, req.signature),
                 "invalid recorded validator request")
        signature = bytes.fromhex(answer.answer_signature)
        _require(Keypair(ss58_address=miner).verify(_proof(challenge, terms, answer.answer, address, miner), signature),
                 "miner signature does not match the graded answer")
        result = dict(challenge=challenge, terms=terms, answer=answer.answer, miner=miner, validator=address,
                      request=dict(message=message, signature=req.signature, body_hash=answer.body_hash),
                      answer_signature=answer.answer_signature, bittensor=version("bittensor"))
        (output / "graded.json").write_text(json.dumps(result))


def _docker(*args, data=None, timeout=45):
    return subprocess.run(["docker", *map(str, args)], input=data, text=True,
                          stdout=subprocess.PIPE, check=True, timeout=timeout).stdout.strip()


def _worker_args(wallet, network, output):
    # The isolated worker only gets its own operational key and its public owner address.
    return ["--network", network, "--mount", f"type=bind,src={Path(__file__).resolve()},dst=/work.py,readonly",
            "--mount", f"type=bind,src={output},dst=/receipt",
            "--mount", f"type=bind,src={Path(wallet.hotkey_file.path).resolve()},dst=/keys/practice/hotkeys/worker,readonly",
            "--mount", f"type=bind,src={Path(wallet.coldkeypub_file.path).resolve()},dst=/keys/practice/coldkeypub.txt,readonly",
            "--entrypoint", "python", "-e", "PYTHONDONTWRITEBYTECODE=1"]


def _work(miner_wallet, validator_wallet, discover, worker_image):
    network = "silt-work-" + uuid.uuid4().hex
    miner = network + "-miner"
    _docker("network", "create", "--internal", network)
    try:
        with tempfile.TemporaryDirectory(prefix="silt-private-work-") as temp:
            root = Path(temp).resolve()
            miner_output, validator_output = root / "miner", root / "validator"
            miner_output.mkdir()
            validator_output.mkdir()
            _docker("run", "--pull=never", "--rm", "-d", "--name", miner, *_worker_args(miner_wallet, network, miner_output),
                    worker_image, "/work.py", "mine", validator_wallet.hotkey.ss58_address)
            try:
                deadline = time.monotonic() + 25
                while not (miner_output / "started.json").exists():
                    if time.monotonic() > deadline:
                        raise RuntimeError("the isolated Bittensor miner did not report ready")
                    time.sleep(0.05)
                started = json.loads((miner_output / "started.json").read_text())
                target, challenge, directory = discover(started["endpoint"])
                wire = {k: getattr(target, k) for k in ("ip", "port", "version", "ip_type", "hotkey", "coldkey", "protocol")}
                _require(wire == started["endpoint"], "on-chain endpoint differs from the running Axon")
                _docker("run", "--pull=never", "--rm", "-i", *_worker_args(validator_wallet, network, validator_output),
                        worker_image, "/work.py", "grade", data=json.dumps({"endpoint": wire, "challenge": challenge}))
                work = json.loads((validator_output / "graded.json").read_text())
                verify_work(work, challenge, miner_wallet.hotkey.ss58_address, validator_wallet.hotkey.ss58_address)
                return dict(work=work, endpoint=wire, score=1, **directory)
            finally:
                _docker("stop", "--time", "2", miner)
    finally:
        _docker("network", "rm", network)


def _tx(result):
    receipt = result.receipt
    _require(bool(result) and receipt["finalized"] and receipt["receipt"]["error"] is None,
             "subnet transaction did not finalize successfully")
    return {k: receipt[k] for k in ("tx_id", "block", "height", "extrinsic_hash")}


def run_axon_work(subtensor, netuid, miner_wallet, validator_wallet, *, submit_weights=True, fee="Native", worker_image=None):
    """Advertise, discover, query, grade, then optionally publish the measured weights."""
    _require(urlparse(subtensor.chain_endpoint).hostname in ("127.0.0.1", "::1", "localhost"),
             "the rehearsal requires a local Silt endpoint")
    image = worker_image or os.environ.get("SILT_BITTENSOR_WORKER_IMAGE", "silt-bittensor-worker:10.3.0")
    def discover(endpoint):
        axon = SimpleNamespace(external_ip=endpoint["ip"], external_port=endpoint["port"], wallet=miner_wallet)
        tx = _tx(subtensor.serve_axon(netuid, axon, version=endpoint["version"], protocol=endpoint["protocol"], fee=fee))
        graph = subtensor.metagraph(netuid, block=tx["height"])
        uid = graph.hotkeys.index(miner_wallet.hotkey.ss58_address)
        _require(graph.coldkeys[uid] == miner_wallet.coldkeypub.ss58_address, "directory coldkey differs from enrolled owner")
        return graph.axons[uid], tx["block"], dict(miner_uid=uid, serve=tx)

    result = _work(miner_wallet, validator_wallet, discover, image)
    if submit_weights:
        uid = result["miner_uid"]
        tx = _tx(subtensor.set_weights(validator_wallet, netuid, [uid], [result["score"]], fee=fee))
        graph = subtensor.metagraph(netuid, lite=False, block=tx["height"])
        validator_uid = graph.hotkeys.index(validator_wallet.hotkey.ss58_address)
        _require(graph.validator_permit[validator_uid] and graph.W[validator_uid, uid] == 1,
                 "finalized weight differs from the checked grade")
        result.update(validator_uid=validator_uid, weights=tx)
    return result


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--verify-receipt":
        receipt = json.loads(Path(sys.argv[2]).read_text())
        result, roles = receipt["work"], receipt["roles"]
        verify_work(result["work"], result["serve"]["block"], roles["miner"]["hotkey"], roles["validator"]["hotkey"])
        print(f"Verified both work signatures for miner UID {result['miner_uid']} at block {result['serve']['height']}.")
    elif len(sys.argv) > 1 and sys.argv[1] in ("mine", "grade"):
        _worker(sys.argv[1], Path("/receipt"))
    else:
        sys.exit("usage: compat_axon.py --verify-receipt RECEIPT.json")
