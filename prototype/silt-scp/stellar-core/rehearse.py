"""Run five stock Stellar Core processes in one network-isolated Docker container."""

import argparse
import collections
import concurrent.futures
import hashlib
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import tempfile
import time
import urllib.request


IMAGE = "stellar/stellar-core@sha256:eb7a7c81a29b8665c8878d55e1b3979f0d7527426350c4ff258a9c7647ae5c51"
COUNT = 5
PEER_PORT = 23100
ADMIN_PORT = 23200


class LocalNetwork:
    def __init__(self, directory, live_heads=None):
        self.directory = directory
        self.live_heads = live_heads
        self.processes = {}
        self.keys = []
        self.seen = collections.defaultdict(dict)
        self.pool = concurrent.futures.ThreadPoolExecutor(max_workers=COUNT)
        self.passphrase = "Private SILT SCP prototype " + os.urandom(12).hex()

    def path(self, i):
        return self.directory / f"node-{i}"

    def configure(self):
        secrets = []
        for i in range(COUNT):
            self.path(i).mkdir()
            keys = subprocess.check_output(["stellar-core", "gen-seed"], text=True)
            secrets.append(re.search(r"Secret seed: (S[A-Z2-7]{55})", keys)[1])
            self.keys.append(re.search(r"Public: (G[A-Z2-7]{55})", keys)[1])
        for i, secret in enumerate(secrets):
            peers = [f"127.0.0.1:{PEER_PORT+j}" for j in range(COUNT) if j != i]
            # This common quorum set requires four of the five validator identities.
            cfg = f'''
NETWORK_PASSPHRASE={json.dumps(self.passphrase)}
NODE_IS_VALIDATOR=true
NODE_SEED="{secret}"
HTTP_PORT={ADMIN_PORT + i}
PEER_PORT={PEER_PORT + i}
PUBLIC_HTTP_PORT=false
ALLOW_LOCALHOST_FOR_TESTING=true
PREFERRED_PEERS={json.dumps(peers)}
DATABASE="sqlite3://ledger.db"
LOG_FILE_PATH=""
UNSAFE_QUORUM=true
FAILURE_SAFETY=1
[QUORUM_SET]
THRESHOLD_PERCENT=80
VALIDATORS={json.dumps(self.keys)}
[HISTORY.local]
get="cp archive/{{0}} {{1}}"
put="cp {{0}} archive/{{1}}"
mkdir="mkdir -p archive/{{0}}"
'''
            (self.path(i) / "core.cfg").write_text(cfg)
            with (self.path(i) / "init.log").open("w") as log:
                result = subprocess.run(["stellar-core", "--conf", "core.cfg", "new-db"],
                                        cwd=self.path(i), stdout=log, stderr=subprocess.STDOUT)
            if result.returncode:
                raise RuntimeError(self.tail(i, "init.log"))
            with (self.path(i) / "history.log").open("w") as log:
                result = subprocess.run(["stellar-core", "--conf", "core.cfg", "new-hist", "local"],
                                        cwd=self.path(i), stdout=log, stderr=subprocess.STDOUT)
            if result.returncode:
                raise RuntimeError(self.tail(i, "history.log"))

    def tail(self, i, filename="core.log"):
        tail = (self.path(i) / filename).read_text(errors="replace").splitlines()[-28:]
        return re.sub(r"S[A-Z2-7]{55}", "[test key]", "\n".join(tail))

    def start(self, i):
        with (self.path(i) / "core.log").open("a") as log:
            self.processes[i] = subprocess.Popen(["stellar-core", "--conf", "core.cfg", "run"],
                                                 cwd=self.path(i), stdout=log, stderr=subprocess.STDOUT)

    def stop(self, i):
        p = self.processes.pop(i)
        p.kill()
        p.wait(timeout=10)

    def snapshot_one(self, i):
        if self.processes[i].poll() is not None:
            raise RuntimeError(f"node {i} exited:\n{self.tail(i)}")
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{ADMIN_PORT+i}/info", timeout=2) as r:
                reply = json.load(r)
        except OSError:
            return i, None
        head = reply.get("info", reply).get("ledger")
        if not head or not head.get("hash"):
            return i, None
        return i, (head["num"], head["hash"])

    def sample(self):
        live = sorted(self.processes)
        heads = dict(self.pool.map(self.snapshot_one, live))
        for i, head in heads.items():
            if head is None:
                continue
            height, block_hash = head
            observed = self.seen[height]
            if observed and set(observed.values()) != {block_hash}:
                raise RuntimeError(f"different finalized hashes at {height}")
            observed[i] = block_hash
        return heads

    def wait_shared(self, since, count, deadline=100):
        start = time.monotonic()
        live = set(self.processes)
        while time.monotonic() - start < deadline:
            heads = self.sample()
            shared = sorted(h for h, obs in self.seen.items()
                            if h > since and live.issubset(obs))
            if len(shared) >= count:
                return shared[:count]
            time.sleep(0.15)
        raise RuntimeError(f"timeout waiting for {count} shared ledgers after {since}; heads {heads}\n"
                           + self.tail(min(live)))

    def archived_parents(self):
        # LedgerHeaderHistoryEntry = Hash, LedgerHeader, extension(0).
        # LedgerHeader begins with uint32 ledgerVersion, Hash previousLedgerHash.
        parents = {}
        for path in (self.path(4) / "buckets/history/ledger").glob("*.xdr*"):
            with path.open("rb") as archive:
                while frame := archive.read(4):
                    if len(frame) != 4:
                        break
                    marker = struct.unpack(">I", frame)[0]
                    if not marker & 0x80000000:
                        raise ValueError("expected a single-fragment XDR record")
                    size = marker & 0x7fffffff
                    raw = archive.read(size)
                    if len(raw) != size:  # a new entry can be in the process of being written
                        break
                    if raw[-4:] != bytes(4) or hashlib.sha256(raw[32:-4]).digest() != raw[:32]:
                        raise ValueError("invalid archived ledger header")
                    parents[raw[:32].hex()] = raw[36:68].hex()
        return parents

    def run(self):
        self.configure()
        for i in range(COUNT):
            self.start(i)
        before = self.wait_shared(1, 3)
        self.stop(0)
        # Require later heights than ANY head observed immediately after the kill,
        # so an in-flight closure cannot account for the post-outage sequence.
        boundary = max(head[0] for head in self.sample().values() if head)
        after = []
        for _ in range(5):
            height, = self.wait_shared(after[-1] if after else boundary + 1, 1)
            after.append(height)
            if self.live_heads:
                event = {"network_id": hashlib.sha256(self.passphrase.encode()).hexdigest(),
                         "height": height, "hash": self.seen[height][4],
                         "parent": next(iter(self.seen[height - 1].values()))}
                with self.live_heads.open("a") as stream:
                    stream.write(json.dumps(event) + "\n")
        self.stop(1)
        time.sleep(4)
        first = self.sample()
        time.sleep(12)
        last = self.sample()
        if first != last or len(set(last.values())) != 1 or None in last.values():
            raise RuntimeError(f"expected 3/5 to stall on one ledger: {first} -> {last}")
        stalled = next(iter(last.values()))
        self.start(1)
        resumed = self.wait_shared(stalled[0], 3)
        self.wait_shared(resumed[-1], 1)  # allow history writer to flush the last sampled header
        parents = self.archived_parents()
        def trace(heights, nodes):
            records = []
            for height in heights:
                ledger_hash = self.seen[height][nodes[0]]
                parent = parents[ledger_hash]
                if parent not in self.seen[height-1].values():
                    raise ValueError(f"parent mismatch at {height}")
                records.append({"height": height, "hash": ledger_hash, "parent": parent,
                                "observed_by": nodes})
            return records
        return {
            "engine": "Stellar Core 30.0.0 (0e49751aa9ddf892302cca02cea7f3f5d97df9f1)",
            "container_image": IMAGE,
            "network_id": hashlib.sha256(self.passphrase.encode()).hexdigest(),
            "threshold": 4, "validator_public_keys": self.keys, "founder_index": 0,
            "all_online": trace(before, [0,1,2,3,4]),
            "founder_offline": trace(after, [1,2,3,4]),
            "founder_and_second_offline": {"height": stalled[0], "hash": stalled[1],
                                          "observed_by": [2,3,4], "unchanged_seconds": 12},
            "second_returned_founder_still_offline": trace(resumed, [1,2,3,4]),
        }

    def close(self):
        for i in list(self.processes):
            self.stop(i)
        self.pool.shutdown()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--inside", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--output", type=Path, required=False)
    parser.add_argument("--heads", type=Path, help="write founder-offline block hashes as JSONL")
    parser.add_argument("--live-heads", type=Path,
                        help="create a new JSONL stream of live founder-offline heads for a host signer")
    args = parser.parse_args()
    if args.inside:
        with tempfile.TemporaryDirectory() as tmp:
            network = LocalNetwork(Path(tmp), args.live_heads)
            try:
                print(json.dumps(network.run()))
            finally:
                network.close()
        return
    with tempfile.TemporaryDirectory() as tmp:
        cidfile = Path(tmp) / "container-id"
        command = ["docker", "run", "--rm", "--cidfile", str(cidfile), "--network", "none",
                   "--platform", "linux/amd64", "--mount",
                   f"type=bind,source={Path(__file__).resolve()},target=/test.py,readonly"]
        if args.live_heads:
            args.live_heads.touch(exist_ok=False)
            command.extend(["--mount", f"type=bind,source={args.live_heads.resolve()},target=/live-heads"])
        command.extend(["--entrypoint", "/usr/bin/python3", IMAGE, "/test.py", "--inside"])
        if args.live_heads:
            command.extend(["--live-heads", "/live-heads"])
        try:
            receipt = json.loads(subprocess.check_output(command, text=True, timeout=420))
        finally:
            # A killed Docker CLI can leave a detached container. Its ID can only
            # refer to the container that this invocation created.
            if cidfile.is_file():
                cid = cidfile.read_text().strip()
                if re.fullmatch(r"[0-9a-f]{64}", cid):
                    subprocess.run(["docker", "rm", "--force", cid], stdout=subprocess.DEVNULL,
                                   stderr=subprocess.DEVNULL, timeout=15)
    encoded = json.dumps(receipt, indent=2) + "\n"
    if args.output:
        args.output.write_text(encoded)
    else:
        print(encoded, end="")
    if args.heads:
        args.heads.write_text("".join(json.dumps({k: x[k] for k in ("height", "parent", "hash")})
                                      + "\n" for x in receipt["founder_offline"]))


if __name__ == "__main__":
    main()
