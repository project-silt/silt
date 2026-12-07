"""Check public command help and compare the executable command tree with successful scenario receipts."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
from unittest.mock import patch
from zipfile import ZipFile

from common import V36_PARTICIPANT_SCENARIOS, V36_SCENARIOS, CLI, CLIENT_OVERRIDE, RESULTS, ROOT, save_report


def parser_paths(script, entry):
    # Capture the real parser immediately before argument consumption or any dispatch.
    class Captured(Exception):
        pass

    paths = {}

    def walk(parser, prefix=()):
        children = next((a.choices for a in parser._actions if isinstance(a, argparse._SubParsersAction)), {})
        paths[prefix] = bool(children)
        for name, child in children.items():
            walk(child, (*prefix, name))

    def capture(parser, *args):
        walk(parser)
        raise Captured()

    fn = runpy.run_path(str(ROOT / script))[entry]
    try:
        with patch.object(argparse.ArgumentParser, "parse_known_args", capture):
            fn()
    except Captured:
        return paths
    raise AssertionError(f"did not capture parser for {script}")


def inventory():
    native = parser_paths("substrate/clients/siltcli", "parse_args")
    local = parser_paths("silt-localnet", "main")
    private = parser_paths("silt-testnet", "main")
    # The localnet forwards each wallet family to the client's parser.
    local.update({p: group for p, group in native.items() if p and (p[0],) in local and (p[0],) != p})
    local.update({p: True for p, group in native.items() if p in local and group})
    return {**native, **{("localnet", *p): group for p, group in local.items()},
            **{("testnet", *p): group for p, group in private.items()}}


def actions(paths):
    # Wallet overview and staking position execute with or without a child.
    return {" ".join(p) for p, group in paths.items() if p and (not group or p[-1] in ("wallet", "stake"))}


def help_check(paths, installed=False):
    env = {k: v for k, v in os.environ.items() if not k.startswith("SILT")}
    with tempfile.TemporaryDirectory(prefix="silt-help-") as temp:
        home = Path(temp)
        env.update(SILTCLI_HOME=str(home / "wallets"), SILT_LOCALNET_HOME=str(home / "personal"),
                   SILT_TESTNET_HOME=str(home / "private"), SILT_RPC="http://127.0.0.1:1")

        def check(argv):
            result = subprocess.run([CLIENT_OVERRIDE if installed else CLI, *argv], cwd=home, env=env,
                                    text=True, capture_output=True, timeout=30)
            if result.returncode or "usage:" not in result.stdout.lower() or result.stderr:
                raise AssertionError("help failed for " + " ".join(argv) + ": " + result.stderr)

        help_args = [(*p, "--help") for p in paths]
        forwarded = [] if installed else [("testnet", "cli", "--", *p, "--help") for p in paths
                                         if p[:1] not in (("localnet",), ("testnet",))]
        # Group menus also have to work from an uninitialized, offline checkout.
        bare = [p for p, group in paths.items() if group and (not p or p[-1] not in ("wallet", "stake"))]
        with ThreadPoolExecutor(max_workers=4) as workers:
            list(workers.map(check, help_args + forwarded + bare))
        assert not list(home.iterdir())
    return {"commandHelp": len(help_args), "privateForwardedHelp": len(forwarded), "bareMenus": len(bare)}


def summarize(paths, directory, installed=False, scope="all"):
    required = actions(paths)
    runs = ["nodes", "personal", "testnet", "owners", "owners-v35", "owner-aliases", "owner-aliases-localnet"]
    for family in ("accounts", "historical", "settlement"):
        runs.extend([family, family + "-localnet"])
    for family in ("markets", "participants", "grades"):
        for prefix in ("", "-plural"):
            runs.extend([family + prefix, family + prefix + "-localnet"])
    if installed:
        runs = [name for name in runs if not name.endswith("-localnet") and name not in ("personal", "testnet")]
    for regression in ("expired-grade", "registration-and-expiry"):
        if (directory / (regression + ".json")).is_file():
            runs.append(regression)
    scenarios = V36_SCENARIOS + (V36_PARTICIPANT_SCENARIOS if scope == "all" else ())
    candidate = {name + suffix: set(assertions) for _, name, assertions in scenarios
                 for suffix in (("",) if installed else ("", "-localnet"))}
    runs = [*runs, *candidate] if scope == "all" else list(candidate)
    evidence = {}
    observed = {}
    displayed = set()
    incomplete = []
    for name in runs:
        file = directory / (name + ".json")
        if not file.is_file():
            incomplete.append(name + " (missing)")
            continue
        report = json.loads(file.read_text())
        if not report.get("passed"):
            incomplete.append(name + " (failed)")
            continue
        if name in candidate:
            missing = candidate[name] - report.get("checks", {}).keys()
            if report.get("spec") != 36 or missing:
                incomplete.append(f"{name} (expected v36, missing assertions: {sorted(missing)})")
                continue
        rows = [row for row in report["commands"] if "expectedError" not in row]
        evidence[name] = {"executionsRecorded": len(rows), "receiptSha256": hashlib.sha256(file.read_bytes()).hexdigest(),
                          "genesis": report["genesis"], "checks": sorted(report["checks"])}
        evidence[name]["finalizedActions"] = sorted({row["command"] for row in rows if row.get("finalized")})
        if "runtimeCodeHash" in report:
            evidence[name]["runtimeCodeHash"] = report["runtimeCodeHash"]
        if "spec" in report:
            evidence[name]["runtimeSpec"] = report["spec"]
        for cmd in {row["command"] for row in rows} & required:
            observed.setdefault(cmd, []).append(name)
        for row in rows:
            if row.get("format") == "text" or row.get("textRendererChecked"):
                displayed.add(row["command"])
    return {"scope": scope, "allActionsExercised": not (required - observed.keys() or incomplete),
            "requiredActions": len(required), "coveredActions": len(observed),
            "missingActions": sorted(required - observed.keys()), "incompleteRuns": incomplete,
            "directActions": sum(a.split()[0] not in ("localnet", "testnet") for a in required),
            "personalActions": sum(a.startswith("localnet ") for a in required),
            "privateManagementActions": sum(a.startswith("testnet ") for a in required),
            "scenarios": evidence, "coverage": dict(sorted(observed.items())),
            "commandsWithHumanOutputChecks": sorted(displayed & required)}


def verified_wheel(path):
    # The distribution check uses the same virtual environment as the tested entry point.
    python = Path(CLIENT_OVERRIDE).parent / "python"
    module = subprocess.check_output([python, "-I", "-c", "import project_silt_cli; print(project_silt_cli.__file__)"],
                                     text=True).strip()
    package = Path(module).parent
    with ZipFile(path) as archive:
        files = [p for p in archive.namelist() if p.startswith("project_silt_cli/") and not p.endswith("/")]
        required = {"project_silt_cli/__init__.py", "project_silt_cli/client/siltcli",
                    "project_silt_cli/bin/silt-wallet", "project_silt_cli/bin/silt-custody"}
        if not required.issubset(files):
            raise ValueError("the supplied file is missing required Silt wheel members")
        for name in files:
            installed = package / Path(name).relative_to("project_silt_cli")
            if archive.read(name) != installed.read_bytes():
                raise ValueError(f"installed file differs from the supplied wheel: {name}")
    return {"filename": path.name, "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
            "installedPackageFilesMatched": len(files)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results", type=Path, default=RESULTS)
    parser.add_argument("--output", type=Path, help="write the verified aggregate JSON here")
    parser.add_argument("--scope", choices=("all", "v36"), default="all", help="required scenario receipts")
    parser.add_argument("--help-only", action="store_true", help="exercise parser help and bare menus only")
    parser.add_argument("--installed", action="store_true", help="audit the standalone client set in SILT_CHECK_CLIENT")
    parser.add_argument("--wheel", type=Path, help="verify the tested virtual environment against this wheel")
    args = parser.parse_args()
    if args.wheel and not args.installed:
        parser.error("--wheel requires --installed")
    paths = inventory()
    if args.installed:
        if not CLIENT_OVERRIDE:
            parser.error("--installed requires SILT_CHECK_CLIENT")
        paths = {p: group for p, group in paths.items() if p[:1] not in (("localnet",), ("testnet",))}
    help_result = help_check(paths, args.installed)
    print(json.dumps(help_result), flush=True)
    if args.help_only:
        return
    report = summarize(paths, args.results, args.installed, args.scope)
    if args.wheel:
        report["wheel"] = verified_wheel(args.wheel)
    report["help"] = help_result
    report["passed"] = not report["incompleteRuns"] and (args.scope == "v36" or report["allActionsExercised"])
    if args.output:
        save_report(args.output, report)
    summary = {k: v for k, v in report.items() if k not in ("coverage", "scenarios", "commandsWithHumanOutputChecks")}
    if args.scope == "v36":
        summary["unexercisedActionCount"] = len(summary.pop("missingActions"))
    print(json.dumps(summary, indent=2))
    if not report["passed"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
