"""Keep a private fixture's network namespace alive while its operator processes crash."""

import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time


def run(argv):
    state = Path("/state")
    trigger = state / "rehearsal-stop-at"
    marker = state / "rehearsal-process.json"
    generation = 0
    while True:
        process = subprocess.Popen(argv, start_new_session=True)
        generation += 1

        def record(running):
            tmp = marker.with_suffix(".new")
            tmp.write_text(json.dumps(dict(generation=generation, pid=process.pid, running=running)))
            tmp.replace(marker)

        record(True)
        while process.poll() is None:
            if trigger.exists():
                height = int(trigger.read_text())
                try:
                    checkpoint = json.loads((state / "signer.json").read_bytes())
                except FileNotFoundError:
                    # The durable witness can be ahead while the primary journal is replaced.
                    time.sleep(0.05)
                    continue
                if checkpoint["height"] >= height:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()
                    record(False)
                    while trigger.exists():
                        time.sleep(0.1)
                    break
            time.sleep(0.05)
        else:
            return process.returncode or 1


if __name__ == "__main__":
    sys.exit(run(sys.argv[1:]))
