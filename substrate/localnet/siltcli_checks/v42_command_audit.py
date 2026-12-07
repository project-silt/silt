"""Make a literal-path evidence index for both pinned CLIs. Aliases keep independent records."""

from collections import Counter, defaultdict
import json
from pathlib import Path

from v42_facility_decisions import decisions
from v42_command_scope import command_scope

BASE = Path(__file__).resolve().parents[1] / "parity_catalog"


def read(name):
    return json.loads((BASE / name).read_bytes())


def lines(name):
    return [json.loads(line) for line in (BASE / name).read_text().splitlines()]


def command_path(argv, paths):
    if not isinstance(argv, list):
        return None
    for size in range(min(5, len(argv)), 0, -1):
        path = " ".join(str(s) for s in argv[:size])
        if path in paths:
            return path
    return None


def pointer(key):
    return str(key).replace("~", "~0").replace("/", "~1")


def grade(row):
    if row.get("error"):
        return "harness or command error"
    if (
        row.get("kind") == "refusal"
        or row.get("success") is False
        or row.get("reason")
        or row.get("refusal")
    ):
        reason = str(row.get("reason") or row.get("refusal") or row.get("result") or "").lower()
        if any(
            s in reason
            for s in (
                "usage:",
                "unrecognized arguments",
                "the following arguments are required",
                "no such option",
            )
        ):
            if row.get("observation") == "CLI parser refusal" or (
                row.get("nonceDelta") == 0 and row.get("before") == row.get("after") and "before" in row
            ):
                return "observed input refusal"
            return "invocation error"
        return "observed refusal"
    if row.get("kind") in ("read", "local", "preview"):
        return row["kind"]
    if (
        row.get("height")
        and (row.get("hash") or row.get("block"))
        and (row.get("txId") or row.get("dispatch") or row.get("extrinsicHash"))
    ):
        return "finalized transaction"
    if row.get("kind") == "included":
        raise ValueError("missing finalized hash or transaction identity")
    if row.get("kind") == "operation":
        return "command returned"
    if row.get("success") is True and row.get("outputSha256"):
        return "read"
    if "state" in row and ("read" in str(row.get("command")) or not row.get("height")):
        return "read"
    return "recorded invocation"


def evidence(client, paths, dispatches):
    result = defaultdict(list)
    if client == "siltcli":
        files = [
            "silt42-siltcli-receipts.json",
            "silt42-partials-siltcli.json",
            "silt42-partials-operator.json",
            "silt42-balances-siltcli.json",
            "silt42-admission-siltcli.json",
            "silt42-child-controls-siltcli.json",
            "silt42-final-controls-siltcli.json",
            "silt42-command-sweep-siltcli.json",
            "silt42-shared-outcomes-siltcli.json",
            "silt42-market-routes-siltcli.json",
            "silt42-wallet-and-epoch-siltcli.json",
            "silt42-plural-settings-siltcli.json",
            "silt42-plural-flow-siltcli.json",
            "silt42-plural-child-siltcli.json",
        ]
    else:
        files = [
            "silt42-btcli-receipts.json",
            "silt42-partials-btcli.json",
            "silt42-balances-btcli.json",
            "silt42-admission-btcli.json",
            "silt42-child-controls-btcli.json",
            "silt42-final-controls-btcli.json",
            "silt42-read-sweep-btcli.json",
            "silt42-outcome-reads-btcli.json",
            "silt42-write-aliases-btcli.json",
            "silt42-grade-aliases-btcli.json",
            "silt42-account-routes-btcli.json",
            "silt42-shared-network-btcli.json",
            "silt42-shared-worker-btcli.json",
            "silt42-shared-members-btcli.json",
            "silt42-warmed-members-btcli.json",
            "silt42-workflow-policy-btcli.json",
            "silt42-workflow-operations-btcli.json",
        ]
    for filename in files:
        capture = read(filename)
        if client == "siltcli":
            assert (capture["runtime"], capture["verifiedBySdkNodes"], capture["quorum"]) == (
                42,
                4,
                "3/4",
            )
            assert capture["wasmSha256"] == read("silt42-siltcli-receipts.json")["wasmSha256"]
            assert (
                capture["cliSha256"]
                == read("silt42-cli-trees.json")["siltParserSha256"]["substrate/clients/siltcli"]
            )
            assert len(bytes.fromhex(capture["certificateSha256"])) == 32
        parts = (
            {k + "/": v for k, v in capture.items()}
            if filename == "silt42-partials-btcli.json"
            else {"": capture}
        )
        for prefix, part in parts.items():
            if client == "btcli":
                assert (
                    part["spec"] == 499
                    and part["runtimeCodeHash"] == read("silt42-btcli-receipts.json")["runtimeCodeHash"]
                )
            container = "cases" if "cases" in part else "commands"
            for label, row in part[container].items():
                anchor = filename + "#/" + prefix + container + "/" + pointer(label)
                if client == "btcli" and row.get("height") and row.get("hash") and row.get("index"):
                    for depth, call in enumerate(row.get("dispatch", [])):
                        dispatches[call["call"]].append(
                            dict(
                                placement="outer" if depth == 0 else "nested",
                                index=call["index"],
                                receipt=anchor,
                            )
                        )
                path = command_path(row.get("command", row.get("argv")), paths)
                if path:
                    result[path].append(
                        dict(
                            outcome=grade(row),
                            receipt=anchor,
                        )
                    )
    if client == "siltcli":
        filename = "silt42-personal-localnet.json"
        run = read(filename)
        assert run["runtime"] == 42 and run["verifiedHostGenesis"] and run["wasmSha256"] == read("silt42-siltcli-receipts.json")["wasmSha256"]
        assert run["mined"] == run["afterRestart"] and run["rawNodeNetwork"] == "none"
        for index, row in enumerate(run["commands"]):
            path = command_path(row["command"], paths)
            if not path or not path.startswith("localnet "):
                raise ValueError("unexpected command in personal v42 receipt")
            result[path].append(dict(outcome=grade(row), receipt=f"{filename}#/commands/{index}"))
    return result


def verified_pairs(silt, stock):
    # Shared invariants use each chain's own IDs and coin denomination.
    paired = []

    def put(topic, sp, bp, sr=None, br=None):
        pair = dict(topic=topic, siltcli=sp, btcli=bp)
        if sr and br:
            pair.update(siltReceipt=sr, btReceipt=br)
        paired.append(pair)

    bs = read("silt42-read-sweep-btcli.json")
    ss = read("silt42-command-sweep-siltcli.json")
    for v in ("subnet-start-schedule", "subnet_start_schedule"):
        path = "query " + v
        state = [ss["commands"]["cli " + path]["result"], bs["commands"][path]["result"]]
        for payload in state:
            assert (
                0
                < payload["registered_at"]
                == payload["earliest_start_block"]
                <= payload["current_block"]
            )
            assert payload["start_call_delay"] == 0
        put(
            "registered subnet is eligible at its registration height under both private defaults",
            path,
            path,
            "silt42-command-sweep-siltcli.json#/commands/cli " + path,
            "silt42-read-sweep-btcli.json#/commands/" + path,
        )
    for v in ("token-symbols", "token_symbols"):
        path = "query " + v
        assert ss["commands"]["cli " + path]["result"]["1"] == "PARITY"
        assert bs["commands"][path]["result"][str(bs["netuid"])]
        put(
            "symbol directory contains the owner's newly registered subnet",
            path,
            path,
            "silt42-command-sweep-siltcli.json#/commands/cli " + path,
            "silt42-read-sweep-btcli.json#/commands/" + path,
        )
    path = "weights delegate show"
    s = ss["commands"]["cli " + path]["result"]
    b = bs["commands"][path]["result"]
    assert s["mechanism"] == b["mechid"] == 0 and s["delegate"] is b["delegate"] is None
    put(
        "no initial delegate for the owner hotkey on mechanism zero",
        path,
        path,
        "silt42-command-sweep-siltcli.json#/commands/cli " + path,
        "silt42-read-sweep-btcli.json#/commands/" + path,
    )

    def compare(topic, sf, label, bf, bname, check):
        sr = read(sf)["commands"][label]
        br = read(bf)["commands"][bname]
        assert grade(sr) == grade(br) == "finalized transaction" and check(sr, br), (topic, label, bname)
        put(
            topic,
            command_path(sr["command"], silt),
            command_path(br["command"], stock),
            sf + "#/commands/" + pointer(label),
            bf + "#/commands/" + pointer(bname),
        )

    sweep = "silt42-command-sweep-siltcli.json"
    writes = "silt42-write-aliases-btcli.json"
    scores = "silt42-grade-aliases-btcli.json"
    market = "silt42-market-routes-siltcli.json"
    for key, row in read(writes)["commands"].items():
        if "dispatch" not in row:
            continue
        call = row["dispatch"][-1]["call"]
        if call == "Balances.transfer_keep_alive":
            for label in ("transfer", "fund-reader"):
                compare(
                    "recipient received the full amount requested by the sender",
                    sweep,
                    label,
                    writes,
                    key,
                    lambda s, b: (
                        s["state"].get("recipientIncrease", s["state"].get("free"))
                        == (5_000_000_000 if label == "transfer" else 500_000_000)
                        and b["after"] - b["before"] == 100_000_000
                        and min(s["feeGrains"], b["feeRao"]) > 0
                    ),
                )
        if "set_subnet_identity" in call:
            for label in [k for k in ss["commands"] if k.startswith("identity-Literal")]:
                compare(
                    "owner's replacement name is present in finalized subnet identity",
                    sweep,
                    label,
                    writes,
                    key,
                    lambda s, b: (
                        bytes(s["state"]["subnet_name"]).decode() == s["command"][-1]
                        and b["after"]["subnet_name"] == b["command"][-1]
                    ),
                )
        if "add_stake" in call or "remove_stake" in call:
            adding = "add_stake" in call
            compare(
                "position grows on buy" if adding else "position falls on sale",
                market,
                "stake-add" if adding else "stake-remove",
                writes,
                key,
                lambda s, b: (
                    (s["state"]["after"] > s["state"]["before"] and b["after"] > b["before"])
                    if adding
                    else (s["state"]["after"] < s["state"]["before"] and b["after"] < b["before"])
                ),
            )
    for key, row in read(scores)["commands"].items():
        if row["dispatch"][-1]["call"].endswith("set_mechanism_weights"):
            compare(
                "single target receives the full normalized grade",
                sweep,
                "literal-weight",
                scores,
                key,
                lambda s, b: (
                    s["state"]["members"][0]["weights"] == [[1, 65535]] and b["after"] == [[0, 65535]]
                ),
            )
    network = "silt42-shared-network-btcli.json"
    admissions = "silt42-warmed-members-btcli.json"
    operators = "silt42-wallet-and-epoch-siltcli.json"
    worker = "silt42-shared-worker-btcli.json"
    admission_silt, admission_stock = "silt42-admission-siltcli.json", "silt42-admission-btcli.json"
    for s_key,b_key in (("fee-register","stock-fee-register"),("pow-register","stock-pow-register")):
        sr=read(admission_silt)["commands"][s_key]
        br=read(admission_stock)["cases"][b_key]
        sp = command_path(sr["command"], silt)
        assert sp == ("subnet claim-uid" if s_key == "pow-register" else "subnet register")
        assert br["command"][:2] == ["subnet","register"]
        assert grade(sr) == grade(br) == "finalized transaction"
        s=sr["state"]
        assert s["before"]["member"] is br["before"]["uid"] is None
        assert s["after"]["member"]["uid"] == s["before"]["size"] == s["after"]["size"]-1
        assert br["after"]["uid"] == br["before"]["size"] == br["after"]["size"]-1
        put("new registration assigns the next UID and increases subnet membership", sp,"subnet register",
            admission_silt+"#/commands/"+s_key,admission_stock+"#/cases/"+b_key)
    operations="silt42-workflow-operations-btcli.json"
    s_fee = read(admission_silt)["commands"]["fee-register"]
    b_fee = read(operations)["commands"]["s register"]
    assert s_fee["state"]["after"]["member"]["uid"]==s_fee["state"]["before"]["size"]
    assert "--no-mev-shield" in b_fee["command"] and b_fee["reason"]=="burned_register must be submitted MEV-shielded"
    put("Silt finalizes a direct signed fee registration; stock refuses its expressly unshielded submission",
        "subnet register","s register",admission_silt+"#/commands/fee-register",operations+"#/commands/s register")
    for s_label,b_label,topic in (("buy-subnet","tx add-stake-limit","bounded purchase increases the token position"),
                                  ("sell-subnet","tx remove-stake-limit","bounded sale reduces the token position")):
        for name in (b_label,b_label.replace("-","_")):
            def changed(s,b,direction=1 if s_label=="buy-subnet" else -1):
                return (direction*(s["state"]["after"]-s["state"]["before"])>0 and
                        direction*(b["after"]-b["before"])>0 and "--limit-price-rao" in b["command"]
                        and any(e["name"] == ("StakeAdded" if direction==1 else "StakeRemoved") for e in b["events"]))
            compare(topic,market,s_label,operations,name,changed)
    compare("subnet creation registers a new network", "silt42-siltcli-receipts.json","create",operations,"s create",
            lambda s,b:s["height"]==s["state"]["registered_at"] and b["netuid"]>0 and
            any(e["name"]=="NetworkAdded" for e in b["events"]))
    compare("activation schedules the next block's emission", "silt42-plural-flow-siltcli.json","start",operations,"su start",
            lambda s,b:s["state"]["first_emission_block"]==s["height"]+1 and b["after"]==b["height"]+1)
    compare("owner replaces the serving cooldown with the requested value", "silt42-siltcli-receipts.json","serving_rate_limit",
            operations,"su set",lambda s,b: s["state"]["parameters"]["serving_rate_limit"]==int(s["command"][-1])
            and b["after"]==int(b["command"][-1]))
    for name in ("st move","stake move","tx move-stake","tx move_stake"):
        compare("the move debits the source position and targets a different hotkey", market,"stake-move",operations,name,
                lambda s,b:s["state"]["before"]-s["state"]["after"]==40000 and any(e["name"]=="StakeMoved"
                and e["fields"][1]==b["command"][b["command"].index("--origin-hotkey")+1] for e in b["events"]))
    compare("selling or unstaking releases value from the owner's position",market,"sell-subnet",operations,"st remove",
            lambda s,b:s["state"]["after"]<s["state"]["before"] and
            any(e["name"]=="StakeRemoved" and e["fields"][1]==b["command"][b["command"].index("--hotkey")+1] for e in b["events"]))
    child="silt42-child-controls-siltcli.json"
    policy="silt42-workflow-policy-btcli.json"
    for name,b in read(policy)["commands"].items():
        if b.get("success") and "--take" in b["command"] and isinstance(b.get("after"),int):
            compare("child take is recorded in 16-bit units, pending the Silt epoch boundary",child,"child-take-100",policy,name,
                    lambda s,b:s["state"]["after"]["child"]["pending"]["take"]==65535 and
                    s["state"]["after"]["child"]["active"]["take"]==0 and
                    abs(b["after"]/65535-float(b["command"][-1]))<=1/65535)
        elif b.get("success") and "--children" in b["command"]:
            compare("a quarter allocation to the named child is pending",child,"replace-25",policy,name,
                    lambda s,b:s["state"]["after"]["parent"]["pending"]["children"][0][0]==(2**64-1)//4 and
                    b["after"]["pending"][0]==[[2**62,json.loads(b["command"][-1])[0][1]]])
        elif b.get("success") and isinstance(b.get("after"),dict) and "take_u16" in b["after"]:
            compare("lowering validator commission records the requested rate",child,"commission-lowered",policy,name,
                    lambda s,b:s["state"]["before"]["commission"]["take"]>s["state"]["after"]["commission"]["take"]==0
                    and b["before"]["take_u16"]>b["after"]["take_u16"] and
                    abs(b["after"]["take_u16"]/65535-float(b["command"][-1]))<=1/65535)
        elif name in ("tx increase-take","tx increase_take"):
            sr=read(child)["commands"]["early-commission-increase"]
            assert "increase is rate limited" in sr["reason"] and sr["before"]["commission"]==sr["after"]["commission"]
            assert b["success"] is False and "DelegateTxRateLimitExceeded" in b["reason"] and b["before"]==b["after"]
            put("increasing commission during cooldown preserves the prior take","subnet hotkey-commission",name,
                child+"#/commands/early-commission-increase",policy+"#/commands/"+name)
        elif name in ("tx set-mechanism-count","tx set_mechanism_count"):
            sr=read("silt42-siltcli-receipts.json")["commands"]["mechanisms"]
            assert sr["state"]["value"]["split"]==[32768,32767] and b["before"]==b["after"]==1
            assert b["success"] is False and "TooManyUIDsPerMechanism" in b["reason"]
            put("two mechanisms fit the Silt fixture; the stock UID capacity limits this request","subnet set-mechanisms",name,
                "silt42-siltcli-receipts.json#/commands/mechanisms",policy+"#/commands/"+name)
    for name, row in read(network)["commands"].items():
        if row["command"][-1:] == ["create"] and row.get("state", {}).get("owner"):
            for source in ("silt42-siltcli-receipts.json", "silt42-plural-flow-siltcli.json"):
                compare("subnet creation registers a new network and its ownership",source,"create",network,name,
                        lambda s,b: s["state"]["registered_at"] == s["height"] and len(s["state"]["hotkey"]) == 32
                        and s["state"]["netuid"] > 0 and 0 < b["state"]["netuid"] < b["state"]["count"]
                        and any(e["name"] == "NetworkAdded" for e in b["events"]))
        if name == "sudo start":
            compare("activation schedules the first emission for the following block",
                    "silt42-plural-flow-siltcli.json","start",network,name,
                    lambda s,b: all(r["state"]["first_emission_block"] == r["height"]+1 for r in (s,b)))
    for s, b in (
        ("start-ALIASA", "hparams start"),
        ("start-ALIASB", "tx start-call"),
        ("start-ALIASC", "tx start_call"),
    ):
        compare(
            "first emission is scheduled one block after finalized activation",
            market,
            s,
            network,
            b,
            lambda s, b: all(r["state"]["first_emission_block"] == r["height"] + 1 for r in (s, b)),
        )
    for s, b in (
        ("create-ALIASA", "subnets create"),
        ("create-ALIASB", "tx register-subnet"),
        ("create-ALIASC", "tx register_subnet"),
    ):
        compare(
            "subnet registration assigns a new numeric ID to the owner",
            market,
            s,
            network,
            b,
            lambda s, b: (
                s["state"]["registered_at"] == s["height"]
                and min(s["state"]["netuid"], b["state"]["netuid"]) > 0
            ),
        )
    for sf, sl, bn in (
        (operators, "register", "subnets register"),
        (market, "register-trader", "tx burned-register"),
        (sweep, "typed-registration", "tx burned_register"),
    ):
        compare(
            "fee registration gives the new work key a UID",
            sf,
            sl,
            admissions,
            bn,
            lambda s, b: (
                any(
                    neuron["uid"] > 0
                    for neuron in (s["state"]["after"] if isinstance(s["state"], dict) else s["state"])
                )
                and b["state"]["uid"] > 0
            ),
        )
    for s, b in (("stake-remove", "stake remove"), ("stake-move", "stake move")):
        compare(
            "origin stake decreases in finalized state",
            market,
            s,
            worker,
            b,
            lambda s, b: all(r["state"]["before"] > r["state"]["after"] for r in (s, b)),
        )
    for spelling in ("serve-axon", "serve_axon"):
        path = "tx " + spelling
        label = "tx" + spelling
        s = read(operators)["commands"][label]
        b = read(worker)["commands"][path]
        assert "Silt worker endpoint pin" in s["reason"] and b["state"]["port"] > 0
        put(
            "Silt refuses an unpinned worker endpoint and stock permits publication",
            path,
            path,
            operators + "#/commands/" + label,
            worker + "#/commands/" + path,
        )
    for case in lines("silt42-command-pairs.jsonl"):
        # Some comparisons encode an intended refusal.
        sp = command_path(case["siltCommand"], silt)
        bp = command_path(case["btCommand"], stock)
        if sp and bp:
            put(case["scenario"], sp, bp, case["siltcli"]["receipt"], case["btcli"]["receipt"])
    from v42_paired_reads import compare_reads, compare_repeated_settings, compare_shared_state
    compare_reads(put, stock)
    compare_shared_state(put, stock)
    compare_repeated_settings(put)
    return paired


def build():
    tree = read("silt42-cli-trees.json")
    bt = {r["path"]: r for r in tree["btcli"]}
    silt = set(tree["siltcli"])
    help_rows = read("silt42-command-help.json")
    assert set(help_rows["btcli"]) == set(bt) and set(help_rows["siltcli"]) == silt
    history = {
        client: {r["path"]: r for r in lines("silt41-" + file + ".jsonl")}
        for client, file in (("siltcli", "cli"), ("btcli", "btcli"))
    }
    policy = {r["call"]: r["decision"] for r in decisions()}
    ledger = {r["call"]: r["disposition"] for r in lines("silt42-vs-local499.jsonl")}
    pairs = verified_pairs(silt, bt)
    partial = read("silt42-partial-review.json")
    comparison_examples = defaultdict(list)
    for index, comparison in enumerate(partial["rows"]):
        for source, filename in partial["sources"].items():
            for label in comparison.get(source, []):
                comparison_examples[(filename, pointer(label))].append(
                    dict(
                        call=comparison["call"],
                        comparison="silt42-partial-review.json#/rows/" + str(index),
                    )
                )
    summary = {}
    observed = {}
    successful_writes = {}
    dispatches = defaultdict(list)
    for client, paths in (("siltcli", silt), ("btcli", bt)):
        examples = evidence(client, paths, dispatches)
        successful_writes[client] = {
            path
            for path, records in examples.items()
            if any(r["outcome"] == "finalized transaction" for r in records)
        }
        observed[client] = {
            path
            for path, records in examples.items()
            if any(
                item["outcome"] not in ("invocation error", "harness or command error")
                for item in records
            )
        }
        entries = []
        for path in sorted(paths):
            h = history[client][path]
            matched = [p for p in pairs if p[client] == path]
            row = dict(
                path=path,
                helpSha256=help_rows[client][path],
                execution=examples[path],
                pairedChecks=matched,
                historicalStatus=h["status"],
            )
            comparisons = {}
            for item in row["execution"]:
                file, anchor = item["receipt"].split("#/", 1)
                for match in comparison_examples[(file, anchor.rsplit("/", 1)[-1])]:
                    comparisons[match["call"]] = match
            row["followupDispatchComparisons"] = list(comparisons.values())
            if client == "btcli":
                desc = bt[path]
                row.update(
                    handler=desc["handler"],
                    hidden=desc["hidden"],
                    dispatchCandidates={
                        k: policy.get(k, ledger.get(k, "outside pinned dispatch metadata"))
                        for k in desc["upstreamCallCandidates"]
                    },
                )
                row["productReview"] = command_scope(desc["handler"], row["dispatchCandidates"])
                row.update(
                    priorSiltCandidates=h["siltCandidates"], historicalHandlerAliases=h["sameHandlerAs"]
                )
            else:
                row["scope"] = h["scope"]
                if h.get("historicalSiltScenarios"):
                    row["historicalScenarios"] = h["historicalSiltScenarios"]
            entries.append(row)
        (BASE / ("silt42-command-audit-" + client + ".jsonl")).write_text(
            "".join(json.dumps(r, separators=(",", ":")) + "\n" for r in entries)
        )

        def totals(group):
            def count(predicate):
                return sum(1 for r in group if predicate(r))

            return dict(
                paths=len(group),
                help=count(lambda r: r["helpSha256"]),
                receiptBearing=count(lambda r: r["execution"]),
                finalizedWrite=count(
                    lambda r: any(e["outcome"] == "finalized transaction" for e in r["execution"])
                ),
                readOrLocal=count(
                    lambda r: any(e["outcome"] in ("read", "local") for e in r["execution"])
                ),
                refusal=count(
                    lambda r: any(
                        e["outcome"] in ("observed refusal", "observed input refusal")
                        for e in r["execution"]
                    )
                ),
                noLiteralReceipt=count(lambda r: not r["execution"]),
                explicitPairedChecks=count(lambda r: r["pairedChecks"]),
                pairedIncludingFollowups=count(
                    lambda r: r["pairedChecks"] or r["followupDispatchComparisons"]
                ),
                invocationError=count(
                    lambda r: any(
                        e["outcome"] in ("invocation error", "harness or command error")
                        for e in r["execution"]
                    )
                ),
            )

        summary[client] = totals(entries)
        if client == "btcli":
            summary["stockScope"] = {
                scope: totals([r for r in entries if r["productReview"]["scope"] == scope])
                for scope in sorted({r["productReview"]["scope"] for r in entries})
            }
        if client == "siltcli":
            summary["standalone"] = totals([r for r in entries if r["scope"] == "standalone"])
    shared = silt & set(bt)
    summary["sharedSpellings"] = {
        "total": len(shared),
        "observedOnBoth": len(shared & observed["siltcli"] & observed["btcli"]),
        "finalizedWriteOnBoth": len(shared & successful_writes["siltcli"] & successful_writes["btcli"]),
        "missingSiltReceipt": sorted(shared - observed["siltcli"]),
        "missingStockReceipt": sorted(shared - observed["btcli"]),
    }
    summary["facilityDecisions"] = dict(Counter(policy.values()))
    assert set(dispatches) <= set(ledger), set(dispatches) - set(ledger)
    dispatch_rows = []
    for row in lines("silt42-vs-local499.jsonl"):
        call = row["call"]
        matches = dispatches[call]
        expected = f"0x{row['palletIndex']:02x}{row['index']:02x}"
        assert all(m["index"] == expected for m in matches), (call, expected, matches)
        dispatch_rows.append(
            dict(call=call, index=expected, review=policy.get(call, ledger[call]), encodedIn=matches)
        )
    (BASE / "silt42-dispatch-receipts.jsonl").write_text(
        "".join(json.dumps(r, separators=(",", ":")) + "\n" for r in dispatch_rows)
    )
    summary["stockFinalizedExtrinsicContents"] = dict(
        total=len(dispatch_rows),
        outer=sum(any(m["placement"] == "outer" for m in r["encodedIn"]) for r in dispatch_rows),
        outerOrNested=sum(bool(r["encodedIn"]) for r in dispatch_rows),
    )
    summary["controlCoverage"] = dict(
        partial=read("silt42-partial-review.json")["testedPartial"],
        setters=read("silt42-partial-review.json")["exercisedSetters"],
    )
    (BASE / "silt42-command-audit.json").write_text(json.dumps(summary, indent=2) + "\n")
    return summary


if __name__ == "__main__":
    print(json.dumps(build(), indent=2))
