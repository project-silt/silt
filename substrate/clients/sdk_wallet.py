"""Sign locally, submit via standard Substrate RPC, and read finalized Silt receipts."""

import argparse
import getpass
import hashlib
import json
import os
import re
import socket
import subprocess
import sys
import time
import warnings
from http.client import IncompleteRead, InvalidURL
from pathlib import Path
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener

MAX_RPC_RESPONSE_BYTES = 8 * 1024 * 1024
MAX_EXTRINSIC_BYTES = 1024 * 1024
MAX_SDK_VERSION = 42
PQ_SPEC_NAME = "silt-pq"
PQ_SPEC_NAMES = (PQ_SPEC_NAME, "silt-scp-lab")
# Mainnet silt-pq 46 is built with mainnet-scp-v45: the silt-scp-lab v45 feature set under the
# mainnet spec name. Spec 47 is the same plus no block subsidy after block 400,000. List each mainnet SCP version explicitly; a new one must be checked first.
SCP_PQ_VERSIONS = (46, 47)
SCP_ROSTER_STORAGE = "0x3d30ea58d4dd7a2dcbceb236422523573d30ea58d4dd7a2dcbceb23642252357"


def is_subnet_symbol(text):
    return (text != "SILT" and
            re.fullmatch(r"[A-Z][A-Z0-9]{1,11}|SN-[1-9][0-9]{0,8}|-[A-Za-z0-9_-]{11}", text) is not None)

# A finalized block may also contain the dedicated 3 MiB runtime-upgrade
# call, with its compact code length, call and extrinsic envelope.
MAX_BLOCK_ITEM_BYTES = 3 * 1024 * 1024 + 16


def require(ok, message):
    if not ok:
        raise ValueError(message)


def supports_sdk(version, minimum=10):
    return type(version) is int and minimum <= version <= MAX_SDK_VERSION


def supports_runtime(runtime, minimum=10):
    if not isinstance(runtime, dict):
        return False
    version = runtime.get("specVersion")
    if not supports_sdk(version, minimum):
        return False
    if version >= 39:
        return runtime.get("specName") == "silt-scp-lab"
    return runtime.get("specName") == (PQ_SPEC_NAME if version >= 32 else "silt-sdk")


def is_scp_runtime(version):
    """Private SCP lab runtimes, and the mainnet silt-pq runtimes that carry the same SCP rules."""
    if not isinstance(version, dict):
        return False
    return (version.get("specName") == "silt-scp-lab"
            or (version.get("specName") == PQ_SPEC_NAME and version.get("specVersion") in SCP_PQ_VERSIONS))


def supports_bonded_reads(version):
    return (is_scp_runtime(version)
            and version.get("specVersion") in (43, 44, 45, 46, 47) and version.get("transactionVersion") == 1)


def supports_bonded_payment(version, action):
    if not supports_bonded_reads(version) or version["specVersion"] not in (45, 46, 47):
        return False
    if set(action) == {"Transfer"}:
        return True
    paid = action.get("Paid", {})
    if set(action) == {"Paid"} and paid.get("fee") == "Native" and paid.get("call") == "BondScpParticipation":
        return True
    return (set(action) == {"Paid"} and paid.get("fee") == "Native"
            and isinstance(paid.get("call"), dict) and set(paid["call"]) == {"Market"}
            and set(paid["call"]["Market"]) == {"Place"})


def scp_wallet_state(chain, version, block, account):
    """Identify the activated rules and the account's choices at the same immutable block."""
    if not is_scp_runtime(version):
        return dict(active=False, migrated=False, bonded_at=None, attendance_plan=False)
    if version["specVersion"] >= 41:
        from silt_cli_status import Scale
        data = Scale(chain.call("state_call", "SiltScpApi_wallet_state", normalize_hash(bytes(account).hex()), block))
        result = dict(active=data.flag(), migrated=data.flag(), bonded_at=data.optional_height(),
                      attendance_plan=data.flag())
        data.finish()
        return result
    enabled = chain.call("state_getStorage", SCP_ROSTER_STORAGE, block)
    migrated = chain.call("state_getStorage", "0x" + b"silt/private-scp/pow-transition/v1".hex(), block) is not None
    return dict(active=enabled is not None or migrated, migrated=migrated, bonded_at=None, attendance_plan=False)


def require_quantum_recipient(identity, account_dir):
    """Catch known legacy recipients. A bare AccountId32 does not encode a signature scheme."""
    message = "this destination uses a classical key; obtain the recipient's new ML-DSA-65 Silt address"
    require(identity.get("scheme", "").lower() != "sr25519", message)
    account = identity["account"].lower().removeprefix("0x")
    for record in Path(account_dir).glob("*/account.json"):
        if record.parent.name.startswith("."):
            continue
        try:
            entry = json.loads(record.read_text())
        except (OSError, UnicodeError, json.JSONDecodeError):
            continue
        if isinstance(entry, dict) and entry.get("scheme") == "sr25519":
            for field in ("account", "public_key"):
                key = entry.get(field)
                require(not isinstance(key, str) or key.lower().removeprefix("0x") != account, message)


def uid_limits(chain, asset, block, version):
    if version < 17:
        legacy = dict(roster=32, permits=32, weight_targets=32)
        return dict(yuma=legacy, null=legacy, current=legacy if asset is not None else None)
    return chain.query({"UidLimits": {"asset": asset}}, block)


def check_targets(uids, limits):
    require(limits is not None, "subnet has no epoch roster")
    require(len(uids) <= limits["weight_targets"], f"subnet allows at most {limits['weight_targets']} scored targets")
    require(all(uid == 65535 or 0 <= uid < limits["roster"] for uid in uids),
            f"choose a UID below {limits['roster']} or the burn target")


DELEGATION_POOLS = "0x103ee8456b2bd0d2bfa2115482b2ddc44c72016d74b63ae83d79b02efdb5528e"


def blake2_concat(data):
    return hashlib.blake2b(data, digest_size=16).digest() + data


def check_legacy_stake_destination(chain, asset, recipient, block):
    # Older runtimes can enroll a UID before creating its staking ledger.
    # A separate coldkey owns the ledger at the stable operator ID after a hotkey rotation.
    roster = chain.query({"Neurons": {"asset": asset}}, block) or []
    member = next((row for row in roster if recipient in (row["account"], row.get("hotkey"))), None)
    if member is None:
        return  # Historical and non-scoring subnets can also have published staking ledgers.
    from silt_weight_commits import compact
    key = blake2_concat(compact(len(asset)) + bytes(asset)) + blake2_concat(bytes(member["account"]))
    require(chain.call("state_getStorageHash", DELEGATION_POOLS + key.hex(), block) is not None,
            "this registered validator has no staking ledger yet. On this runtime the validator can open it "
            "by publishing its subnet commission before you delegate.")


def normalize_hash(value):
    require(
        isinstance(value, str) and re.fullmatch(r"(?:0x)?[a-fA-F0-9]{64}", value),
        "expected a 32-byte hexadecimal hash",
    )
    return "0x" + value.removeprefix("0x").lower()


def extrinsic_bytes(wire, *, limit=MAX_EXTRINSIC_BYTES):
    # Typed SDK blocks can encode byte arrays in JSON; opaque blocks use 0x hex.
    if isinstance(wire, str):
        require(
            len(wire) <= 2 + 2 * limit and len(wire) % 2 == 0 and re.fullmatch(r"0x[a-fA-F0-9]+", wire),
            "invalid hexadecimal block extrinsic",
        )
        return bytes.fromhex(wire[2:])
    require(
        isinstance(wire, list) and 0 < len(wire) <= limit
        and all(type(b) is int and 0 <= b < 256 for b in wire),
        "invalid byte-array block extrinsic",
    )
    return bytes(wire)


def local(wallet, *args, data=None):
    if len(args) == 2 and hasattr(args[1], "wallet_command"):
        return args[1].wallet_command(wallet, args[0], data)
    if args and args[0] in ("sign", "accept", "steward-sign", "steward-accept", "work-sign") and isinstance(data, dict) and "wallet_password" not in data:
        key = Path(args[1])
        if key.stat().st_size != 32:
            with key.open("rb") as infile:
                if infile.read(8) in (b"SILTSR16", b"SILTML31"):
                    data = {**data, "wallet_password": wallet_password()}
    try:
        proc = subprocess.run(
            [str(wallet), *map(str, args)],
            input=json.dumps(data),
            text=True,
            capture_output=True,
            timeout=30,
        )
    except FileNotFoundError as error:
        raise ValueError(f"wallet helper {wallet!s} is unavailable. Install the matching silt-wallet "
                         "helper or point siltcli --wallet-bin at it.") from error
    if proc.returncode:
        message = proc.stderr.strip()
        if (args and args[0] in ("keygen-encrypted", "protect-legacy", "verify-backup")
                and message.startswith("use keygen") and args[0] not in message):
            raise ValueError(f"wallet helper {wallet!s} does not support {args[0]}. "
                             "Use the silt-wallet from this CLI release with --wallet-bin or SILT_WALLET_BIN.")
        raise ValueError(message or "wallet failed")
    return json.loads(proc.stdout)


def hidden_prompt(label):
    with warnings.catch_warnings():
        warnings.simplefilter("error", getpass.GetPassWarning)
        try:
            return getpass.getpass(label)
        except getpass.GetPassWarning as error:
            raise ValueError("a terminal with hidden input is required") from error
        except EOFError as error:
            raise ValueError("wallet input cancelled") from error


def wallet_password(confirm=False):
    descriptor = os.getenv("SILT_WALLET_PASSWORD_FD")
    if descriptor is not None:
        require(descriptor.isdecimal() and int(descriptor) >= 3,
                "SILT_WALLET_PASSWORD_FD must name an open descriptor other than standard input or output")
        # Each unlock consumes one line. Buffered reads can discard the next unlock's password.
        try:
            with os.fdopen(os.dup(int(descriptor)), "rb", buffering=0) as pipe:
                line = pipe.readline(4 * 4096 + 2)  # Up to 4096 UTF-8 characters and CRLF.
        except (OSError, OverflowError) as error:
            raise ValueError("SILT_WALLET_PASSWORD_FD must refer to an open, readable descriptor") from error
        password = line.removesuffix(b"\n").removesuffix(b"\r").decode("utf-8")
        require(0 < len(password) <= 4096, "expected a wallet password on the supplied descriptor")
        return password
    require(sys.stdin.isatty(), "unlock the wallet from a terminal or provide SILT_WALLET_PASSWORD_FD")
    password = hidden_prompt("Wallet encryption password: ")
    require(password, "a wallet encryption password is required")
    if confirm:
        require(password == hidden_prompt("Confirm wallet encryption password: "), "wallet passwords differ")
    return password


class RpcReplyLost(OSError):
    """The endpoint did not return a complete reply to a request."""


class _LocalOnlyRedirects(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


# A redirect or system proxy could carry a loopback request onto the network.
urlopen = build_opener(ProxyHandler({}), _LocalOnlyRedirects()).open


def _public_rpc(endpoint, body):
    certificate = os.environ.get("SILT_RPC_CERT")
    require(certificate, "Public RPC requires SILT_RPC_CERT from the signed network release.")
    helper = os.environ.get("SILT_PQ_RPC_BIN", "silt-pq-rpc")
    try:
        reply = subprocess.run([helper, "--endpoint", endpoint, "--certificate", certificate],
                               input=body, capture_output=True, timeout=20)
    except FileNotFoundError as error:
        raise ValueError("The installed CLI requires its silt-pq-rpc transport for public endpoints.") from error
    except subprocess.TimeoutExpired as error:
        raise RpcReplyLost("authenticated RPC timed out") from error
    if reply.returncode:
        raise RpcReplyLost("authenticated RPC failed: " + reply.stderr.decode(errors="replace").strip()[:500])
    return reply.stdout


def rpc(endpoint, method, params):
    parsed = urlsplit(endpoint)
    require(parsed.scheme in ("http", "https") and parsed.hostname,
            "use an http:// or https:// node RPC endpoint with --rpc or SILT_RPC")
    require(parsed.path in ("", "/") and not any((parsed.username, parsed.password, parsed.query, parsed.fragment)),
            "Use a root RPC endpoint without credentials, query or fragment.")
    local = parsed.scheme == "http" and parsed.hostname in ("127.0.0.1", "::1", "localhost")
    private_tls = parsed.scheme == "https" and parsed.port and (
        parsed.hostname in ("127.0.0.1", "::1") or parsed.hostname.endswith(".silt-private.test"))
    require(local or private_tls or parsed.scheme == "https" and parsed.port in (None, 443),
            "Public RPC requires a pinned https:// endpoint on port 443.")
    if local and parsed.hostname == "localhost":
        # Use a numeric loopback address even if the host's resolver is misconfigured.
        endpoint = "http://127.0.0.1" + (f":{parsed.port}" if parsed.port else "") + "/"
    req = Request(
        endpoint,
        data=json.dumps(
            {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
        ).encode(),
        headers={"Content-Type": "application/json"},
    )
    read_only = method.startswith(("chain_get", "state_get")) or method in ("state_call", "state_queryStorageAt", "system_chain")
    attempts = 2 if read_only else 1
    for attempt in range(attempts):
        try:
            if local:
                with urlopen(req, timeout=10) as response:
                    raw = response.read(MAX_RPC_RESPONSE_BYTES + 1)
            else:
                origin = f"https://{parsed.netloc}/" if private_tls else f"https://{parsed.hostname}/"
                raw = _public_rpc(origin, req.data)
            break
        except HTTPError as error:
            raise OSError(f"RPC endpoint returned HTTP {error.code} for {method}. Check the endpoint and access settings.") from error
        except InvalidURL as error:
            raise ValueError("invalid RPC URL. Check --rpc or SILT_RPC") from error
        except (IncompleteRead, ConnectionResetError, socket.timeout, TimeoutError, URLError) as error:
            if isinstance(error, URLError) and not isinstance(error.reason, (ConnectionResetError, socket.timeout, TimeoutError)):
                raise
            if attempt + 1 == attempts:
                raise RpcReplyLost(f"no complete RPC reply for {method} ({error})") from error
    require(len(raw) <= MAX_RPC_RESPONSE_BYTES, "RPC response exceeds 8 MiB")
    try:
        reply = json.loads(raw)
    except (json.JSONDecodeError, UnicodeDecodeError) as error:
        raise ValueError(f"RPC endpoint returned invalid JSON for {method}. Check the node's HTTP RPC URL.") from error
    require(
        isinstance(reply, dict) and reply.get("jsonrpc") == "2.0"
        and type(reply.get("id")) in (int, float) and reply["id"] == 1,
        "mismatched RPC response",
    )
    require(("result" in reply) != ("error" in reply), "RPC response must contain exactly one result or error")
    require("error" not in reply, f"{method}: {reply.get('error')}")
    return reply["result"]


def iter_storage_keys(call, block, store, prefix, page_size=64):
    after = None
    while True:
        keys = call("state_getKeysPaged", prefix, page_size, after, block)
        require(isinstance(keys, list) and len(keys) <= page_size and
                all(isinstance(k, str) for k in keys) and keys == sorted(set(keys)) and
                all(k.startswith(prefix) and (after is None or k > after) for k in keys),
                f"invalid storage page for {store}")
        if not keys:
            return
        yield keys
        after = keys[-1]


def storage_values(call, block, store, keys, *, optional=False):
    changes = call("state_queryStorageAt", keys, block)
    require(isinstance(changes, list) and len(changes) == 1 and isinstance(changes[0], dict)
            and changes[0].get("block") == block, "storage block changed")
    pairs = changes[0].get("changes")
    require(isinstance(pairs, list) and len(pairs) == len(keys)
            and all(isinstance(p, (list, tuple)) and len(p) == 2 and isinstance(p[0], str)
                    and (isinstance(p[1], str) or (optional and p[1] is None)) for p in pairs)
            and sorted(k for k, _ in pairs) == sorted(keys),
            f"incomplete storage values for {store}")
    return sorted(pairs)


def iter_storage_pages(call, block, store, prefix, page_size=64):
    """Read ordered, complete storage pages from a single pinned state."""
    for keys in iter_storage_keys(call, block, store, prefix, page_size):
        yield storage_values(call, block, store, keys)


class Chain:
    def __init__(self, wallet, endpoint, genesis, timeout=180, *, signing_account_dir=None):
        self.signing_account_dir = signing_account_dir
        self.wallet, self.endpoint, self.timeout = wallet, endpoint, timeout
        self.genesis = normalize_hash(genesis)
        require(
            self.call("chain_getBlockHash", 0) == self.genesis,
            "unexpected genesis on RPC endpoint",
        )

    def call(self, method, *params):
        return rpc(self.endpoint, method, list(params))

    def head(self, finalized=True):
        if finalized:
            block_hash = self.call("chain_getFinalizedHead")
        else:
            block_hash = self.call("chain_getBlockHash")
        block_hash = normalize_hash(block_hash)
        header = self.call("chain_getHeader", block_hash)
        require(header, "node lacks the requested head header")
        return int(header["number"], 16), block_hash

    def query(self, query, block=None):
        if block is None:
            block = self.head()[1]
        encoded = local(self.wallet, "query-encode", data=query)
        result = self.call("state_call", "SiltApi_holder_query", encoded, block)
        response = local(self.wallet, "query-decode", data=result)
        require("Error" not in response, response.get("Error"))
        key = query if isinstance(query, str) else next(iter(query))
        # Both relay previews return the same SCALE answer variant.
        if key == "CheckMechanismRelay":
            key = "CheckTimedGrade"
        return response[key]

    def require_classical_network(self):
        version = self.call("state_getRuntimeVersion", self.head()[1])
        require(supports_runtime(version, 16) and version["specName"] == "silt-sdk",
                "classical Bittensor keys require a historical silt-sdk network; use an ML-DSA-65 Silt account here")

    def account(self, value):
        if value.startswith("bittensor:"):
            self.require_classical_network()
        identity = local(self.wallet, "decode-address", value)
        directory = getattr(self, "signing_account_dir", None)
        if directory is not None and not value.startswith("bittensor:"):
            require_quantum_recipient(identity, directory)
        return list(bytes.fromhex(identity["account"]))

    def prepare(self, key, action, finalized=True, *, identity=None, snapshot=None):
        """Take every pre-sign quote from one immutable state; expose actual fills and limits."""
        height, block = self.head(finalized) if snapshot is None else snapshot
        version = self.call("state_getRuntimeVersion", block)
        require(
            (supports_runtime(version) or supports_bonded_payment(version, action))
            and type(version.get("transactionVersion")) is int and version["transactionVersion"] == 1,
            "unsupported Silt runtime or transaction version for signing",
        )
        wallet_identity = identity if identity is not None else local(self.wallet, "address", key)
        scheme = wallet_identity.get("scheme", "ml-dsa-65")
        require(isinstance(scheme, str) and scheme.lower() in ("ml-dsa-65", "sr25519"), "unknown signing scheme")
        if scheme.lower() == "sr25519":
            require(version["specName"] not in PQ_SPEC_NAMES, "Silt requires an ML-DSA-65 signing account")
            require("Accept" not in (action.get("Paid", {}).get("call") if isinstance(action.get("Paid", {}).get("call"), dict) else {}).get("Custody", {}),
                    "accept this custody handover with the replacement ML-DSA-65 wallet")
            require(version["specVersion"] >= 16,
                    "Bittensor-key spending requires Silt SDK v16 or newer")
        actor = list(bytes.fromhex(wallet_identity["account"]))
        scp = scp_wallet_state(self, version, block, actor)
        raw_call = action.get("Paid", {}).get("call", {})
        if scp["active"]:
            require("Bond" not in action and "Nominate" not in action, "Native NPoS staking is closed on SCP.")
            if isinstance(raw_call, dict) and "Stake" in raw_call:
                stake = raw_call["Stake"]
                name = stake if isinstance(stake, str) else next(iter(stake))
                require(scp["migrated"] and name in ("UnbondSelf", "UnbondNomination", "Withdraw"),
                        "Native NPoS elections and automatic restaking are closed on SCP.")
        if raw_call == "BondScpParticipation":
            require(scp["bonded_at"] is None,
                    f"This account already holds a permanent 10 SILT bond (since block {scp['bonded_at']}).")
            require(scp["active"] and version["specVersion"] >= 41,
                    "Bonding is not open on this chain yet. On mainnet it opens after block 300,000.")
        if isinstance(raw_call, dict) and isinstance(raw_call.get("RewardBuy"), dict):
            attendance = "ConfigureAttendance" in raw_call["RewardBuy"]
            require(attendance == scp["active"] and (not attendance or version["specVersion"] >= 41),
                    "Purchase plan reward source does not match active consensus.")
        funds = self.query({"Account": {"account": actor}}, block)
        quote = {
            "height": height,
            "block": block,
            "spec_version": version["specVersion"],
            "account": actor,
            "nonce": funds["nonce"],
            "action": action,
        }
        paid = action.get("Paid")
        if paid is None:
            return quote
        fee, call = paid["fee"], paid["call"]
        if call == "BondScpParticipation":
            fee_amount = self.query("Supply", block)["fee"]
            require(fee == "Native" and funds["free"] >= 10_000_000_000 + fee_amount,
                    "Participation requires a permanent 10 SILT bond plus the native network fee.")
            return quote
        delegation = call.get("Delegation", {})
        if 16 <= version["specVersion"] < 36:
            for name, field in (("Stake", "validator"), ("BuyAndStake", "validator"), ("Switch", "to")):
                if name in delegation:
                    action_fields = delegation[name]
                    check_legacy_stake_destination(self, action_fields["asset"], action_fields[field], block)
                    break
        epoch = call.get("Epoch", {})
        endpoint_call = next((name for name in ("ServeAxon", "ServeAxonTls", "ServePrometheus") if name in epoch), None)
        if endpoint_call and supports_runtime(version, 36):
            target = epoch[endpoint_call]
            serving = self.query({"Serving": {"asset": target["asset"], "hotkey": actor}}, block)
            require(serving is not None, "this hotkey is not registered on the subnet")
            metrics = endpoint_call == "ServePrometheus"
            old = serving["prometheus" if metrics else "axon"]
            if old and old[0]:
                require(height + 1 >= old[0] + serving["rate_limit"],
                        f"the next endpoint update is eligible at block {old[0] + serving['rate_limit']}")
            import ipaddress
            ep = target if metrics else target["endpoint"]
            ip = int.from_bytes(bytes(ep["ip"]), "big")
            bits = 32 if ep["ip_type"] == 4 else 128
            loopback = int(ipaddress.ip_address("127.0.0.1" if bits == 32 else "::1"))
            require(ep["ip_type"] in (4, 6) and ip < 2**bits - 1 and ip != loopback and (ip != 0 or not metrics)
                    and 0 < ep["port"] <= 65535, "invalid advertised IP address or port")
        for name in ("SetWeights", "SetWeightsVersioned", "RevealWeights"):
            if name not in epoch:
                continue
            grade = epoch[name]
            require(version["specVersion"] >= 11,
                    "unsupported runtime for subnet weights")
            if version["specVersion"] >= 16:
                policy = self.query({"WeightsVersion": {"asset": grade["asset"]}}, block)
                require(grade.get("version_key", 0) >= policy["minimum"],
                        f"weights version is below the subnet minimum of {policy['minimum']}")
            else:
                require(name == "SetWeights", "versioned weights and manual reveals require SDK v16")
            if name == "RevealWeights":
                uids = grade["uids"]
            else:
                uids = [uid for uid, _ in grade["weights"]]
            check_targets(uids, uid_limits(self, grade["asset"], block, version["specVersion"])["current"])
            break
        supply = self.query("Supply", block)
        base = supply["fee"]
        book_fee = fee.get("Book") if isinstance(fee, dict) else None
        staked_fee = fee.get("StakedBook") if isinstance(fee, dict) else None
        if staked_fee is not None:
            require(version["specVersion"] >= 11,
                    "fees from subnet stake require Silt SDK runtime v11 or later")
            book_fee = staked_fee["limits"]
            withdrawal = call.get("Delegation", {}).get("Withdraw")
            require(withdrawal is not None and withdrawal["asset"] == book_fee["asset"]
                    and withdrawal["validator"] == staked_fee["validator"],
                    "a staked fee must use the asset and validator of the signed withdrawal")
        if book_fee is not None:
            asset = book_fee["asset"]
            q = self.query(
                {
                    "FeeQuote": {
                        "asset": asset,
                        "payer": actor,
                        "min_price": book_fee["min_price"],
                    }
                },
                block,
            )
            if staked_fee is None:
                fee_balance = self.query({"Holding": {"asset": asset, "account": actor}}, block)["balance"]
            else:
                position = self.query({"SubnetPosition": {"asset": asset, "holder": actor,
                                                          "validator": staked_fee["validator"]}}, block)
                fee_balance = position["stake"]
            require(
                q["tokens_sold"] <= min(fee_balance, book_fee["max_tokens"])
                and height < book_fee["valid_until"],
                "fee quote exceeds token balance, signed limit or expiry",
            )
            require(
                book_fee["max_change"] is None
                or q["native_change"] <= book_fee["max_change"],
                "fee quote exceeds signed change ceiling",
            )
            quote["fee_quote"] = {
                **q,
                "ticker": bytes(asset).decode("ascii"),
                "grains_per_token": 10**9,
            }
            if staked_fee is not None:
                amount = withdrawal["amount"]
                net = fee_balance - q["tokens_sold"] if amount is None else amount
                require(amount is None or amount > 0, "withdraw a positive quantity or all")
                gross = net + q["tokens_sold"]
                require(gross <= fee_balance, "withdrawal and fee exceed the staked position")
                require(gross == fee_balance or gross <= position["max_partial"],
                        "partial redemption would exhaust shares; withdraw all instead")
                quote["withdrawal_quote"] = {"asset": asset, "validator": staked_fee["validator"],
                                              "redeemable": fee_balance, "gross_redeemed": gross,
                                              "fee_tokens": q["tokens_sold"], "net_received": net}
        elif fee == "Native":
            require(
                funds["free"] >= base, "insufficient available SILT for the chain fee"
            )
        elif isinstance(fee, dict) and "Grant" in fee:
            grant = self.query(
                {
                    "Grant": {
                        "sponsor": fee["Grant"]["sponsor"],
                        "worker": actor,
                        "nonce": funds["nonce"],
                    }
                },
                block,
            )
            require(
                grant
                and bytes(grant[0]).hex() == local(self.wallet, "hash-call", data=call)
                and height < grant[1],
                "grant missing, expired, or bound to another call",
            )
        subnet_call = call.get("Subnet", {})
        registration = (subnet_call.get("Register") or subnet_call.get("RegisterNetwork")
                        or subnet_call.get("RegisterNamedNetwork") or subnet_call.get("RegisterNetworkWithIdentity"))
        burn = supply.get("next_registration")
        if registration is not None:
            if version["specVersion"] >= 32:
                from silt_cli_status import consensus
                require(consensus(self, block)["pos"], "subnet registration opens after the first finalized staking block")
            named = registration.get("named") or registration
            if version["specVersion"] >= 16 and "id" in named:
                asset = named["id"]
                require(self.query({"Netuid": {"asset": asset}}, block) is None,
                        f"subnet ticker {bytes(asset).decode()} is already registered")
            quote["registration_quote"] = {"burn_grains": burn, "balance_grains": funds["free"]}
        if registration is not None and burn is not None:
            require(burn <= registration["max_burn"],
                    f"next registration burn of {burn} SILT grains exceeds the signed maximum burn")
            available = funds["free"] + quote.get("fee_quote", {}).get("native_change", 0)
            if fee == "Native":
                available -= base
            require(available >= burn,
                    f"next registration burn of {burn} SILT grains exceeds the {available} available after fees")
        if "StartCall" in subnet_call:
            schedule = self.query({"SubnetStartSchedule": subnet_call["StartCall"]}, block)
            require(schedule is not None, "unknown subnet")
            require(schedule["owner"] == actor, "only the subnet owner can start emissions")
            require(not schedule["legacy"], "this subnet already uses the legacy epoch schedule")
            require(schedule["first_emission_block"] is None, "subnet emissions have already started")
            require(height + 1 >= schedule["earliest_start_block"],
                    f"subnet activation opens at block {schedule['earliest_start_block']}")
            quote["start_schedule"] = schedule
        if "BurnedRegister" in subnet_call:
            enroll = subnet_call["BurnedRegister"]
            asset = self.query({"SubnetSymbol": {"netuid": enroll["netuid"]}}, block)
            require(asset is not None, "unknown subnet")
            net = self.query({"Subnet": {"asset": asset}}, block)["subnet"]
            require(net["version"] == enroll["version"], "subnet admission policy version changed")
            neurons = self.query({"Neurons": {"asset": asset}}, block)
            require(neurons is not None, "subnet has no epoch roster")
            require(all(row["hotkey"] != enroll["hotkey"] for row in neurons), "hotkey is already enrolled")
            gate = net["rules"]["admission"]
            charged_asset, cost = "SILT", 0
            if isinstance(gate, dict):
                holding = self.query({"Holding": {"asset": asset, "account": enroll["hotkey"]}}, block)
                if not holding["registered_miner"]:
                    require("Fee" in gate, "the hotkey must first satisfy proof-of-work admission")
                    price = gate["Fee"]
                    cost = price["amount"]
                    require(cost <= enroll["max_burn"], "admission fee exceeds the signed maximum")
                    if price["asset"] == "Silt":
                        available = funds["free"] + quote.get("fee_quote", {}).get("native_change", 0)
                        available -= base if fee == "Native" else 0
                    else:
                        charged_asset = bytes(asset).decode()
                        available = self.query({"Holding": {"asset": asset, "account": actor}}, block)["balance"]
                        if book_fee and book_fee["asset"] == asset:
                            available -= quote["fee_quote"]["tokens_sold"]
                    require(available >= cost, "insufficient coldkey balance for admission after transaction fees")
            quote["admission_quote"] = dict(grains=cost, asset=charged_asset)
        admission = subnet_call.get("RegisterUid")
        if admission is not None:
            asset = admission["id"]
            net = self.query({"Subnet": {"asset": asset}}, block)["subnet"]
            require(net["version"] == admission["version"], "subnet admission policy version changed")
            gate = net["rules"]["admission"]
            if isinstance(gate, dict) and "Fee" in gate:
                holding = self.query({"Holding": {"asset": asset, "account": actor}}, block)
                if not holding["registered_miner"]:
                    price = gate["Fee"]
                    require(price["amount"] <= admission["max_admission"], "admission fee exceeds the signed maximum")
                    quote["admission_quote"] = {
                        "grains": price["amount"],
                        "asset": "SILT" if price["asset"] == "Silt" else bytes(asset).decode(),
                    }
        market = call.get("Market", {})
        if "PathPay" in market or "PathSend" in market:
            strict_send = "PathSend" in market
            path = market["PathSend" if strict_send else "PathPay"]
            q = self.query(
                {
                    ("SendQuote" if strict_send else "PathQuote"): {
                        "payer": actor,
                        "sell": path["sell"],
                        "buy": path["buy"],
                        **({"input": path["input"]} if strict_send else {"min_output": path["min_output"]}),
                        "book_fee": book_fee,
                    }
                },
                block,
            )
            held = self.query(
                {"Holding": {"asset": path["sell"], "account": actor}}, block
            )["balance"]
            charged = (
                quote.get("fee_quote", {}).get("tokens_sold", 0)
                if book_fee and book_fee["asset"] == path["sell"]
                else 0
            )
            require(
                q["input"] <= held - charged
                and (q["input"] == path["input"] and q["output"] >= path["min_output"]
                     if strict_send else q["input"] <= path["max_input"])
                and height < path["valid_until"],
                "path quote exceeds balance, signed input limit or expiry",
            )
            quote["path_quote"] = q
        service = call.get("Service", {})
        if "Buy" in service:
            buy = service["Buy"]
            offer = self.query({"Offer": {"id": buy["offer"]}}, block)
            require(
                offer
                and offer["price"] <= buy["max_price"]
                and height < buy["valid_until"],
                "expired or repriced offer",
            )
            require(offer["provider"] != actor, "buyer must differ from provider")
            require(
                fee != "Service" or offer["sponsorship"] >= 2 * base,
                "insufficient service sponsorship",
            )
            if book_fee is not None and book_fee["asset"] == offer["asset"]:
                available = fee_balance - quote["fee_quote"]["tokens_sold"]
            else:
                available = self.query(
                    {"Holding": {"asset": offer["asset"], "account": actor}}, block
                )["balance"]
            require(available >= offer["price"], "insufficient subnet grains for the invoice after fees")
            quote["invoice"] = {
                "asset": bytes(offer["asset"]).decode(),
                "grains": offer["price"],
                "grains_per_token": 10**9,
            }
        elif "Deliver" in service or "Refund" in service:
            delivering = "Deliver" in service
            order = service["Deliver" if delivering else "Refund"]["order"]
            purchase = self.query({"Purchase": {"id": order}}, block)
            require(purchase is not None, "purchase is closed or unknown")
            # The earliest inclusion is the child of the quoted block.
            if delivering:
                require(actor == purchase["provider"], "only the provider can deliver")
                require(height < purchase["deadline"], "delivery window expired")
                require(fee != "Service", "service sponsorship unavailable for delivery")
            else:
                require(actor == purchase["buyer"], "only the buyer can refund")
                require(height >= purchase["deadline"], "refund unavailable before the deadline passes")
                covered = purchase["refund_fee"] >= base if version["specVersion"] >= 38 else purchase["refund_fee"] == base
                require(fee != "Service" or covered, "no reserved refund fee")
        return quote

    def submit(self, signed):
        require(
            normalize_hash(signed["genesis"]) == self.genesis,
            "signed transaction belongs to another chain",
        )
        try:
            tx_hash = self.call("author_submitExtrinsic", signed["extrinsic"])
        except RpcReplyLost as error:
            raise RpcReplyLost(f"submission status unknown for {signed['extrinsic_hash']}: {error}") from error
        require(
            tx_hash == signed["extrinsic_hash"],
            "returned extrinsic hash disagrees with signed bytes",
        )
        return tx_hash

    def wait(self, signed, since, finalized=True, parent=None):
        wanted = extrinsic_bytes(signed["extrinsic"])
        require(
            "0x" + hashlib.blake2b(wanted, digest_size=32).hexdigest()
            == normalize_hash(signed["extrinsic_hash"]),
            "signed extrinsic hash differs from its bytes",
        )
        deadline = time.monotonic() + self.timeout
        timeout_message = f"timed out waiting for inclusion of {signed['extrinsic_hash']}"
        height = since + 1
        while time.monotonic() < deadline:
            try:
                top, tip = self.head(finalized)
                if finalized and height <= top:
                    # Pin every new height to the reported finality head. A best-chain
                    # height index may be missing or point to a different fork.
                    finalized_path = [tip]
                    for n in range(top, height, -1):
                        if time.monotonic() >= deadline:
                            raise TimeoutError(timeout_message)
                        header = self.call("chain_getHeader", finalized_path[-1])
                        require(header and int(header["number"], 16) == n, "missing or inconsistent finalized header")
                        finalized_path.append(normalize_hash(header["parentHash"]))
                # Mining can replace an already scanned block or even the preview
                # parent. Resume at the shared ancestor of the provisional suffix.
                if not finalized:
                    while parent and self.call("chain_getBlockHash", height - 1) != parent:
                        require(
                            time.monotonic() < deadline and height > 1,
                            "could not locate a shared mining history",
                        )
                        old = self.call("chain_getHeader", parent)
                        require(
                            old,
                            "node pruned a mining header needed to locate the transaction",
                        )
                        parent, height = old["parentHash"], height - 1
                while height <= top and time.monotonic() < deadline:
                    block_hash = finalized_path.pop() if finalized else self.call("chain_getBlockHash", height)
                    if not block_hash:
                        break
                    block = self.call("chain_getBlock", block_hash)
                    require(block, f"node lacks requested block {height}")
                    header = block["block"]["header"]
                    if finalized:
                        require(int(header["number"], 16) == height and
                                (parent is None or header["parentHash"] == parent),
                                "block body disagrees with finalized ancestry")
                    elif parent and header["parentHash"] != parent:
                        break
                    if any(extrinsic_bytes(item, limit=MAX_BLOCK_ITEM_BYTES) == wanted for item in block["block"]["extrinsics"]):
                        receipt = self.query(
                            {"Receipt": {"tx": list(bytes.fromhex(signed["tx_id"]))}},
                            block_hash,
                        )
                        return {
                            "height": height,
                            "block": block_hash,
                            "finalized": finalized,
                            "receipt": receipt,
                            "tx_id": signed["tx_id"],
                            "extrinsic_hash": signed["extrinsic_hash"],
                        }
                    parent, height = block_hash, height + 1
            except RpcReplyLost:
                # Resume from the first uninspected height, even if just its receipt read failed.
                # Rebuild the path from the current head on the next poll in case mining forked.
                pass
            time.sleep(0.35)
        raise TimeoutError(timeout_message)

    def send(self, key, action, finalized=True, expected_nonce=None):
        preview = self.prepare(key, action, finalized)
        if expected_nonce is not None:
            require(preview["nonce"] == expected_nonce, "account nonce changed")
        return self.send_prepared(key, action, preview, finalized)

    def send_prepared(self, key, action, preview, finalized=True, wait_for_receipt=True):
        require(preview["action"] == action, "transaction differs from preflight")
        if preview["spec_version"] >= 32:
            signer = local(self.wallet, "address", key)
            require(signer.get("scheme", "ml-dsa-65").lower() == "ml-dsa-65"
                    and bytes.fromhex(signer["account"]) == bytes(preview["account"]),
                    "select the same ML-DSA-65 account used for the preview")
        signed = local(
            self.wallet,
            "sign",
            key,
            data={"genesis": self.genesis, "nonce": preview["nonce"], "action": action},
        )
        return self.submit_prepared(signed, preview, finalized, wait_for_receipt)

    def submit_prepared(self, signed, preview, finalized=True, wait_for_receipt=True):
        require(normalize_hash(signed["account"])[2:] == bytes(preview["account"]).hex()
                and signed["nonce"] == preview["nonce"], "signed account or nonce differs from preflight")
        try:
            self.submit(signed)
        except RpcReplyLost:
            if not wait_for_receipt:
                raise
            # The node may already have the bytes. Look for the signed hash without submitting again.
        if not wait_for_receipt:
            return {"state": "submitted", "extrinsic_hash": signed["extrinsic_hash"],
                    "tx_id": signed["tx_id"], "preflight": preview}
        record = self.wait(signed, preview["height"], finalized, preview["block"])
        require(
            record["receipt"] is not None,
            "included SDK transaction has no runtime receipt",
        )
        receipt = record["receipt"]
        require(
            receipt["account"] == preview["account"]
            and receipt["nonce"] == preview["nonce"],
            "runtime receipt identifies a different signer or nonce",
        )
        reason = receipt["error"]
        require(
            reason is None,
            f"charged dispatch failure at {record['block']}: {bytes(reason or []).decode()}",
        )
        return {**record, "preflight": preview}

    def fund_or_use_grant(self, key, request, sponsor=None):
        """Sponsor one committed call, or let the designated holder redeem it."""
        require(normalize_hash(request.get("genesis")) == self.genesis, "fee request belongs to another chain")
        worker = request.get("account")
        require(isinstance(worker, list) and len(worker) == 32
                and all(type(b) is int and 0 <= b < 256 for b in worker), "invalid worker account")
        nonce, expires, call = (request.get(field) for field in ("nonce", "expires", "call"))
        require(type(nonce) is int and nonce >= 0 and type(expires) is int and isinstance(call, dict),
                "invalid fee request terms")
        digest = normalize_hash(local(self.wallet, "hash-call", data=call))
        require(digest == normalize_hash(request.get("call_hash")), "call differs from fee request")
        height, block = self.head()
        require(height < expires and self.query({"Account": {"account": worker}}, block)["nonce"] == nonce,
                "request expired or worker nonce changed")
        if sponsor is None:
            grant = {"Grant": {"worker": worker, "nonce": nonce, "expires": expires,
                               "call_hash": list(bytes.fromhex(digest[2:]))}}
            return self.send(key, {"Paid": {"fee": "Native", "call": grant}})
        signer = local(self.wallet, "address", key)["account"]
        require(bytes(worker).hex() == signer, "fee request belongs to a different worker")
        return self.send(key, {"Paid": {"fee": {"Grant": {"sponsor": self.account(sponsor)}}, "call": call}},
                         expected_nonce=nonce)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--wallet", default="silt-wallet")
    p.add_argument("--rpc", default="http://127.0.0.1:9944")
    p.add_argument("--genesis", required=True)
    p.add_argument("--timeout", type=int, default=180)
    sub = p.add_subparsers(dest="command", required=True)
    query = sub.add_parser("query")
    query.add_argument("input", type=Path)
    query.add_argument("--at")
    for name in ("preview", "send"):
        cmd = sub.add_parser(name)
        cmd.add_argument("key", type=Path)
        cmd.add_argument("input", type=Path)
        cmd.add_argument(
            "--mined",
            action="store_true",
            help="use the provisional mining tip before the first checkpoint",
        )
    for name in ("grant", "use-grant"):
        cmd = sub.add_parser(name)
        cmd.add_argument("key", type=Path, help="your own signing key")
        cmd.add_argument("input", type=Path, help="the checked fee request from sdk_round.py")
        if name == "use-grant":
            cmd.add_argument("--sponsor", required=True, help="sponsor's prefix-42 address or hex account")
    a = p.parse_args()
    chain = Chain(a.wallet, a.rpc, a.genesis, a.timeout)
    data = json.loads(a.input.read_bytes())
    if a.command == "query":
        answer = chain.query(data, normalize_hash(a.at) if a.at else None)
    elif a.command == "preview":
        answer = chain.prepare(a.key, data, not a.mined)
    elif a.command in ("grant", "use-grant"):
        answer = chain.fund_or_use_grant(a.key, data, getattr(a, "sponsor", None))
    else:
        answer = chain.send(a.key, data, not a.mined)
    print(json.dumps(answer, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, TimeoutError) as err:
        sys.exit(str(err))
