"""Compare every literal command in the pinned CLI inventory with its executable help entry."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import redirect_stderr, redirect_stdout
import hashlib
from io import StringIO
import json
import os
from pathlib import Path
import subprocess
import tempfile

from bittensor.cli.main import app
from typer.main import get_command

from capture_parity_cli import capture
from command_coverage import ROOT

BASE = Path(__file__).resolve().parents[1] / "parity_catalog"


def capture_help():
    tree = json.loads((BASE / "silt42-cli-trees.json").read_text())
    assert capture() == tree
    root = get_command(app)
    results = {"btcli": {}, "siltcli": {}}
    with tempfile.TemporaryDirectory() as folder:
        env = {k: v for k, v in os.environ.items() if not k.startswith(("BT_", "SILT"))}
        env.update(HOME=folder, NO_COLOR="1", COLUMNS="110", PYTHONDONTWRITEBYTECODE="1")

        def silt(path):
            call = subprocess.run(
                [str(ROOT / "siltcli"), *path.split(), "--help"],
                env=env,
                stdin=subprocess.DEVNULL,
                text=True,
                capture_output=True,
                timeout=25,
                cwd=folder,
            )
            assert call.returncode == 0 and "usage:" in call.stdout.lower(), (path, call.stderr)
            return path, hashlib.sha256(call.stdout.encode()).hexdigest()

        with ThreadPoolExecutor(max_workers=4) as pool:
            results["siltcli"] = dict(pool.map(silt, tree["siltcli"]))
        for entry in tree["btcli"]:
            path = entry["path"]
            buf = StringIO()
            with redirect_stdout(buf), redirect_stderr(buf):
                code = root.main(
                    args=[*path.split(), "--help"], prog_name="btcli", standalone_mode=False
                )
            output = buf.getvalue()
            assert code in (0, None) and "usage:" in output.lower(), path
            results["btcli"][path] = hashlib.sha256(output.encode()).hexdigest()
    return results


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("output", type=Path)
    a = p.parse_args()
    a.output.write_text(json.dumps(capture_help(), indent=2) + "\n")
