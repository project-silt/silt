"""Cross-check the current private SCP command tree and the wire surface against pinned upstream evidence."""
from pathlib import Path
import argparse
import json
from collections import Counter
from command_coverage import actions, inventory
from parity_catalog import BASE, cli_rows, dispatch, load, silt_variants, lines, write
from parity_scenarios import ROWS


def wire_policy(family, name):
    if family == "System":
        return "FRAME declaration outside the Silt transaction pool"
    if family == "SiltTransactions":
        if name == "begin": return "mining inherent before the terminal height"
        if name == "begin_pos": return "legacy consensus inherent disabled on SCP"
        if name == "begin_scp_bonded": return "private v43 node-created bonded vote and attendance inherent"
        if name == "begin_scp_pages": return "private v42 node-created paged attendance inherent"
        if name == "begin_scp": return "post-terminal attendance inherent"
        if name == "submit": return "ML-DSA authenticated transaction wrapper"
        return "permissioned release authority and notice required"
    if family == "StakeCall":
        if name in {"UnbondSelf","UnbondNomination","Withdraw"}: return "exit only on migrated chains under legacy withdrawal rules"
        return "native NPoS action disabled on SCP"
    if family == "Action" and name in {"Bond","Nominate"}: return "native NPoS action disabled on SCP"
    if family == "RewardBuyCall":
        return {"Configure":"historical staking-income consent; refused on active SCP",
                "ConfigureAttendance":"explicit opt-in against new native attendance earnings",
                "Cancel":"return pending escrow and end future reservations"}[name]
    if name == "BondScpParticipation": return "fixed nonredeemable 10 SILT attendance bond"
    if name in {"CommitTimedWeights","CommitTimedMechanismWeightsFor","Timed"}: return "new drand grades disabled"
    if name in {"RelayTimedWeights","Relay"}: return "historical outstanding grade relay only"
    if name == "ScheduleGradePolicy": return "policy setting subject to post-quantum grade restrictions"
    if family in {"EconomicCall","Action"} and name in {"Stake","Paid","RewardBuy","Epoch","Subnet","Market","Service","Delegation","Custody"}:
        return "wrapper; inspect the selected nested variant"
    return {"Action":"native transfer", "EconomicCall":"native payment or fee sponsorship",
            "Change":"permissioned release governance", "EpochCall":"subnet scoring, parameters or worker lifecycle",
            "Grade":"subnet manual commitment or reveal", "SubnetCall":"subnet ownership, membership or work",
            "MarketCall":"funded subnet order book", "ServiceCall":"service contracts", "Call":"custody migration",
            "DelegationCall":"subnet token delegation, separate from SCP attendance"}[family]


def command_policy(path):
    parts = path.replace("_","-").split()
    if parts[0] in ("localnet","testnet"):
        if parts[0] == "testnet" or len(parts)==1: return "private launcher operation"
        parts = parts[1:]
    command = " ".join(parts)
    if command in ("bond","stake bond","nominate","set-payee","stake set-payee","rotate-session"):
        return "historical NPoS write; closed on active SCP"
    if command in ("unbond","unstake","withdraw","stake withdraw"): return "legacy native positions on migrated SCP only"
    if command in ("stake add","stake remove"): return "subnet trading/staking with --netuid; native side follows SCP migration rules"
    if command in ("validate","mine"): return "historical node launcher; mining ends at terminal, NPoS validation cannot authorize SCP"
    if command in ("election","validators","stake","stake list","rewards","stake rewards","status"): return "consensus-aware account or chain read"
    if command == "verify-scp-finality": return "read and independently verify private bonded SCP history"
    if command == "participate": return "explicit SCP attendance enrollment"
    if "buy-plan" in parts[-1]: return "SCP attendance purchase plan or legacy escrow"
    if parts[-1] == "timed-weights": return "new drand grade disabled"
    if parts[-1] in ("timed-grade","relay-grades"): return "read or relay historical grades"
    if parts[0] in ("legacy-wallet",): return "historical classical identity tools; no classical v41 spending"
    if parts[0] in ("subnet","subnets","sudo","hparams","weights","axon","tx","query","market") or command=="stake move":
        return "subnet or market operation; does not select the SCP quorum"
    if command in ("wallet approve-release","wallet accept-steward"): return "release stewardship independent of consensus membership"
    if parts[0] in ("wallet","addresses","config","transfer"): return "account, transfer or local settings"
    return "local launcher operation"


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--trees",type=Path,required=True)
    parser.add_argument("--help-result",type=Path,required=True)
    args=parser.parse_args()
    trees=json.loads(args.trees.read_bytes())
    if trees["btcli"] != load(BASE/"cli-trees.json")["btcli"]:
        raise ValueError("the installed upstream command handlers differ from the pinned comparison")
    assert set(trees["siltcli"]) == actions(inventory())
    bt, commands = cli_rows(trees,ROWS)
    browser = load(BASE.parent / "scp_handoff/verified-v41-browser-wallet.json")
    ledger = load(BASE.parent / "scp_handoff/verified-v41-attendance-plan.json")
    live = {"participate": "previewed attendance bond and complete fee",
            "subnet set-buy-plan": "previewed purchase from SCP attendance",
            "transfer": "funded the browser wallet and observed finality",
            "status": "detected SCP at the finalized head"}
    retired = ("stake set-payee", "stake bond", "stake add", "set-payee", "rotate-session", "nominate", "bond")
    for argv in browser["retiredNativeCommandsRejected"]:
        path = next(key for key in retired if argv.startswith(key + " "))
        live[path] = "rejected historical native operation at SCP preflight"
    assert browser["cliFunding"]["state"] == "finalized" and browser["cliConsensus"] == "SCP"
    prior={r["path"] for r in map(json.loads,(BASE/"siltcli-rows.jsonl").read_text().splitlines())}
    for r in commands:
        r["scpPolicy"] = command_policy(r["path"])
        if r["scope"] == "standalone" and r["path"] in live:
            r["v41LiveCheck"] = live[r["path"]]
        if r["path"] not in prior: r["installedParserHelp"]=None
    meta=load(BASE/"silt41-metadata.json")
    native=dispatch(meta)
    dispatches=[{"call":key,**r,"scpPolicy":wire_policy(*key.split("."))} for key,r in native.items()]
    nested=silt_variants(meta)
    for r in nested: r["scpPolicy"]=wire_policy(*r["action"].split("."))
    refs=list(map(json.loads,(BASE/"local499-dispatch.jsonl").read_text().splitlines()))
    for r in refs:
        r["v41FrameNameDeclared"]=r["call"] in native
        r["v41NestedPolicies"]={v["action"]:v["scpPolicy"] for v in nested if v["action"] in r["siltVariants"]}
    for name, rows in (("silt41-cli",commands),("silt41-dispatch",dispatches),("silt41-nested",nested),
                       ("silt41-btcli",bt),("silt41-vs-local499",refs)):
        lines(name+".jsonl",rows)
    write("silt41-summary.json",dict(
        runtime=41,upstream=trees["distribution"],helpChecks=json.loads(args.help_result.read_bytes()),
        parserSha256=trees["siltParserSha256"],commandPaths=dict(Counter(r["scope"] for r in commands)),
        upstreamPaths=len(bt),upstreamLocalDispatches=len(refs),siltFrameDeclarations=len(native),
        nestedVariants=len(nested),runtimeApis=sum(len(a["methods"]) for a in meta["apis"]),
        standalonePathsWithV41LiveCliEvidence=len(live),
        signedNativeCallsRejectedOnV41=list(ledger["obsoleteSignedCallsRejected"]),
        upstreamCliEvidence=dict(Counter(r["status"] for r in bt)),
        upstreamDispatchEvidence=dict(Counter(r["status"] for r in refs)),
        metadataSha256=meta["sha256"],pairedScenarioCount=len(ROWS),
        upstreamPairedDispatches=sum(r["status"]=="paired dispatch in scoped flow" for r in refs),
        scope="All paths and wire declarations inventoried. Help checks run offline. Historical paired executions retain their prior runtime versions."
    ))


if __name__ == "__main__":
    main()
