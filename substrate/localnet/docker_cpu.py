"""Compare the shipped SILT nonce loop and upstream RandomX on the same four native Docker CPUs.

Run on an idle machine. The image build uses the official RandomX v1.2.3 source archive
and the pinned Silt v8 operator image. Pass --archive to use an existing source download.
Each measurement container has no network, no capabilities, a read-only root and 3 GiB of memory.
Example: python3 substrate/localnet/docker_cpu.py --cpu 'Apple M5, 32 GB' --report cpu-run.json
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.request

SOURCE = "https://codeload.github.com/tevador/RandomX/tar.gz/refs/tags/v1.2.3"
ARCHIVE_HASH = "096af0bbe9d0dfeed6962c8541cd8f705a7ee2cfc2a6f433bcecc56941b720b8"
SILT_HASH = "797d4a6a458013a88967d3d9e4491bb58a455352ada39a67be48eff474e28b15"
RX = "/usr/local/bin/randomx-benchmark"
SELFTEST = "/usr/local/bin/randomx-tests"
SHA = "/usr/local/bin/miner_benchmark"


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def inside(mode, cpu):
    """Runs as the default unprivileged user in the isolated measurement container."""
    import resource

    sys.path.insert(0, "/opt/silt/substrate/localnet")
    import mining_benchmark

    if mode == "selftest":
        text = subprocess.check_output([SELFTEST], text=True, stderr=subprocess.STDOUT)
        if "All tests PASSED" not in text:
            raise RuntimeError("RandomX self-test did not report a complete pass")
        skipped = [line for line in text.splitlines() if re.search(r"\[\s*\d+\].*SKIPPED", line)]
        passed = [line for line in text.splitlines() if re.search(r"\[\s*\d+\].*PASSED", line)]
        if not passed:
            raise RuntimeError("unable to count RandomX self-test results")
        result = dict(
            binary_sha256=digest(SELFTEST),
            passed=len(passed),
            skipped=skipped,
            output_sha256=hashlib.sha256(text.encode()).hexdigest(),
        )
    elif mode == "light":
        # A fresh container records a light verifier's resident memory, separately from the full dataset.
        args = [RX, "--verify", "--jit", "--threads", "1", "--init", "4", "--nonces", "256"]
        text = subprocess.check_output(args, text=True)
        ms = re.search(r"Performance: ([\d.]+) ms per hash", text)
        if ms is None or "hardware AES mode" not in text:
            raise RuntimeError("unexpected light verification result")
        result = dict(
            arguments=args[1:],
            milliseconds_per_hash=float(ms[1]),
            result=re.search(r"Calculated result: ([0-9a-f]{64})", text)[1],
            max_rss_kib=resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss,
            output_sha256=hashlib.sha256(text.encode()).hexdigest(),
        )
    else:
        result = mining_benchmark.run(Path(SHA), Path(RX), cpu)
        previous = json.loads(
            Path("/opt/silt/substrate/localnet/verified-mining-benchmark.json").read_bytes()
        )
        identity = ("mode", "threads", "nonces", "result")
        measured = [tuple(row[k] for k in identity) for row in result["randomX"]]
        reference = [tuple(row[k] for k in identity) for row in previous["randomX"]]
        if measured != reference:
            raise ValueError("RandomX outputs differ from the packaged reference workloads")
        result.update(
            reference_outputs_matched=True,
            peak_child_rss_kib=resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss,
            compiler_tools=Path("/usr/local/share/randomx/tools.txt").read_text().splitlines(),
            benchmark_driver_sha256=digest("/opt/silt/substrate/localnet/mining_benchmark.py"),
        )
    cpus = sorted(os.sched_getaffinity(0))
    cgroup = Path("/sys/fs/cgroup")
    result["limits"] = dict(
        cpuset=cpus,
        cpu_max=(cgroup / "cpu.max").read_text().strip(),
        memory_max_bytes=int((cgroup / "memory.max").read_text()),
        swap_max_bytes=int((cgroup / "memory.swap.max").read_text()),
    )
    if (
        len(cpus) != 4
        or result["limits"]["memory_max_bytes"] != 3 * 1024**3
        or result["limits"]["swap_max_bytes"] != 0
    ):
        raise ValueError("CPU/memory limits differed from requested measurement")
    return result


def docker(*args, stdin=None):
    return subprocess.check_output(["docker", *map(str, args)], input=stdin, text=True).strip()


def measure(args):
    image = json.loads(docker("image", "inspect", args.image))[0]
    server = json.loads(docker("version", "--format", "{{json .Server}}"))
    engine = json.loads(docker("info", "--format", "{{json .MemTotal}}"))
    if (
        image["Config"]["Labels"].get("org.silt.archive.sha256") != SILT_HASH
        or image["Os"] != "linux"
        or image["Architecture"] != server["Arch"]
    ):
        raise ValueError("build the native Linux Silt v8 image before measuring")
    if engine < 4 * 1024**3:
        raise ValueError("provide at least 4 GiB RAM to Docker for the 3 GiB measurement container")
    cpus = json.loads(
        docker(
            "run",
            "--rm",
            "--network",
            "none",
            "--cap-drop",
            "ALL",
            args.image,
            "python3",
            "-c",
            "import os,json;print(json.dumps(sorted(os.sched_getaffinity(0))[:4]))",
        )
    )
    if len(cpus) != 4:
        raise ValueError("this 1/4-thread comparison needs four available native vCPUs")
    with tempfile.TemporaryDirectory(prefix="silt-randomx-build-") as tmp:
        context = Path(tmp)
        archive = context / "RandomX-v1.2.3.tar.gz"
        if args.archive:
            shutil.copyfile(args.archive, archive)
        else:
            with urllib.request.urlopen(SOURCE, timeout=60) as response, archive.open("xb") as target:
                shutil.copyfileobj(response, target)
        if digest(archive) != ARCHIVE_HASH:
            raise ValueError("RandomX source archive checksum mismatch")
        buildfile = Path(__file__).resolve().parents[2] / "packages/silt-testnet/docker/RandomX.Dockerfile"
        subprocess.run(
            [
                "docker",
                "build",
                "--build-arg",
                "SILT_IMAGE=" + args.image,
                "-f",
                str(buildfile),
                "--iidfile",
                str(context / "image.id"),
                str(context),
            ],
            env={**os.environ, "BUILDX_GIT_INFO": "0", "BUILDX_GIT_LABELS": "0"},
            check=True,
        )
        tested = (context / "image.id").read_text().strip()
        bounds = [
            "--rm",
            "--interactive",
            "--network",
            "none",
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
            "--user",
            "65534:65534",
            "--read-only",
            "--tmpfs",
            "/tmp:rw,nosuid,nodev,size=16m",
            "--pids-limit",
            "64",
            "--cpuset-cpus",
            ",".join(map(str, cpus)),
            "--cpus",
            "4",
            "--memory",
            "3g",
            "--memory-swap",
            "3g",
        ]
        payload = Path(__file__).read_text()

        def run(mode):
            return json.loads(
                docker(
                    "run",
                    *bounds,
                    tested,
                    "python3",
                    "-",
                    "--inside",
                    mode,
                    "--cpu",
                    args.cpu,
                    stdin=payload,
                )
            )

        print("Checking the RandomX implementation.", flush=True)
        checks = run("selftest")
        print("Measuring one- and four-thread workloads.", flush=True)
        comparisons = run("throughput")
        print("Measuring an isolated light verifier.", flush=True)
        light = run("light")
        if light["result"] != comparisons["randomX"][-1]["result"]:
            raise ValueError("isolated light verification produced a different work digest")
    return dict(
        scope="Single host, native Linux in Docker; SHA-384 and RandomX have distinct units of work.",
        host_cpu=args.cpu,
        host_system=platform.system(),
        engine=server["Version"],
        engine_arch=server["Arch"],
        engine_memory_bytes=engine,
        source_url=SOURCE,
        source_sha256=ARCHIVE_HASH,
        silt_archive_sha256=SILT_HASH,
        silt_image_id=image["Id"],
        randomx_image_id=tested,
        build_recipe_sha256=digest(buildfile),
        selftest=checks,
        throughput=comparisons,
        isolated_light_verification=light,
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inside", choices=("selftest", "light", "throughput"), help=argparse.SUPPRESS)
    parser.add_argument("--cpu", required=True, help="native host CPU model and installed memory")
    parser.add_argument(
        "--archive", type=Path, help="local upstream v1.2.3 .tar.gz; default downloads the checked release"
    )
    parser.add_argument("--report", type=Path)
    parser.add_argument("--image", default="silt-operator:v8-local")
    args = parser.parse_args()
    if args.inside:
        print(json.dumps(inside(args.inside, args.cpu)))
        return
    if not args.report or args.report.exists():
        parser.error("provide a fresh --report path")
    result = measure(args)
    with args.report.open("x") as target:
        json.dump(result, target, indent=2)
        target.write("\n")


if __name__ == "__main__":
    main()
