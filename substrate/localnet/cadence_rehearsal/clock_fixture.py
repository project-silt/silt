"""Change one disposable validator’s clock and verify the offset inside that process."""
from pathlib import Path
import secrets
import tempfile

from sdk_docker import LAUNCH, STOP, docker, require, wait

HERE = Path(__file__).resolve().parent
TOOLCHAIN = "silt-sdk-toolchain:snapshot-20261123"
LIBRARY = "/tmp/silt-slot-clock.so"
DIRECTION = "/tmp/silt-slot-clock-direction"
SAMPLES = {True: "/tmp/silt-slot-clock-fast-sample", False: "/tmp/silt-slot-clock-slow-sample"}


def set_skew(node, offset_ms):
    require(node.validator and isinstance(offset_ms, int) and 0 < abs(offset_ms) <= 1000,
            "select a validator and a nonzero offset of at most one second")
    compiler = "silt-clock-build-" + secrets.token_hex(5)
    docker("create", "--pull=never", "--name", compiler, "--network", "none", TOOLCHAIN, "sleep", "infinity")
    try:
        docker("start", compiler)
        docker("cp", HERE / "offset_clock.c", compiler + ":/tmp/clock.c")
        docker("exec", compiler, "cc", "-Wall", "-Werror", "-std=c11", "-O2", "-fPIC", "-shared",
               f"-DCLOCK_OFFSET_MS={abs(offset_ms)}", "/tmp/clock.c", "-o", LIBRARY, "-ldl")
        with tempfile.TemporaryDirectory() as tmp:
            local = Path(tmp) / "clock.so"
            docker("cp", compiler + ":" + LIBRARY, local)
            docker("cp", local, node.name + ":" + LIBRARY + ".next")
    finally:
        docker("rm", "-f", compiler)

    node.inside("python3", "-c", STOP)
    node.inside("mv", LIBRARY + ".next", LIBRARY)
    node.inside("python3", "-c", "from pathlib import Path; import sys; "
                "[Path(p).unlink(missing_ok=True) for p in sys.argv[1:]]", *SAMPLES.values())
    sign = "+" if offset_ms > 0 else "-"
    node.inside("python3", "-c", "from pathlib import Path; import sys; Path(sys.argv[1]).write_text(sys.argv[2])",
                DIRECTION, sign)
    # env execs the node in place after the ordinary launcher has installed its log and PID file.
    docker("exec", "-d", node.name, "python3", "-c", LAUNCH, "env", "LD_PRELOAD=" + LIBRARY, *node.command(None))
    wait("clock-offset validator rejoined", lambda: node.rpc("system_localPeerId") == node.id, 140)
    return clock_sample(node, offset_ms)


def reverse_skew(node, old_offset_ms, original_pid):
    """Flip one mapped byte. The validator and its existing peer connections stay alive."""
    sign = "-" if old_offset_ms > 0 else "+"
    node.inside("python3", "-c", "from mmap import mmap; import sys; "
                "f=open(sys.argv[1],'r+b'); m=mmap(f.fileno(),1); m[0]=ord(sys.argv[2]); m.close(); f.close()",
                DIRECTION, sign)
    result = clock_sample(node, -old_offset_ms)
    require(int(node.inside("cat", "/silt/node.pid")) == original_pid, "validator PID changed during reversal")
    return result


def clock_sample(node, offset_ms):
    pid = int(node.inside("cat", "/silt/node.pid"))
    sample_path = SAMPLES[offset_ms > 0]
    def first_sample():
        node.rpc("system_health")
        return node.inside("python3", "-c", "from pathlib import Path; import sys; "
                           "p=Path(sys.argv[1]); print(p.read_text() if p.is_file() else '')", sample_path)
    sample = wait("validator reported its clock offset", first_sample, 30)
    sampled_pid, sec, ns, shifted_sec, shifted_ns = map(int, sample.split())
    require(sampled_pid == pid and LIBRARY in node.inside("cat", f"/proc/{pid}/maps"),
            "clock sample did not come from the validator process")
    measured_ns = (shifted_sec - sec) * 1_000_000_000 + shifted_ns - ns
    require(measured_ns == offset_ms * 1_000_000, "node's wall-clock sample differs from the requested offset")
    return dict(requestedMs=offset_ms, measuredInValidatorNs=measured_ns, clock="CLOCK_REALTIME",
                monotonicClock="system", sampleMatchedNodePid=True,
                nodeExecutableSha256=node.inside("sha256sum", "/usr/local/bin/silt-sdk-node").split()[0])
