"""Delay validator traffic and isolate two validator pairs on a disposable funded localnet."""
from datetime import datetime, timezone
import json
import time

from checks import tcp_rtt
from sdk_docker import docker, parallel, require, wait


# A helper shares only the target container's network namespace. Loopback and
# its RPC socket are left alone. Reattaching a Docker bridge creates a new device.
NETEM = """
import json, subprocess, sys
op, delay, jitter, loss = sys.argv[1:]

def query(*args):
    return json.loads(subprocess.check_output(args))

rows = []
for dev in query('ip', '-j', 'address'):
    if dev.get('link_type') != 'ether' or 'UP' not in dev['flags']:
        continue
    name = dev['ifname']
    args = ['dev', name, 'root']
    def current():
        return next((q for q in query('tc', '-s', '-j', 'qdisc', 'show', 'dev', name)
                     if q.get('kind') == 'netem' and q.get('handle') == 'beef:'), None)
    q = current()
    if op == 'apply' and q is None:
        subprocess.run(['tc', 'qdisc', 'add', *args, 'handle', 'beef:', 'netem',
                        'delay', delay+'ms', jitter+'ms', 'loss', loss+'%'], check=True)
        q = current()
    if op in ('apply', 'stats') and q is None:
        raise RuntimeError('missing owned netem queue on '+name)
    ips = [a['local'] for a in dev['addr_info'] if a['family'] == 'inet']
    rows.append(dict(device=name, ipv4=ips, packets=q['packets'] if q else 0,
                     drops=q['drops'] if q else 0))
    if op == 'clear' and q:
        subprocess.run(['tc', 'qdisc', 'del', *args, 'handle', 'beef:'], check=True)
        assert current() is None
print(json.dumps(rows))
"""


def stamp(report, event):
    report[event + 'MonotonicNs'] = time.monotonic_ns()
    report[event + 'Utc'] = datetime.now(timezone.utc).isoformat(timespec='milliseconds')


class PartitionLinks:
    def __init__(self, validators, observer, *, delay_ms=70, jitter_ms=25, loss_percent=2,
                 netem_image='silt-test:local-netem'):
        self.validators = list(validators)
        self.nodes = self.validators + [observer]
        self.left = [n for n in self.validators if n.side == 0]
        require(len(self.validators) == 4 and len(self.left) == 2 and observer.side == 1,
                'expected two validator pairs and one observer on the right')
        require(all(n.networks == observer.networks for n in self.nodes) and
                len(set(n.id for n in self.nodes)) == 5, 'five distinct peers on the rehearsal bridges required')
        self.networks = observer.networks
        self.image = netem_image
        self.settings = dict(delayMs=delay_ms, jitterMs=jitter_ms, randomPacketLossPercent=loss_percent)

    def _netem(self, node, op):
        settings = self.settings
        return json.loads(docker('run', '--pull=never', '--rm', '--network', 'container:'+node.name,
                                 '--cap-drop', 'ALL', '--cap-add', 'NET_ADMIN', '--security-opt',
                                 'no-new-privileges', self.image, 'python3', '-c', NETEM, op,
                                 str(settings['delayMs']), str(settings['jitterMs']),
                                 str(settings['randomPacketLossPercent'])))

    def _devices(self, op):
        readings = parallel(self.validators, lambda n: self._netem(n, op))
        return {str(n.index): rows for n, rows in zip(self.validators, readings)}

    def counters(self):
        return self._devices('stats')

    def impair(self):
        report = dict(**self.settings)
        stamp(report, 'started')
        report['interfaces'] = self._devices('apply')
        require(all(len(rows) == 2 for rows in report['interfaces'].values()), 'missing a validator interface')
        stamp(report, 'linksChanged')
        probes = [(self.left[0], self.left[1]), (self.left[0], next(n for n in self.validators if n.side == 1))]
        samples = parallel(probes, lambda p: tcp_rtt(*p))
        report['tcpRoundTripMs'] = {f'{a.index}to{b.index}': r for (a,b), r in zip(probes, samples)}
        require(all(min(r) >= self.settings['delayMs'] - self.settings['jitterMs'] for r in samples),
                'validator peer probe did not see the configured delay')
        stamp(report, 'verified')
        return report

    def _topology(self, split):
        # Membership is decisive even when a stale SDK peer session still appears open.
        membership = parallel(self.nodes, lambda n: set(json.loads(docker(
            'inspect', '--format', '{{json .NetworkSettings.Networks}}', n.name))))
        for node, actual in zip(self.nodes, membership):
            expected = {self.networks[node.side]}
            if not (split and node in self.left):
                expected.add(self.networks[2])
            require(actual == expected, f'unexpected Docker bridge membership for node {node.index}')
        expected_matrix = [[not split or n.side == p.side for p in self.nodes] for n in self.nodes]
        def probe():
            rows = parallel(self.nodes, lambda n: n.matrix(self.nodes))
            return rows if rows == expected_matrix else None
        matrix = wait('all directed peer routes match the expected topology', probe, 45)
        return dict(nodeIndices=[n.index for n in self.nodes],
                    bridges={str(n.index): [suffix for suffix, bridge in zip(('left', 'right', 'shared'), self.networks)
                                             if bridge in actual] for n, actual in zip(self.nodes, membership)},
                    tcpReachable=matrix)

    def split(self):
        report = dict(beforeDetachCounters=self.counters())
        stamp(report, 'started')
        parallel(self.left, lambda n: n.disconnect())
        stamp(report, 'linksChanged')
        report.update(self._topology(split=True))
        stamp(report, 'verified')
        return report

    def heal(self):
        report = dict(beforeReconnectCounters=self.counters())
        stamp(report, 'started')
        parallel(self.left, lambda n: n.connect())
        stamp(report, 'linksChanged')
        # Restore impairment on the two newly attached shared interfaces. Existing
        # queues keep both settings and counters, including both right-side nodes.
        report['interfacesAfterReattach'] = self._devices('apply')
        stamp(report, 'queuesRestored')
        report.update(self._topology(split=False))
        stamp(report, 'verified')
        return report

    def clear(self):
        report = dict()
        stamp(report, 'started')
        report['interfacesBeforeClear'] = self._devices('clear')
        stamp(report, 'verified')
        return report
