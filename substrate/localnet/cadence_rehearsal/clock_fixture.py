"""Apply a fixed clock offset to one disposable validator process, and read back its first sample."""
from pathlib import Path
import secrets
import tempfile

from sdk_docker import LAUNCH, STOP, docker, require, wait

HERE = Path(__file__).resolve().parent
TOOLCHAIN = "silt-sdk-toolchain:snapshot-20261123"
LIBRARY = "/tmp/silt-slot-clock.so"
SAMPLE = "/tmp/silt-slot-clock-sample"


def set_skew(node, offset_ms):
    require(node.validator and isinstance(offset_ms, int) and 0 < abs(offset_ms) <= 1000,
            "select a validator and a nonzero offset of at most one second")
    compiler = "silt-clock-build-" + secrets.token_hex(5)
    docker("create", "--pull=never", "--name", compiler, "--network", "none", TOOLCHAIN, "sleep", "infinity")
    try:
        docker("start", compiler)
        docker("cp", HERE / "offset_clock.c", compiler + ":/tmp/clock.c")
        docker("exec", compiler, "cc", "-Wall", "-Werror", "-std=c11", "-O2", "-fPIC", "-shared",
               f"-DCLOCK_OFFSET_MS={offset_ms}", "/tmp/clock.c", "-o", LIBRARY, "-ldl")
        with tempfile.TemporaryDirectory() as tmp:
            local = Path(tmp) / "clock.so"
            docker("cp", compiler + ":" + LIBRARY, local)
            docker("cp", local, node.name + ":" + LIBRARY + ".next")
    finally:
        docker("rm", "-f", compiler)

    node.inside("python3", "-c", STOP)
    node.inside("mv", LIBRARY + ".next", LIBRARY)
    node.inside("python3", "-c", "from pathlib import Path; Path(" + repr(SAMPLE) + ").unlink(missing_ok=True)")
    # env execs the node in place after the ordinary launcher has installed its log and PID file.
    docker("exec", "-d", node.name, "python3", "-c", LAUNCH, "env", "LD_PRELOAD=" + LIBRARY, *node.command(None))
    wait("clock-offset validator rejoined", lambda: node.rpc("system_localPeerId") == node.id, 140)
    pid = int(node.inside("cat", "/silt/node.pid"))
    sampled_pid, sec, ns, shifted_sec, shifted_ns = map(int, node.inside("cat", SAMPLE).split())
    require(sampled_pid == pid and LIBRARY in node.inside("cat", f"/proc/{pid}/maps"),
            "clock sample did not come from the validator process")
    measured_ns = (shifted_sec - sec) * 1_000_000_000 + shifted_ns - ns
    require(measured_ns == offset_ms * 1_000_000, "node's wall-clock sample differs from the requested offset")
    return dict(requestedMs=offset_ms, measuredInValidatorNs=measured_ns, clock="CLOCK_REALTIME",
                monotonicClock="system", sampleMatchedNodePid=True,
                nodeExecutableSha256=node.inside("sha256sum", "/usr/local/bin/silt-sdk-node").split()[0])
