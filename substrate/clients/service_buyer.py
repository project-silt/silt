"""Buy, authenticate, accept, or refund a SILT echo-service order."""

import fcntl
import json
import os
import tempfile
import time
from pathlib import Path
from service_common import (
    IO_TIMEOUT,
    TERMS,
    Wallet,
    decoded,
    digest,
    encoded,
    http_json,
    invoke,
    object_id,
    parser,
    read_file,
    require,
)


def save_json(path, record):
    with path.open("x") as out:
        json.dump(record, out)


def buy(w, a):
    require(not a.record.exists(), "choose a fresh order record path")
    _, offer = w.row("offers", a.offer)
    require(bytes(offer["terms"]) == digest(TERMS), "unrecognized echo terms")
    require(
        bytes(offer["endpoint"]).decode() == a.endpoint,
        "endpoint differs from the pinned origin",
    )
    require(
        bytes(offer["asset"]).decode() == a.asset,
        "offered asset differs from requested ticker",
    )
    commitment = digest(read_file(a.request))
    receipt = w.paid(
        {
            "Buy": {
                "offer": object_id(a.offer),
                "request": list(commitment),
                "max_price": a.max_price_grains,
                "valid_until": a.valid_until,
            }
        },
        "Service",
    )
    record = {
        "genesis": w.genesis,
        "buyer": w.account,
        "provider": bytes(offer["provider"]).hex(),
        "offer": a.offer,
        "order": w.id(receipt["nonce"], "order"),
        "request": commitment.hex(),
        "endpoint": a.endpoint,
        "purchase": receipt,
    }
    save_json(a.record, record)
    return record


def order(w, record):
    require(
        record["genesis"] == w.genesis and record["buyer"] == w.account,
        "record belongs to a different wallet or genesis",
    )
    height, p = w.row("purchases", record["order"])
    require(
        bytes(p["provider"]).hex() == record["provider"]
        and bytes(p["buyer"]).hex() == w.account
        and bytes(p["request"]).hex() == record["request"]
        and bytes(p["offer"]).hex() == record["offer"],
        "local order does not match finalized purchase",
    )
    return height, p


def download(w, a, r):
    require(
        not a.file.exists() and not a.attestation.exists(),
        "choose fresh delivery paths",
    )
    height, p = order(w, r)
    require(height < p["deadline"], "delivery window ended")
    request = read_file(a.request)
    require(
        digest(request).hex() == r["request"],
        "request file differs from signed purchase",
    )
    endpoint = r["endpoint"]
    challenge = http_json(endpoint, "/challenge", {"order": r["order"]})["challenge"]
    vote = w.run(
        "access",
        "--key",
        w.args.key,
        "--genesis",
        w.args.genesis,
        "--order",
        r["order"],
        "--challenge",
        challenge,
    )
    packet = http_json(
        endpoint,
        "/file",
        {
            "order": r["order"],
            "challenge": challenge,
            "authorization": vote,
            "request": encoded(request),
        },
    )
    file = decoded(packet["file"])
    require(
        packet["order"] == r["order"] and file == request,
        "delivery differs from the signed echo request",
    )
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "artifact"
        path.write_bytes(file)
        w.run(
            "verify-file",
            "--genesis",
            w.args.genesis,
            "--order",
            r["order"],
            "--provider",
            r["provider"],
            "--attestation",
            json.dumps(packet["attestation"]),
            "--file",
            path,
        )
    with a.file.open("xb") as out:
        out.write(file)
    save_json(a.attestation, packet["attestation"])
    return {
        "order": r["order"],
        "sha384": digest(file).hex(),
        "authenticated_bytes": len(file),
    }


def remember_settlement(path, notice):
    # A crash cannot leave a partially written acknowledgement at the public path.
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False, mode="w") as tmp:
        tmp_path = Path(tmp.name)
        try:
            json.dump(notice, tmp)
            tmp.flush()
            os.fsync(tmp.fileno())
            os.replace(tmp_path, path)
        finally:
            tmp_path.unlink(missing_ok=True)
    folder = os.open(path.parent, os.O_RDONLY)
    try:
        os.fsync(folder)
    finally:
        os.close(folder)


def accept(w, a, r):
    require(
        r["genesis"] == w.genesis and r["buyer"] == w.account,
        "record belongs to a different wallet or genesis",
    )
    result = digest(read_file(a.file)).hex()
    require(result == r["request"], "altered local echo file")
    verify = [
        "--genesis",
        w.args.genesis,
        "--order",
        r["order"],
        "--provider",
        r["provider"],
        "--attestation",
        a.attestation.read_text(),
        "--file",
        a.file,
    ]
    path = a.record.with_name(a.record.name + ".settlement.json")
    # Simultaneous retries from this order file share one provider request.
    with a.record.open("rb") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if path.exists():
            notice = json.loads(path.read_text())
            require(
                notice["genesis"] == w.genesis and notice["order"] == r["order"],
                "saved settlement belongs to another order",
            )
            w.run("verify-file", *verify)
        else:
            height, purchase = order(w, r)
            require(height < purchase["deadline"], "delivery window ended")
            proof = w.run("accept-file", "--key", w.args.key, *verify)
            ack = http_json(
                r["endpoint"],
                "/settle",
                {"order": r["order"], "acceptance": proof["vote"]},
                timeout=w.args.timeout + IO_TIMEOUT,
            )
            require(
                type(ack["height"]) is int
                and r["purchase"]["height"] <= ack["height"] <= purchase["deadline"],
                "provider returned an invalid settlement height",
            )
            object_id(ack["tx"])
            notice = {
                "genesis": w.genesis,
                "order": r["order"],
                "height": ack["height"],
                "tx": ack["tx"],
            }
            remember_settlement(path, notice)

    block, tx = notice["height"], notice["tx"]
    stop = time.monotonic() + w.args.timeout
    while w.height() < block:
        if time.monotonic() >= stop:
            raise TimeoutError(
                f"waiting for local finality at {block} for {tx}; saved in {path}; repeat accept to verify"
            )
        time.sleep(0.25)
    receipt = w.run("receipt", "--port", w.args.port, "--height", block, "--tx-id", tx)
    require(
        receipt["receipt"]["error"] is None
        and bytes(receipt["receipt"]["account"]).hex() == r["provider"],
        "provider submission did not succeed",
    )
    oid = object_id(r["order"])
    previous = w.get(f"/economy/{block - 1}")["purchases"]
    after = w.get(f"/economy/{block}")["purchases"]
    require(
        any(
            i == oid
            and bytes(p["provider"]).hex() == r["provider"]
            and bytes(p["buyer"]).hex() == w.account
            and bytes(p["request"]).hex() == result
            and bytes(p["offer"]).hex() == r["offer"]
            and block <= p["deadline"]
            for i, p in previous
        )
        and all(i != oid for i, _ in after),
        "settlement did not close the authenticated purchase",
    )
    return {
        "order": r["order"],
        "sha384": result,
        "height": block,
        "block_hash": receipt["block_hash"],
        "tx": tx,
    }


def refund(w, r):
    height, p = order(w, r)
    stop = time.monotonic() + w.args.timeout
    while height <= p["deadline"]:
        require(time.monotonic() < stop, "timed out waiting for refund eligibility")
        time.sleep(0.25)
        height = w.height()
    return w.paid({"Refund": {"order": object_id(r["order"])}}, "Service")


def main():
    p = parser(__doc__)
    commands = p.add_subparsers(dest="command", required=True)
    purchase = commands.add_parser("buy")
    for opt in ("offer", "endpoint", "asset"):
        purchase.add_argument("--" + opt, required=True)
    for opt in ("max-price-grains", "valid-until"):
        purchase.add_argument("--" + opt, type=int, required=True)
    purchase.add_argument("--request", type=Path, required=True)
    purchase.add_argument("--record", type=Path, required=True)
    for verb in ("download", "accept", "refund"):
        sub = commands.add_parser(verb)
        sub.add_argument("--record", type=Path, required=True)
        if verb != "refund":
            sub.add_argument("--file", type=Path, required=True)
            sub.add_argument("--attestation", type=Path, required=True)
        if verb == "download":
            sub.add_argument("--request", type=Path, required=True)
    a = p.parse_args()
    w = Wallet(a)
    if a.command == "buy":
        result = buy(w, a)
    else:
        r = json.loads(a.record.read_text())
        if a.command == "refund":
            result = refund(w, r)
        elif a.command == "download":
            result = download(w, a, r)
        else:
            result = accept(w, a, r)
    print(json.dumps(result))


if __name__ == "__main__":
    invoke(main)
