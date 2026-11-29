"""Package the Docker rehearsals with the exact source release and public evidence."""

import argparse
import gzip
import hashlib
import io
from pathlib import Path
import tarfile

ROOT = Path(__file__).resolve().parents[3]
RELEASE = "dist/silt-operator-testnet-v8.tar.gz"
RELEASE_HASH = "797d4a6a458013a88967d3d9e4491bb58a455352ada39a67be48eff474e28b15"
DIRECTORY = "silt-solo-docker"


def files():
    runner = "substrate/localnet/"
    kit = "packages/silt-testnet/"
    result = [
        "LICENSE",
        "NOTICE",
        RELEASE,
        RELEASE + ".sha256",
        "dist/silt-operator-testnet-v8-verification.json",
        kit + "docker/README.md",
        kit + "docker/Dockerfile",
        kit + "docker/RandomX.Dockerfile",
        kit + "docker/build_bundle.py",
    ]
    result.extend(
        runner + name
        for name in [
            "handoff.py",
            "checkpoint_partition.py",
            "docker_cpu.py",
            "mining_benchmark.py",
            "docker_workload.py",
            "docker_handoff.py",
            "docker_mining.py",
            "docker_timed_handoff.py",
            "verified-docker-image.json",
            "verified-docker-handoff.json",
            "verified-docker-mining.json",
            "verified-docker-mining.tar.gz",
            "verified-docker-cpu.json",
            "verified-docker-timed-prefix.json.gz",
            "verified-docker-timed-handoff.json",
        ]
    )
    return {name: (ROOT / name).read_bytes() for name in result}


def add(archive, name, data):
    item = tarfile.TarInfo(f"{DIRECTORY}/{name}")
    item.mode = 0o644
    item.size = len(data)
    archive.addfile(item, io.BytesIO(data))


def build(output):
    contents = files()
    if hashlib.sha256(contents[RELEASE]).hexdigest() != RELEASE_HASH:
        raise ValueError("release archive differs from the reviewed Docker build input")
    instructions = (
        "Start with `packages/silt-testnet/docker/README.md`. The build and run commands use "
        "paths relative to this directory. The original operator kit is under `dist/`.\n"
    )
    contents["START-HERE.md"] = instructions.encode()
    manifest = "".join(
        f"{hashlib.sha256(data).hexdigest()}  {name}\n"
        for name, data in sorted(contents.items())
    )
    contents["FILES.sha256"] = manifest.encode()
    with io.BytesIO() as out:
        with gzip.GzipFile(fileobj=out, mode="wb", filename="", mtime=0) as zipped:
            with tarfile.open(
                fileobj=zipped, mode="w", format=tarfile.USTAR_FORMAT
            ) as archive:
                for name, data in sorted(contents.items()):
                    add(archive, name, data)
        raw = out.getvalue()
    digest = hashlib.sha256(raw).hexdigest()
    checksum = Path(str(output) + ".sha256")
    if output.exists() or checksum.exists():
        raise FileExistsError("choose an unused output name")
    with output.open("xb") as f:
        f.write(raw)
    with checksum.open("x") as f:
        f.write(f"{digest}  {output.name}\n")
    print(digest, output.name)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    build(parser.parse_args().output)
