"""Boot the no-Ethernet observer VM using only locally available Docker images."""

import os
import platform
import plistlib
import signal
import subprocess
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path
from uuid import UUID

HERE = Path(__file__).resolve().parent
DEFAULT_KERNEL = "/Applications/Docker.app/Contents/Resources/linuxkit/kernel"

# The driver may stage guest.py after inspecting the boot. Publish both smoke
# lines in one rename before starting that entry point.
INIT = """#!/bin/sh
set -eu
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
mount -t proc proc /proc
mount -t sysfs sysfs /sys
if [ ! -c /dev/urandom ]; then mount -t devtmpfs devtmpfs /dev; fi
mount -t virtiofs siltguest /control
{ uname -a; cat /proc/sys/kernel/random/boot_id; } > /control/.smoke-new
mv /control/.smoke-new /control/smoke
while [ ! -f /control/guest.py ]; do sleep 1; done
exec python3 -B /control/guest.py
"""

MAKE_ROOT = """
root=/tmp/guest-root
mkdir -p "$root"
tar -xf /inputs/gateway.tar -C "$root"
mkdir -p "$root/control" "$root/proc" "$root/sys" "$root/dev"
install -m 0755 /inputs/silt-init "$root/silt-init"
install -m 0755 /inputs/silt-sdk-node "$root/usr/local/bin/silt-sdk-node"
mke2fs -q -F -t ext4 -d "$root" /disk/root.img
"""


@contextmanager
def image_container(image):
    """Get a stopped export source without pulling an image or running its entry point."""
    ref = subprocess.check_output(
        ["docker", "create", "--pull=never", "--network", "none", image, "/bin/true"], text=True
    ).strip()
    try:
        yield ref
    finally:
        subprocess.run(["docker", "rm", ref], check=True, stdout=subprocess.DEVNULL)


def prepare_disk(work, disk, operator_image, gateway_image):
    inputs = work / "inputs"
    inputs.mkdir(mode=0o700)
    (inputs / "silt-init").write_text(INIT)
    with image_container(gateway_image) as gateway:
        subprocess.run(["docker", "export", "--output", inputs / "gateway.tar", gateway], check=True)
    with image_container(operator_image) as operator:
        subprocess.run(
            ["docker", "cp", f"{operator}:/usr/local/bin/silt-sdk-node", inputs / "silt-sdk-node"],
            check=True,
        )
    output = work / "disk"
    output.mkdir(mode=0o700)
    image = output / "root.img"
    with image.open("xb") as file:
        os.fchmod(file.fileno(), 0o600)
        file.truncate(1024 * 1024 * 1024)
    subprocess.run(
        [
            "docker",
            "run",
            "--rm",
            "--pull=never",
            "--network",
            "none",
            "--volume",
            f"{inputs}:/inputs:ro",
            "--volume",
            f"{output}:/disk",
            "ubuntu:24.04",
            "sh",
            "-euc",
            MAKE_ROOT,
        ],
        check=True,
    )
    image.replace(disk)


def compile_vm(work):
    entitlements = work / "entitlements.plist"
    entitlements.write_bytes(plistlib.dumps({"com.apple.security.virtualization": True}))
    binary = work / "guest-vm"
    subprocess.run(
        [
            "clang",
            "-fobjc-arc",
            HERE / "guest_vm.m",
            "-framework",
            "Foundation",
            "-framework",
            "Virtualization",
            "-o",
            binary,
        ],
        check=True,
    )
    subprocess.run(["codesign", "--sign", "-", "--force", "--entitlements", entitlements, binary], check=True)
    return binary


def wait_for_boot(proc, smoke, log):
    deadline = time.monotonic() + 60
    while proc.poll() is None and time.monotonic() < deadline:
        if smoke.is_file():
            lines = smoke.read_text().splitlines()
            if len(lines) != 2 or not lines[0].startswith("Linux "):
                raise RuntimeError("Invalid Linux VM boot record")
            UUID(lines[1])
            return
        time.sleep(0.2)
    with log.open("rb") as stream:
        stream.seek(max(0, log.stat().st_size - 4096))
        tail = stream.read().decode(errors="replace")
    raise RuntimeError(f"Linux VM failed to boot (exit={proc.poll()}): {tail}")


def stop_vm(proc):
    if proc.poll() is None:
        os.killpg(proc.pid, signal.SIGTERM)
        try:
            proc.wait(timeout=8)
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
            proc.wait()


@contextmanager
def boot_guest(home, operator_image, gateway_image, host_port):
    """Yield home/shared while the guest runs. Preserve the caller's staging directory."""
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        raise RuntimeError("The observer VM requires an Apple Silicon Mac")
    if not 0 < int(host_port) < 65536:
        raise ValueError("Expected a host-loopback TCP port in the range 1..65535")
    kernel = Path(os.environ.get("SILT_VM_KERNEL", DEFAULT_KERNEL)).resolve(strict=True)
    home = Path(home).resolve()
    shared = home / "shared"
    shared.mkdir(mode=0o700, exist_ok=True, parents=True)
    smoke = shared / "smoke"
    if smoke.exists() or (shared / ".smoke-new").exists():
        raise FileExistsError("The VM needs a fresh smoke record in home/shared")
    disk = home / "root.img"
    # Reserve this fixed guest_vm.m filename exclusively before building.
    disk.touch(mode=0o600, exist_ok=False)
    try:
        with tempfile.TemporaryDirectory(prefix="vm-build-", dir=home) as tmp:
            work = Path(tmp)
            binary = compile_vm(work)
            prepare_disk(work, disk, operator_image, gateway_image)
            log = work / "serial.log"
            with log.open("wb") as stream:
                proc = subprocess.Popen(
                    [binary, kernel, home, str(int(host_port))],
                    stdout=stream,
                    stderr=subprocess.STDOUT,
                    start_new_session=True,
                )
                try:
                    wait_for_boot(proc, smoke, log)
                    yield shared
                finally:
                    stop_vm(proc)
    finally:
        disk.unlink(missing_ok=True)
