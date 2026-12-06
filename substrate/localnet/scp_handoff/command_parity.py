"""Exercise the installed CLI routes against an independently finalizing v42 private SDK."""

from contextlib import ExitStack
import gzip
import hashlib
import json
import shutil
import subprocess
import sys
import time
import ssl

from browser_flow import CARRIER, ENDPOINT, ROOT
from native_handoff import save


def exercise_commands(args, out, work, observers, recover=None, resume=None):
    node = observers.nodes[0]

    def rpc(method, *params):
        return observers.rpc(node, method, *params)

    def docker(*args, data=None):
        result = subprocess.run(
            ["docker", *map(str, args)],
            text=True,
            input=data,
            capture_output=True,
            timeout=160,
        )
        if result.returncode:
            raise RuntimeError((result.stderr or result.stdout)[-1800:])
        return result.stdout.strip()

    block = rpc("chain_getFinalizedHead")
    version = rpc("state_getRuntimeVersion", block)
    if (version["specName"], version["specVersion"], version["transactionVersion"]) != (
        "silt-scp-lab",
        42,
        1,
    ):
        raise ValueError("unexpected private chain")
    genesis = rpc("chain_getBlockHash", 0)
    wire = bytes.fromhex(
        rpc("state_call", "Metadata_metadata_at_version", "0x0f000000", block)[2:]
    )
    (out / "metadata-v15.scale.gz").write_bytes(gzip.compress(wire, mtime=0))
    save(
        out / "metadata-anchor.json",
        dict(
            genesis=genesis,
            block=block,
            runtime=version,
            wrappedMetadataSha256=hashlib.sha256(wire).hexdigest(),
        ),
    )
    area = work / "cli-parity"
    home = area / "home"
    funder = home / "accounts/funder"
    pem, key, combined = [area / n for n in ("rpc.pem", "rpc.key", "identity.pem")]
    cfg = area / "carrier.cfg"
    if resume is None:
        area.mkdir(mode=0o700)
        funder.mkdir(parents=True)
        shutil.copyfile(work / "wallet.seed", funder / "wallet.key")
        (funder / "wallet.key").chmod(0o600)
        subprocess.run(
            [
                "openssl",
                "req",
                "-x509",
                "-newkey",
                "ML-DSA-65",
                "-noenc",
                "-days",
                "1",
                "-subj",
                "/CN=127.0.0.1",
                "-addext",
                "subjectAltName=IP:127.0.0.1",
                "-addext",
                "basicConstraints=critical,CA:FALSE",
                "-addext",
                "keyUsage=critical,digitalSignature",
                "-keyout",
                key,
                "-out",
                pem,
            ],
            check=True,
            capture_output=True,
        )
        combined.touch(mode=0o600)
        combined.write_bytes(
            pem.read_bytes()
            + subprocess.check_output(
                [
                    "openssl",
                    "pkey",
                    "-in",
                    key,
                    "-provparam",
                    "ml-dsa.output_formats=seed-only",
                ]
            )
        )
        cfg.write_text(CARRIER)
    origin, client = node + "-origin", node + "-cli"
    tools = args.cli_parity_tools.resolve()
    rows = {}
    report = dict(
        runtime=version["specVersion"],
        genesis=genesis,
        metadataBlock=block,
        quorum="3/4",
        commands=rows,
        certificateSha256=hashlib.sha256(pem.read_bytes()).hexdigest(),
        cliSha256=hashlib.sha256(
            (ROOT / "substrate/clients/siltcli").read_bytes()
        ).hexdigest(),
        wasmSha256=hashlib.sha256(args.wasm.read_bytes()).hexdigest(),
    )

    executed_aliases = {}

    def record():
        if not args.cli_aliases:
            return save(out / "commands.json", report)
        actual = {}
        for label, row in rows.items():
            original = tuple(map(str, row.get("command", ())))
            words = executed_aliases.get(original)
            actual[label] = dict(row, command=words) if words else row
        save(out / "commands.json", dict(report, commands=actual))

    with ExitStack() as cleanup:

        def sidecar(name, *argv):
            docker(
                "run",
                "--rm",
                "--pull=never",
                "-d",
                "--name",
                name,
                "--network",
                "container:" + node,
                *argv,
            )
            cleanup.callback(
                subprocess.run, ["docker", "stop", "-t", "1", name], capture_output=True
            )

        sidecar(
            origin,
            "-v",
            f"{tools / 'silt-pq-origin'}:/origin:ro",
            "-v",
            f"{combined}:/identity:ro",
            "-v",
            f"{cfg}:/carrier.cfg:ro",
            "--entrypoint",
            "sh",
            "silt-test:transport",
            "-ec",
            "/origin -listen /tmp/inner.sock -private-browser-socket /tmp/browser.sock -host 127.0.0.1 -private-port 18443 -identity /identity & exec haproxy -db -f /carrier.cfg",
        )
        sidecar(
            client,
            "-v",
            f"{ROOT / 'substrate/clients'}:/cli:ro",
            "-v",
            f"{args.cli_wallet.resolve()}:/wallet:ro",
            "-v",
            f"{home}:/home",
            "-v",
            f"{pem}:/cert:ro",
            "-v",
            f"{tools / 'silt-pq-rpc'}:/pq-rpc:ro",
            "-e",
            "SILT_RPC_CERT=/cert",
            "-e",
            "SILT_PQ_RPC_BIN=/pq-rpc",
            "-e",
            "SILT_WALLET_BIN=/wallet",
            "--entrypoint",
            "sleep",
            args.image,
            "infinity",
        )

        def native(*argv, data=None):
            return json.loads(
                docker(
                    "exec",
                    "-i",
                    client,
                    "/wallet",
                    *argv,
                    data=json.dumps(data) if data is not None else None,
                )
            )

        def cli(who, *words, wallet_password=False):
            if args.cli_aliases:
                original = list(map(str, words))
                actual = list(original)
                if actual[0] == "subnet":
                    actual[0] = "subnets"
                elif actual[0] == "tx":
                    actual[1] = actual[1].replace("-", "_")
                if actual != original:
                    executed_aliases[tuple(original)] = actual
                    if original[-1] == "--yes":
                        executed_aliases[tuple(original[:-1])] = actual[:-1]
                words = actual
            return json.loads(
                docker(
                    "exec",
                    client,
                    *(["sh", "-ec", 'exec 3</home/operator-pass; export SILT_WALLET_PASSWORD_FD=3; exec "$@"', "wallet"] if wallet_password else []),
                    "python3",
                    "/cli/siltcli",
                    "--json",
                    "--home",
                    "/home",
                    "--account",
                    who,
                    "--rpc",
                    ENDPOINT,
                    "--genesis",
                    genesis,
                    *words,
                )
            )

        def query(query, at):
            encoded = native("query-encode", data=query)
            raw = rpc("state_call", "SiltApi_holder_query", encoded, at)
            variant = query if isinstance(query, str) else next(iter(query))
            return native("query-decode", data=raw)[variant]

        def tx(label, who, words, check):
            result = cli(who, *words, "--yes")
            h, b = result["height"], result["block"]
            assert (
                h > 400000
                and result["receipt"]["error"] is None
                and rpc("chain_getBlockHash", h) == b
            )
            assert (
                int(rpc("chain_getHeader", rpc("chain_getFinalizedHead"))["number"], 16)
                >= h
            )
            state = check(h, b)
            rows[label] = dict(
                command=list(words),
                signer=who,
                height=h,
                hash=b,
                feeGrains=result["receipt"]["fee"],
                extrinsicHash=result["extrinsic_hash"],
                txId=result["tx_id"],
                state=state,
            )
            record()
            print(label, flush=True)
            return state

        if resume is not None:
            from resume_grades import reveal_original
            return reveal_original(resume, observers, cli, rpc, query, tx, rows, report)
        ident = native("address", "/home/accounts/funder/wallet.key")
        (funder / "account.json").write_text(
            json.dumps({**ident, "name": "funder", "scheme": "ML-DSA-65"})
        )
        owner = cli("owner", "wallet", "create", "--unencrypted")
        hot = cli("owner/default", "wallet", "show")
        sys.path.insert(0, str(ROOT / "substrate/clients"))
        from silt_axon import verify_worker_ca
        from silt_work import worker_endpoint_pin

        ca = area / "worker-ca.pem"
        subprocess.run(
            [
                "openssl",
                "req",
                "-x509",
                "-newkey",
                "ML-DSA-65",
                "-noenc",
                "-days",
                "1",
                "-subj",
                "/CN=private worker CA",
                "-addext",
                "basicConstraints=critical,CA:TRUE",
                "-addext",
                "keyUsage=critical,keyCertSign",
                "-keyout",
                area / "worker-ca.key",
                "-out",
                ca,
            ],
            check=True,
            capture_output=True,
        )
        ca_der = ssl.PEM_cert_to_DER_cert(ca.read_text())
        verify_worker_ca("miner.private", ca_der)

        def account(address):
            return list(bytes.fromhex(native("decode-address", address)["account"]))

        owner_id = account(owner["address"])
        hot_id = account(hot["address"])

        def funds(h, b):
            old, new = (
                query({"Account": {"account": owner_id}}, i)["free"]
                for i in (rpc("chain_getBlockHash", h - 1), b)
            )
            assert new - old == 5_000_000_000
            return dict(recipientIncrease=new - old)

        tx(
            "transfer",
            "funder",
            ["wallet", "transfer", "--dest", owner["address"], "--amount", "5"],
            funds,
        )
        tx(
            "fund-hot",
            "funder",
            ["wallet", "transfer", "--dest", hot["address"], "--amount", "0.3"],
            lambda h, b: query({"Account": {"account": hot_id}}, b)["free"],
        )
        registration = tx(
            "create",
            "owner",
            [
                "subnet",
                "create",
                "PARITY",
                "--max-burn",
                "1",
                "-H",
                "default",
                "--tempo",
                "80" if args.cli_partials in ("child-controls", "shared-outcomes") else "3",
                "--permits",
                "2",
            ],
            lambda h, b: query({"LastSubnetRegistration": {"owner": owner_id}}, b),
        )
        n = registration["netuid"]
        net = ["--netuid", str(n)]
        base = {"asset": registration["asset"]}
        if args.cli_partials != "final-controls":
            tx(
                "start",
                "owner",
                ["sudo", "start", *net],
                lambda h, b: query({"SubnetStartSchedule": {"netuid": n}}, b),
            )

        def baseline():
            def identity(name, desc):
                def check(h, b):
                    state = {
                        k: bytes(v).decode()
                        for k, v in query({"SubnetIdentity": {"netuid": n}}, b).items()
                    }
                    assert state["subnet_name"] == name and state["description"] == desc, (
                        state
                    )
                    return state

                return check

            actions = [
                (
                    "identity-edit",
                    [
                        "sudo",
                        "set-identity",
                        *net,
                        "--name",
                        "Parity",
                        "--description",
                        "private",
                    ],
                    identity("Parity", "private"),
                ),
                (
                    "identity-replace",
                    ["tx", "set-subnet-identity", *net, "--subnet-name", "Replaced"],
                    identity("Replaced", ""),
                ),
            ]

            def setting(name, value):
                def check(h, b):
                    state = cli("owner", "sudo", "get", *net, "--name", name)
                    end = time.monotonic() + 110
                    while state["parameters"][name] != value and time.monotonic() < end:
                        assert state["pending"].get(name) == value, state
                        time.sleep(1)
                        state = cli("owner", "sudo", "get", *net, "--name", name)
                    assert state["parameters"][name] == value, state
                    return {k: state[k] for k in ("parameters", "pending", "block")}

                return check

            for name, value in (
                ("serving_rate_limit", 3),
                ("weights_version", 6),
                ("min_allowed_weights", 2),
                ("commit_reveal_period", 2),
            ):
                actions.append(
                    (
                        name,
                        ["sudo", "set", *net, "--name", name, "--value", str(value)],
                        setting(name, value),
                    )
                )

            def pin(port):
                return worker_endpoint_pin(
                    genesis,
                    n,
                    bytes(hot_id).hex(),
                    0,
                    "192.0.2.8",
                    port,
                    "miner.private",
                    ca_der,
                )

            ordinary = [
                "axon",
                "set",
                *net,
                "-H",
                "default",
                "--ip",
                "192.0.2.8",
                "--port",
                "8091",
                "--tls",
                "--certificate",
                "0x01" + "ab" * 32,
            ]
            try:
                cli("owner", *ordinary, "--yes")
            except RuntimeError as e:
                assert "Silt worker endpoint pin" in str(e), str(e)
                rows["axon-classical"] = dict(command=ordinary, refusal=str(e))
            else:
                raise AssertionError("accepted a non-Silt endpoint commitment")
            for label, path, field, port in (
                (
                    "axon-tls",
                    ["axon", "set", "--tls", "--certificate", "0x" + pin(8091).hex()],
                    "axon",
                    8091,
                ),
                (
                    "axon-tls-tx",
                    ["tx", "serve-axon-tls", "--certificate", "0x" + pin(8092).hex()],
                    "axon",
                    8092,
                ),
                ("prometheus", ["tx", "serve-prometheus"], "prometheus", 9001),
            ):

                def endpoint(h, b, field=field, port=port):
                    state = query({"Serving": dict(base, hotkey=hot_id)}, b)
                    assert state[field][0] == h and state[field][1]["port"] == port, state
                    if field == "axon":
                        assert bytes(
                            [
                                state["certificate"]["algorithm"],
                                *state["certificate"]["public_key"],
                            ]
                        ) == pin(port)
                    return state[field]

                actions.append(
                    (
                        label,
                        [
                            *path,
                            *net,
                            "-H",
                            "default",
                            "--ip",
                            "192.0.2.8",
                            "--port",
                            str(port),
                        ],
                        endpoint,
                    )
                )
            # Publish endpoints after the final epoch settings take effect. A three-block
            # test epoch falls wholly inside the ten-block endpoint-change freeze.
            endpoint_actions = {
                "serving_rate_limit",
                "axon-tls",
                "axon-tls-tx",
                "prometheus",
            }
            from command_parity_settings import exercise_settings

            ordered = [a for a in actions if a[0] not in endpoint_actions]
            ordered.append(("settings", None, None))
            ordered.extend(a for a in actions if a[0] in endpoint_actions)
            for label, words, check in ordered:
                if label == "settings":
                    exercise_settings(cli, tx, query, rpc, base, n, ident, rows, record)
                    continue
                if label == "axon-tls-tx" and "height" in rows.get("axon-tls", {}):
                    due = rows["axon-tls"]["height"] + 3
                    end = time.monotonic() + 45
                    while (
                        int(
                            rpc("chain_getHeader", rpc("chain_getFinalizedHead"))["number"],
                            16,
                        )
                        < due
                    ):
                        if time.monotonic() > end:
                            raise TimeoutError("endpoint publication cooldown")
                        time.sleep(0.5)
                try:
                    tx(label, "owner", words, check)
                except (KeyError, RuntimeError, AssertionError, ValueError) as e:
                    rows[label] = dict(command=words, error=str(e)[:1500])
                    record()
            answer = cli("owner", "sudo", "get-identity", str(n))
            assert answer["identity"]["subnet_name"] == "Replaced", answer
            rows["identity-read"] = dict(
                command=["sudo", "get-identity", n], state=answer["identity"]
            )

        if args.cli_partials in ("operator-routes", "economic-routes", "wallet-and-epoch"):
            if args.cli_partials != "economic-routes":
                from command_operator_routes import exercise as operator_routes
                operator_routes(cli, tx, query, rpc, rows, record, base, n, owner, hot, home, genesis)
            if args.cli_partials != "operator-routes":
                from command_economic_routes import exercise as economic_routes
                economic_routes(cli, tx, query, rpc, rows, record, base, n,
                                lambda key: native("decode-address", bytes(key).hex())["address"], owner, hot)
        elif args.cli_partials == "shared-outcomes":
            from command_remaining_shared import exercise
            exercise(cli, tx, query, rows, record, base, n, hot,
                     lambda key: native("decode-address", bytes(key).hex())["address"])
        elif args.cli_partials == "broader":
            from command_broader import exercise
            exercise(cli, tx, query, rpc, rows, record, base, n, owner, hot, home)
        elif args.cli_partials in ("balances", "admission", "market-routes"):

            def submit_pinned(extrinsic):
                request = dict(jsonrpc="2.0", id=1, method="author_submitExtrinsic", params=[extrinsic])
                return json.loads(docker("exec", "-i", client, "/pq-rpc", "--endpoint", ENDPOINT,
                                         "--certificate", "/cert", data=json.dumps(request)))

            if args.cli_partials == "market-routes":
                from command_market_routes import exercise
                exercise(cli, tx, query, rpc, rows, record, native, submit_pinned, genesis, base, n, owner, hot, home)
            elif args.cli_partials == "admission":
                from command_admission import exercise
                exercise(cli, tx, query, rpc, rows, record, native, submit_pinned, genesis, base, n, owner)
            else:
                from command_balances import exercise
                exercise(cli, tx, query, rpc, rows, record, native, submit_pinned, genesis)
        elif args.cli_partials:
            from command_partials import exercise
            exercise(cli, tx, query, rpc, rows, record, home, base, n, owner, hot, owner_id, hot_id, account,
                     lambda key: native("decode-address", bytes(key).hex())["address"], args.cli_partials, recover)
        else:
            baseline()
        # Verify the certified inclusion hashes against every independent SDK database.
        heights = {v["height"]: v["hash"] for v in rows.values() if "height" in v}
        for other in observers.nodes:
            end = time.monotonic() + 60
            while int(
                observers.rpc(
                    other,
                    "chain_getHeader",
                    observers.rpc(other, "chain_getFinalizedHead"),
                )["number"],
                16,
            ) < max(heights):
                if time.monotonic() > end:
                    raise TimeoutError("waiting for independent operator finality")
                time.sleep(0.5)
            for height, expected in heights.items():
                assert observers.rpc(other, "chain_getBlockHash", height) == expected
        report["verifiedBySdkNodes"] = len(observers.nodes)
        if getattr(args, "keep_work", None) and args.cli_partials == "all" and "reveal-corrected" in rows:
            def pinned(method, *params):
                reply = json.loads(docker("exec", "-i", client, "/pq-rpc", "--endpoint", ENDPOINT,
                                          "--certificate", "/cert", data=json.dumps(
                                              dict(jsonrpc="2.0", id=1, method=method, params=params))))
                return reply["result"]

            if pinned("chain_getBlockHash", 0) != genesis:
                raise ValueError("different chain at the pinned RPC")
            encoded = native("query-encode", data={"WeightCommitments": dict(base, validator=registration["hotkey"])})
            blocks = []
            for height in (400066, 400067):
                block = pinned("chain_getBlockHash", height)
                answer = native("query-decode", data=pinned("state_call", "SiltApi_holder_query", encoded, block))
                blocks.append(dict(height=height, hash=block, parent=pinned("chain_getHeader", block)["parentHash"],
                                   pending=[bytes(c["hash"]).hex() for c in answer["WeightCommitments"]["commits"]]))
            save(out / "pinned-checkpoint-queues.json",
                 dict(genesis=genesis, rpcCertificateSha256=report["certificateSha256"], blocks=blocks))
        record()
    failures = [k for k, v in rows.items() if "error" in v]
    if failures:
        raise AssertionError(f"Private Silt commands failed: {failures}")
    return report
