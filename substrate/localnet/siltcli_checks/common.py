"""Run the public CLI against a new practice chain and save public command receipts."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

LOCALNET = Path(__file__).resolve().parents[1]
ROOT = LOCALNET.parents[1]
sys.path.insert(0, str(LOCALNET))
from sdk_graded_work import practice_node
from docker_handoff import docker
from personal_rehearsal import wait_for
from silt_cli_status import consensus

CLI = ROOT / "siltcli"
CLIENT_OVERRIDE = os.environ.get("SILT_CHECK_CLIENT")
RESULTS = Path(os.getenv("SILT_CHECK_RESULTS", ROOT / ".runs/siltcli-complete")).expanduser().resolve()

if not __debug__:
    raise RuntimeError("run the CLI checks with Python assertions enabled")

TEST_DIFFICULTY = 600_000

# Scenario module, receipt basename and the block-backed assertions required of it.
V36_SCENARIOS = (
    ("endpoint_identity", "endpoint-identity-v36", ("identity", "serving", "stockCreateCost", "stockIdentity")),
    ("owner_hotkey", "owner-hotkey", ("designatedHotkey",)),
    ("owner_weight_exception", "owner-weight-exception", ("ownerWeightException",)),
    ("hyperparameters", "owner-hyperparameters", ("hyperparameters", "ownerAliases")),
    ("subnet_stake", "subnet-stake", ("fundedStake",)),
)

V36_PARTICIPANT_SCENARIOS = (
    ("stake_move", "stake-move", ("sameSubnetMove",)),
    ("validator_election", "ordinary-validator-election", ("ordinaryValidatorElection",)),
    ("stake_book_edges", "stake-book-edges", ("stakeEdges",)),
    ("grade_limits", "owner-grade-limits", ("stockNativeRaw", "gradeLimits")),
)


def prepare_test_genesis(home, env):
    """Regenerate only the initial PoW difficulty, before this new practice chain starts."""
    if any(home.iterdir()):
        raise ValueError("the CLI rehearsal requires an empty practice directory")
    init = "import runpy,sys; local=runpy.run_path(sys.argv[1]);\nwith local['lock'](): local['initialize']()"
    subprocess.run([sys.executable, "-c", init, ROOT / "silt-localnet"], env=env, check=True)
    metadata_path = home / "localnet.json"
    metadata = json.loads(metadata_path.read_text())
    assert metadata["genesis"] is None
    params_path = home / "parameters.json"
    params = json.loads(params_path.read_text())
    params["difficulty"] = TEST_DIFFICULTY
    raw = json.loads(docker("run", "--rm", "--network", "none", "-i", metadata["image"], "silt-sdk-node",
                            "build-spec", "--parameters", "/dev/stdin", "--runtime-wasm",
                            "/usr/local/share/silt/runtime.wasm", input_text=json.dumps(params), timeout=120))
    chain_path = home / "chain.json"
    spec = json.loads(chain_path.read_text())
    spec["genesis"] = raw["genesis"]
    raw_bytes = (json.dumps(spec, separators=(",", ":")) + "\n").encode()
    metadata["spec_sha256"] = hashlib.sha256(raw_bytes).hexdigest()
    params_path.write_text(json.dumps(params, indent=2) + "\n")
    chain_path.write_bytes(raw_bytes)
    metadata_path.write_text(json.dumps(metadata, indent=2) + "\n")


def command_path(words):
    group = words[0]
    if group in ("subnet", "subnets", "sudo", "hparams", "axon", "weights", "tx", "query",
                 "wallet", "legacy-wallet", "market", "stake", "config", "addresses"):
        if len(words) > 1 and not words[1].startswith("-"):
            return group + " " + words[1]
    return group


def save_report(path, report):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", dir=path.parent, delete=False) as output:
        json.dump(report, output, indent=2, ensure_ascii=False)
        output.write("\n")
    os.replace(output.name, path)


class Scenario:
    def __init__(self, directory, home, chain, operator, meta, report, plural=False, localnet=False):
        self.directory, self.home = directory, home
        self.chain, self.operator, self.meta = chain, operator, meta
        self.report, self.plural = report, plural
        self.localnet = localnet
        self.launcher_env = {}

    def invoke(self, account, words, *, machine, password=None, input_text=None):
        words = list(map(str, words))
        if self.plural and words[0] in ("subnet", "subnets"):
            words[0] = "subnets" if words[0] == "subnet" else "subnet"
        path = command_path(words)
        env = {k:v for k,v in os.environ.items() if not k.startswith("SILT")}
        env["SILTCLI_CONFIG"] = str(self.directory / "cli-config.json")
        cmd = [CLIENT_OVERRIDE or CLI, "--home", self.home / "wallets", "--rpc", self.chain.endpoint,
               "--genesis", self.chain.genesis, "--account", account]
        if not CLIENT_OVERRIDE or self.report["scenario"] == "historical":
            cmd.extend(["--wallet-bin", self.chain.wallet])
        if machine:
            cmd.append("--json")
        if self.localnet:
            env["SILT_LOCALNET_HOME"] = str(self.home)
            env.update(self.launcher_env)
            wallets = self.home / "wallets"
            words = [str(Path("/wallets") / Path(word).relative_to(wallets))
                     if Path(word).is_relative_to(wallets) else word for word in words]
            cmd = [CLI, "localnet", "--account", account]
            if machine:
                words.append("--json")
            path = "localnet " + path
        with tempfile.TemporaryFile() as secret:
            if password is not None:
                secret.write((password + "\n").encode() * 4)
                secret.seek(0)
                env["SILT_WALLET_PASSWORD_FD"] = str(secret.fileno())
            completed = subprocess.run([*cmd, *words], cwd=self.directory, env=env, text=True, capture_output=True,
                                       input=input_text, pass_fds=(secret.fileno(),) if password is not None else (),
                                       timeout=240)
        if completed.returncode:
            raise RuntimeError(f"{path} exited {completed.returncode}: {completed.stderr.strip()}")
        result = json.loads(completed.stdout) if machine else completed.stdout
        entry = {"command": path, "format": "json" if machine else "text"}
        if machine and words[0] in ("subnet", "subnets") and words[1] != "prepare-reveal":
            from subnet_output import check_subnet_text
            check_subnet_text(self.chain, words, result)
            entry["textRendererChecked"] = True
        if isinstance(result, dict):
            receipt = result.get("receipt")
            if isinstance(receipt, dict) and receipt.get("error") is not None:
                raise AssertionError(f"{path} returned a failed execution receipt")
            entry.update({key: result[key] for key in ("block","height","extrinsic_hash","finalized","state")
                          if isinstance(result.get(key), (int, str, bool))})
        self.report["commands"].append(entry)
        return result

    def cli(self, account, *words, password=None, input_text=None):
        return self.invoke(account, words, machine=True, password=password, input_text=input_text)

    def text(self, account, *words):
        return self.invoke(account, words, machine=False)

    def note(self, key, value):
        self.report["checks"][key] = value


def run_scenario(name, exercise):
    parser = argparse.ArgumentParser(description=exercise.__doc__)
    parser.add_argument("--image", default="silt-runtime-payee:upgrade")
    parser.add_argument("--wallet-bin", type=Path, default=ROOT / ".runs/siltcli/bin/silt-wallet")
    parser.add_argument("--output", type=Path)
    parser.add_argument("--plural", action="store_true", help="swap subnet and subnets for a second independent run")
    parser.add_argument("--localnet", action="store_true", help="invoke the personal Docker launcher for each action")
    args = parser.parse_args()
    target = args.output or RESULTS / (name + ("-plural" if args.plural else "") + ("-localnet" if args.localnet else "") + ".json")
    # Setup invokes the personal launcher as well. Isolate its inherited account and network settings.
    for key in list(os.environ):
        if key.startswith("SILT"):
            del os.environ[key]
    report = {"scenario": name, "passed": False, "started": datetime.now(timezone.utc).isoformat(),
              "commands": [], "checks": {}}
    try:
        with tempfile.TemporaryDirectory(prefix="silt-check-" + name + "-") as tmp:
            directory = Path(tmp).resolve()
            home = directory / "practice"
            home.mkdir(mode=0o700)
            with practice_node(home, args.image, args.wallet_bin.resolve(), prepare_test_genesis) as (chain, operator, meta):
                # A funded election may come after the minimum height on a busy host.
                staking = wait_for(lambda: consensus(chain, chain.head()[1]), lambda state: state["pos"],
                                   "finalized staking state")
                assert consensus(chain, chain.genesis)["nextDifficulty"] == TEST_DIFFICULTY
                report.update(genesis=chain.genesis, image=meta["image"], genesisDifficulty=TEST_DIFFICULTY,
                              firstElectionHeight=staking["firstElectionHeight"],
                              terminalMiningHeight=staking["terminalMiningHeight"],
                              spec=chain.call("state_getRuntimeVersion", chain.head()[1])["specVersion"])
                if report["spec"] >= 35:
                    report["runtimeCodeHash"] = chain.call("state_getStorageHash", "0x3a636f6465", chain.head()[1])
                exercise(Scenario(directory, home, chain, operator, meta, report, args.plural, args.localnet))
        report["passed"] = True
    finally:
        save_report(target, report)
    print(f"{name} passed ({len(report['commands'])} CLI calls). {target}", flush=True)
