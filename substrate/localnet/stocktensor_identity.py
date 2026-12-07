"""Bind the two Stocktensor HTTP keys to enrolled Silt work keys for one directory snapshot."""
import hashlib
import json

from sdk_wallet import local, require
from silt_work import WorkChannel

ROLES = ("miner", "validator")
DOMAIN = "Silt Stocktensor transport enrollment v1"


def encoded(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode("ascii")


def statement(genesis, netuid, block, roles, transport_keys):
    return dict(domain=DOMAIN, genesis=genesis, netuid=netuid, directoryBlock=block,
                roles={role: dict(uid=roles[role]["uid"], workAddress=roles[role]["hotkey"],
                                  transportAddress=transport_keys[role]) for role in ROLES})


def bind(wallet, directory, expected, work_keys, transports):
    """Both roles acknowledge the same directory using their worker and Silt keys."""
    job = encoded(expected)
    signatures = {role: transports[role].hotkey.sign(job).hex() for role in ROLES}
    result = encoded(signatures)
    accounts = {role: local(wallet, "address", key)["account"] for role, key in work_keys.items()}
    channels = {role: WorkChannel(directory / (role + ".sqlite"), expected["genesis"],
                                  expected["netuid"], accounts["validator"], accounts["miner"], wallet)
                for role in ROLES}
    request = channels["validator"].issue(work_keys["validator"], job, lifetime=300)
    channels["miner"].accept_job(request, job)
    reply = channels["miner"].answer(work_keys["miner"], request, job, result)
    channels["validator"].accept_answer(reply, result)
    evidence = dict(statement=expected, signatures=signatures, request=request, reply=reply)
    verify(wallet, expected, evidence)
    return evidence


def verify(wallet, expected, evidence):
    """Offline signature replay against caller-supplied enrollment, independent of wall clock."""
    from bittensor_wallet import Keypair
    require(evidence["statement"] == expected, "transport binding differs from the finalized roster")
    roles = expected["roles"]
    require(len({roles[r][k] for r in ROLES for k in ("workAddress", "transportAddress")}) == 4
            and roles["miner"]["uid"] != roles["validator"]["uid"], "worker identities must be distinct")
    accounts = {r: local(wallet, "decode-address", roles[r]["workAddress"])["account"] for r in ROLES}
    job = encoded(expected)
    signatures = evidence["signatures"]
    require(set(signatures) == set(ROLES) and
            all(Keypair(ss58_address=roles[r]["transportAddress"]).verify(job, bytes.fromhex(signatures[r]))
                for r in ROLES), "invalid Stocktensor transport signatures")
    request, reply = evidence["request"], evidence["reply"]
    msg = request["message"]
    require(msg["validator"] == accounts["validator"] and msg["miner"] == accounts["miner"]
            and msg["genesis"] == expected["genesis"].removeprefix("0x") and msg["netuid"] == expected["netuid"]
            and msg["job_sha256"] == hashlib.sha256(job).hexdigest() and msg["result_sha256"] is None
            and reply["message"] == {**msg, "result_sha256": hashlib.sha256(encoded(signatures)).hexdigest()},
            "enrollment signatures cover a different directory")
    for packet in (request, reply):
        local(wallet, "work-verify", data=packet)
