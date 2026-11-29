"""Run SILT's release nonce loop and the upstream RandomX v1.2.3 benchmark on one host."""
import argparse
import hashlib
import json
import platform
import re
import subprocess
from pathlib import Path


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(sha_miner, randomx, cpu):
    data = {'scope': 'single-host CPU throughput; hashes use different algorithms',
            'cpu': cpu, 'machine': platform.machine(), 'os': platform.platform(),
            'siltMinerSha256': sha(sha_miner), 'randomXBinarySha256': sha(randomx),
            'upstream': 'https://github.com/tevador/RandomX/releases/tag/v1.2.3',
            'upstreamArchiveSha256': '096af0bbe9d0dfeed6962c8541cd8f705a7ee2cfc2a6f433bcecc56941b720b8',
            'sha384': [], 'randomX': []}
    for threads in (1, 4):
        out = subprocess.check_output([sha_miner, str(threads), '96', '16384'], text=True)
        data['sha384'].append(json.loads(out))
    for mode, threads, nonces in [('mine', 1, 4096), ('mine', 4, 8192), ('verify', 1, 256)]:
        args = [f'--{mode}', '--jit', '--threads', str(threads), '--init', '4', '--nonces', str(nonces)]
        out = subprocess.check_output([randomx, *args], text=True)
        if 'RandomX benchmark v1.2.3' not in out or 'hardware AES mode' not in out:
            raise RuntimeError('unexpected RandomX version or AES configuration')
        value, units = re.search(r'Performance: ([\d.]+) (ms per hash|hashes per second)', out).groups()
        data['randomX'].append({'mode': mode, 'threads': threads, 'arguments': args,
            'nonces': nonces, 'memoryModeMiB': 2080 if mode == 'mine' else 256,
            'initSeconds': float(re.search(r'Memory initialized in ([\d.]+) s', out)[1]),
            'hashesPerSecond': float(value) if units == 'hashes per second' else 1000 / float(value),
            'microsecondsPerHash': 1_000_000 / float(value) if units == 'hashes per second' else 1000 * float(value),
            'result': re.search(r'Calculated result: ([0-9a-f]{64})', out)[1]})
    return data


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--sha-miner', required=True, type=Path)
    p.add_argument('--randomx-benchmark', required=True, type=Path)
    p.add_argument('--cpu', required=True, help='CPU model and installed memory')
    p.add_argument('--report', required=True, type=Path)
    args = p.parse_args()
    if args.report.exists():
        p.error('choose a new report file')
    result = run(args.sha_miner, args.randomx_benchmark, args.cpu)
    with args.report.open('x') as report:
        json.dump(result, report, indent=2)
        report.write('\n')
