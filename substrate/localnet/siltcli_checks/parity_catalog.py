"""Build the offline row-level parity catalog from pinned inventories and receipt pointers."""

import json
from collections import Counter, defaultdict
from functools import cache
from pathlib import Path

from parity_scenarios import ROWS

LOCAL = Path(__file__).resolve().parents[1]
BASE = LOCAL / "parity_catalog"
ROOT = LOCAL.parents[1]
NAMES = ("finney498", "local499", "silt37", "silt38")


@cache
def load(path):
    return json.loads(path.read_text())


def write(name, value):
    (BASE / name).write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n")


def lines(name, rows):
    (BASE / name).write_text(
        "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows)
    )


def validate_references(rows):
    for r in rows:
        for reference in r["references"]:
            filename, pointer = reference.split("#")
            value = load(LOCAL / filename)
            for key in pointer[1:].split("/"):
                value = value[key]
            if value is None:
                raise ValueError(f"missing measurement: {reference}")


def tag(rows, field):
    by_key = defaultdict(list)
    for row in rows:
        for key in row[field]:
            by_key[key].append(row["topic"])
    return by_key


def group_count(rows, field):
    return dict(sorted(Counter(r[field] for r in rows).items()))


def cli_rows(trees, rows):
    upstream = trees["btcli"]
    silt = set(trees["siltcli"])
    standalone = {p for p in silt if p.split()[0] not in ("localnet", "testnet")}
    bt = {r["path"]: r for r in upstream}
    paired, reads, sp = (
        tag(rows, field) for field in ("btcli", "upstreamReadCommands", "siltcli")
    )
    assert set(paired) | set(reads) <= bt.keys() and set(sp) <= standalone
    aliases = defaultdict(list)
    for key in paired:
        aliases[bt[key]["handler"]].append(key)
    older = load(LOCAL / "verified-siltcli-commands.json")["coverage"]
    silt_by_topic = {row["topic"]: row["siltcli"] for row in rows}
    bt_by_topic = {
        row["topic"]: row["btcli"] + row["upstreamReadCommands"] for row in rows
    }
    bt_rows = []
    for item in upstream:
        path = item["path"]
        topics = paired.get(path, []) + reads.get(path, [])
        matches = sorted(
            {p for t in topics for p in silt_by_topic[t]}
            | ({path} if path in standalone else set())
        )
        alias = sorted(p for p in aliases.get(item["handler"], []) if p != path)
        status = (
            "paired command in scoped flow"
            if path in paired
            else "read in paired flow"
            if path in reads
            else "same handler as exercised path"
            if alias
            else "literal path only"
            if path in standalone
            else "no paired command evidence indexed"
        )
        bt_rows.append(
            {
                **item,
                "status": status,
                "siltCandidates": matches,
                "literalPath": path in standalone,
                "sameHandlerAs": alias,
                "pairedTopics": topics,
            }
        )
    silt_rows = []
    for path in sorted(silt):
        family = path.split()[0]
        scope = family if family in ("localnet", "testnet") else "standalone"
        topics = sp.get(path, [])
        status = (
            "paired command or read in scoped flow"
            if topics
            else "historical Silt-only command exercise"
            if path in older
            else "parser action only"
        )
        silt_rows.append(
            {
                "path": path,
                "scope": scope,
                "status": status,
                "literalBtcliPath": path in bt,
                "btcliCandidates": sorted(
                    {p for t in topics for p in bt_by_topic[t]}
                    | ({path} if path in bt else set())
                ),
                "pairedTopics": topics,
                "historicalSiltScenarios": older.get(path, []),
                "installedParserHelp": "verified-v37-installed-delegation-cli.json#/installedHelp"
                if scope == "standalone"
                else None,
                "installedDispatchFixture": {
                    "weights delegate set": "grant",
                    "weights delegate revoke": "revoke",
                    "weights delegate show": "show",
                    "weights set": "directAndProtectedGrades",
                    "subnet reveal-weights": "reveal",
                }.get(path),
            }
        )
    return bt_rows, silt_rows


def dispatch(metadata):
    return {
        p["name"] + "." + c["name"]: {"palletIndex": p["index"], **c}
        for p in metadata["pallets"]
        for c in p["calls"]
    }


def signature(call):
    return [(f["name"], f["typeName"]) for f in call["fields"]]


def silt_variants(metadata):
    nested = {t["id"]: t["type"] for t in metadata["nested"]}
    result = []
    for enum in metadata["nested"]:
        enum_name = enum["type"].split("::")[-1]
        for variant in enum["variants"]:
            children = [
                nested[f["type"]] for f in variant["fields"] if f["type"] in nested
            ]
            kind = (
                "grade payload"
                if enum_name == "Grade"
                else "governance choice"
                if enum_name == "Change"
                else "action selector"
                if children and not all(s.endswith("::Grade") for s in children)
                else "signed action"
            )
            result.append(
                {
                    "wireType": enum["type"],
                    "action": enum_name + "." + variant["name"],
                    "kind": kind,
                    "nestedTypeChoices": children,
                    **variant,
                }
            )
    return result


def v38_worker_calls(code_hash):
    filename = "verified-private-v38-worker-grade-handoff.json"
    run = load(LOCAL / filename)
    assert run["passed"] and run["runtime"] == 38 and run["runtimeCode"] == code_hash
    grade = run["economicCredit"]
    commit, reveal, payout = (grade[k] for k in ("commit", "reveal", "payout"))
    assert commit["height"] < reveal["height"] < payout["height"]
    fees = run["publication"]["fees"]
    for key, phase in (("commit", commit), ("reveal", reveal)):
        assert fees[key]["receiptFee"] == fees[key]["configuredFee"] == 100_000
        assert fees[key]["block"] == phase["block"]
        assert fees[key]["freeBefore"] - fees[key]["freeAfter"] == 100_000
    ref = {
        "SubnetCall.RegisterNamedNetwork": ("registration", "registerSubnet"),
        "SubnetCall.BurnedRegister": ("registration", "registerMiner"),
        "SubnetCall.StartCall": ("registration", "start"),
        "EpochCall.ScheduleCommitReveal": ("registration", "protectGrades"),
        "SubnetCall.Transfer": ("registration", "fundValidator"),
        "DelegationCall.Stake": ("registration", "stake"),
        "EpochCall.ServeAxonTls": ("axon",),
        "EpochCall.CommitWeights": ("economicCredit", "commit"),
        "EpochCall.RevealWeights": ("economicCredit", "reveal"),
        "EpochCall.PrepareHotkey": ("keyReplacement", "proposal"),
        "EpochCall.AcceptHotkey": ("keyReplacement", "rotation"),
    }
    records = {}
    for name, pointer in ref.items():
        r = run
        for key in pointer:
            r = r[key]
        assert r["height"] > 0 and len(r["block"]) == len(r["extrinsic_hash"]) == 66
        records[name] = filename + "#/" + "/".join(pointer)
    return records


def main():
    validate_references(ROWS)
    write("scenarios.json", ROWS)
    md = {n: load(BASE / (n + "-metadata.json")) for n in NAMES}
    tree = load(BASE / "cli-trees.json")
    bt, silt = cli_rows(tree, ROWS)
    lines("btcli-rows.jsonl", bt)
    lines("siltcli-rows.jsonl", silt)
    calls = {n: dispatch(m) for n, m in md.items()}
    old = load(ROOT / "docs/subnet-parity-inventory.json")
    mappings = {e["name"]: e for e in old["subtensorModule"]}
    paired = tag(ROWS, "local499Calls")
    historical = {}
    for name in ("finney498", "local499"):
        dispatch_rows = []
        for key, call in calls[name].items():
            pallet, function = key.split(".")
            concept = mappings.get(function) if pallet == "SubtensorModule" else None
            topics = paired.get(key, [])
            current = sorted(
                {
                    v
                    for r in ROWS
                    if key in r["local499Calls"]
                    for v in r["silt37Variants"] + r.get("silt38Variants", [])
                }
            )
            other = calls["finney498" if name == "local499" else "local499"].get(key)
            archived = (
                {k: concept[k] for k in ("comparison", "silt", "difference")}
                if concept
                else None
            )
            policy = (
                "ethereum"
                if pallet in ("Ethereum", "EVM", "BaseFee", "EVMChainId")
                else None
            )
            frame_match = key in calls["silt37"] and signature(call) == signature(
                calls["silt37"][key]
            )
            status = (
                "archived metadata only"
                if name == "finney498"
                else "paired dispatch in scoped flow"
                if topics
                else "documented architectural difference"
                if policy
                else "same FRAME name and declared argument types"
                if frame_match
                else "historical source mapping"
                if concept and concept["silt"]
                else "no current paired mapping indexed"
            )
            dispatch_rows.append(
                dict(
                    call=key,
                    status=status,
                    policyCategory=policy,
                    schemaInOtherReference=bool(other),
                    sameArgumentNamesAndTypeNames=signature(call) == signature(other)
                    if other
                    else None,
                    pairedLocalTopics=topics,
                    siltVariants=current,
                    siltFrameCandidate=key if frame_match else None,
                    earlierSubnetMapping=archived,
                    **call,
                )
            )
        lines(name + "-dispatch.jsonl", dispatch_rows)
        historical[name] = group_count(dispatch_rows, "status")
    assert set(paired) <= calls["local499"].keys()
    variants = {n: silt_variants(md[n]) for n in ("silt37", "silt38")}
    mapped = tag(ROWS, "silt37Variants")
    assert set(mapped) <= {v["action"] for v in variants["silt37"]}
    up = load(LOCAL / "verified-private-v38-fee-upgrade.json")
    upgrade = {
        str(v.get("block")) for v in up.get("cases", {}).values() if isinstance(v, dict)
    }
    assert up["passed"] and len(upgrade) >= 2
    current = {
        "EconomicCall.Grant": "newGrantToUse",
        "EconomicCall.Revoke": "revokeColdGrant",
        "EconomicCall.Transfer": "nativeTransferNewFee",
        "ServiceCall.Buy": "newPrepaySponsoredRefund",
        "ServiceCall.Deliver": "deliverColdPrepaidOrder",
        "ServiceCall.Refund": "refundColdSponsoredOrder",
        "ServiceCall.Close": "closeShortOffer",
    }
    assert all(
        up["cases"][v]["stage"] == "finalized dispatch" for v in current.values()
    )
    current = {
        name: "verified-private-v38-fee-upgrade.json#/cases/" + key
        for name, key in current.items()
    }
    anchored_code = load(BASE / "silt38-anchor.json")["code"]
    assert up["upgrade"]["applied"]["codeHash"] == anchored_code
    current.update(v38_worker_calls(anchored_code))
    cross_file = "verified-private-v38-cross-subnet-stake.json"
    cross = load(LOCAL / cross_file)
    assert cross["passed"] and cross["runtimeCode"] == anchored_code
    for variant, label in {
        "MarketCall.PassiveSell": "fundDestinationAsk",
        "MarketCall.PassiveBuy": "fundDestinationBid",
        "DelegationCall.BuyAndStake": "buyDestination",
        "DelegationCall.WithdrawAndSell": "sellSource",
        "DelegationCall.Withdraw": "exitDestinationInKind",
        "DelegationCall.Stake": "recipientRestake",
        "SubnetCall.Transfer": "sendAlpha",
        "EpochCall.SetRosterPolicy": "setCapacity",
    }.items():
        case = cross["cases"][label]
        assert (
            case["stage"] == "finalized dispatch"
            and case["error"] is None
            and case["fee"] == 100000
        )
        current.setdefault(variant, cross_file + "#/cases/" + label)
    children_file = "verified-private-v38-childkeys.json"
    child = load(LOCAL / children_file)
    assert child["passed"] and child["runtimeCode"] == anchored_code
    for variant, label in {
        "EpochCall.SetChildren": "setChildren",
        "EpochCall.SetChildTake": "setTake",
        "EpochCall.SetWeights": "childGrade",
    }.items():
        case = child["cases"][label]
        assert (
            case["error"] is None
            and case["stage"] == "finalized dispatch"
            and case["fee"] == 100000
        )
        current.setdefault(variant, children_file + "#/cases/" + label)
    current_topics = defaultdict(list)
    for scenario in ROWS:
        for action in scenario.get("silt38Variants", []):
            current_topics[action].append(scenario["topic"])
    assert set(current_topics) <= set(current)
    for name, vals in variants.items():
        frame = [
            dict(call=k, status="metadata declaration", **v)
            for k, v in calls[name].items()
        ]
        for r in frame:
            if r["call"] == "SiltTransactions.submit":
                r.update(
                    status="private signed submission",
                    receipt=(
                        "verified-v37-stake-identity-edges.json#/cases/buyAndStake"
                        if name == "silt37"
                        else "verified-private-v38-fee-upgrade.json#/cases/useColdGrant"
                    ),
                )
        lines(name + "-dispatch.jsonl", frame)
        for v in vals:
            topics = mapped.get(v["action"], [])
            v["pairedV37Topics"] = topics
            v["evidence"] = (
                "paired v37 variant in scoped flow"
                if topics and name == "silt37"
                else "v37 observation on same named variant"
                if topics
                else "metadata declaration"
            )
            if name == "silt38" and v["action"] in current_topics:
                v["pairedV38Topics"] = current_topics[v["action"]]
            if name == "silt38" and v["action"] in current:
                v["v38DirectReceipt"] = current[v["action"]]
                v["evidence"] = "direct private v38 exercise"
        lines(name + "-nested.jsonl", vals)
    assert set(current) <= {v["action"] for v in variants["silt38"]}
    nearest = set(calls["local499"]) & set(calls["finney498"])
    visible = [r for r in bt if not r["hidden"]]
    summary = {
        "upstreamCli": {
            "total": len(bt),
            "visible": len(visible),
            "hidden": len(bt) - len(visible),
            "literalStandaloneMatches": sum(r["literalPath"] for r in bt),
            "visibleLiteralMatches": sum(r["literalPath"] for r in visible),
            "rows": group_count(bt, "status"),
        },
        "siltCli": {
            "scope": group_count(silt, "scope"),
            "rows": group_count(silt, "status"),
        },
        "pairedScenarioRows": len(ROWS),
        "runtimes": {
            name: {
                "metadataSha256": m["sha256"],
                "pallets": len(m["pallets"]),
                "frameDispatch": len(calls[name]),
                "methods": sum(len(a["methods"]) for a in m["apis"]),
            }
            for name, m in md.items()
        },
        "upstreamDispatchRows": historical,
        "siltNested": {n: group_count(v, "kind") for n, v in variants.items()},
        "pairedV37NativeVariantCount": len(mapped),
        "directV38NativeVariantCount": len(current),
        "pairedRuntimeApiMethods": load(
            LOCAL / "verified-paired-v38-runtime-reads.json"
        )["upstreamMethodsCompared"],
        "runtimeDelta": {
            "local499Only": sorted(calls["local499"].keys() - nearest),
            "finney498Only": sorted(calls["finney498"].keys() - nearest),
            "changedNamedArgumentSignatures": sorted(
                k
                for k in nearest
                if signature(calls["local499"][k]) != signature(calls["finney498"][k])
            ),
            "changedFrameIndices": [
                k
                for k in sorted(nearest)
                if calls["local499"][k]["index"] != calls["finney498"][k]["index"]
                or calls["local499"][k]["palletIndex"]
                != calls["finney498"][k]["palletIndex"]
            ],
        },
        "scopePolicies": {
            **old["intentionalDifferences"],
            "consensus": {
                "testedPrivateV37AndV38": old["intentionalDifferences"]["consensus"],
                "proposedMigration": {
                    "protocol": "Stellar Consensus Protocol",
                    "lastMinedBlock": 400000,
                    "firstRequiredScpBlock": 400001,
                    "status": "Prototype. Migrating existing bonds and nominations and verifying SCP finality on the integrated release remain open.",
                    "design": "prototype/silt-scp/DESIGN.md",
                },
            },
        },
    }
    write("summary.json", summary)
    print(
        json.dumps({k: v for k, v in summary.items() if k != "scopePolicies"}, indent=2)
    )


if __name__ == "__main__":
    main()
