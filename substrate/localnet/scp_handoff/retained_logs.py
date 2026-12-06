"""Collect private rehearsal diagnostics before the fixture removes its containers."""

from pathlib import Path
import subprocess


def capture_container(directory, name):
    directory = Path(directory) / "logs"
    directory.mkdir(mode=0o700, exist_ok=True)
    with (directory / (name + ".log")).open("ab") as stream:
        for args in (["inspect", "--format", "{{json .State}}", name],
                     ["logs", "--timestamps", name]):
            result = subprocess.run(["docker", *args], stdout=stream, stderr=subprocess.STDOUT)
            if result.returncode:
                stream.write(f"docker {args[0]} exited {result.returncode}\n".encode())
