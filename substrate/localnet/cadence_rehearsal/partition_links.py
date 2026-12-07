"""Delay validator traffic and isolate two validator pairs on a disposable funded localnet."""
from datetime import datetime, timezone
import json
import math
from pathlib import Path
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
    row = dict(device=name, ipv4=ips, packets=q['packets'] if q else 0, drops=q['drops'] if q else 0)
    if q:
        options = dict(q['options'])
        if 'seed' in options:
            options['seed'] = str(options['seed'])
        row.update(interfaceIndex=dev['ifindex'], qdiscHandle=q['handle'], qdiscOptions=options,
                   root=q.get('root', False))
    rows.append(row)
    if op == 'clear' and q:
        subprocess.run(['tc', 'qdisc', 'del', *args, 'handle', 'beef:'], check=True)
        assert current() is None
print(json.dumps(rows))
"""


def stamp(report, event):
    report[event + 'MonotonicNs'] = time.monotonic_ns()
    report[event + 'Utc'] = datetime.now(timezone.utc).isoformat(timespec='milliseconds')


def queue_continuity(checkpoints, settings):
    require(len(checkpoints) >= 2, 'queue continuity requires at least two checkpoints')
    previous = {}
    for label, snapshot in checkpoints:
        require(len(snapshot) == 4 and all(len(rows) == 2 for rows in snapshot.values()),
                f'{label}: expected eight validator queues')
        indexed = {(n, d['interfaceIndex']): d for n, devices in snapshot.items() for d in devices}
        require(len(indexed) == 8 and (not previous or previous.keys() == indexed.keys()),
                f'{label}: validator interfaces changed')
        for key, row in indexed.items():
            opts = row['qdiscOptions']
            require(row['root'] and row['qdiscHandle'] == 'beef:' and
                    math.isclose(opts['delay']['delay'] * 1000, settings['delayMs'], abs_tol=0.001) and
                    math.isclose(opts['delay'].get('jitter', 0) * 1000, settings['jitterMs'], abs_tol=0.001) and
                    math.isclose(opts['loss-random']['loss'] * 100, settings['randomPacketLossPercent'], abs_tol=0.001),
                    f'{label}: configured delay or packet loss changed')
            old = previous.get(key)
            if old:
                require(all(row[k] == old[k] for k in ('device', 'ipv4', 'qdiscOptions', 'qdiscHandle', 'root')) and
                        row['packets'] >= old['packets'] and row['drops'] >= old['drops'],
                        f'{label}: a validator queue was replaced or its counters decreased')
        previous = indexed
    return dict(interfaces=8, checkpoints=[name for name, _ in checkpoints], stableQdiscConfiguration=True,
                nondecreasingPacketsAndDrops=True)


class PartitionLinks:
    def __init__(self, validators, observer, *, delay_ms=70, jitter_ms=25, loss_percent=2,
                 netem_image='silt-test:local-netem', continuous=False):
        self.validators = list(validators)
        self.nodes = self.validators + [observer]
        self.left = [n for n in self.validators if n.side == 0]
        require(len(self.validators) == 4 and len(self.left) == 2 and observer.side == 1,
                'expected two validator pairs and one observer on the right')
        require(all(n.networks == observer.networks for n in self.nodes) and
                len(set(n.id for n in self.nodes)) == 5, 'five distinct peers on the rehearsal bridges required')
        self.networks = observer.networks
        self.image = netem_image
        self.continuous = continuous
        self.macs = {}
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

    def prepare_filters(self):
        def endpoint(node):
            nets = json.loads(docker('inspect', '--format', '{{json .NetworkSettings.Networks}}', node.name))
            shared = nets[self.networks[2]]
            require(shared['IPAddress'] == node.transit and shared['MacAddress'], 'unexpected shared endpoint')
            return shared['MacAddress']
        self.macs = dict(zip([n.index for n in self.nodes], parallel(self.nodes, endpoint)))
        require(len(set(self.macs.values())) == 5, 'expected distinct shared-interface MAC addresses')
        self._filters('prepare')
        return self._topology(split=False)

    def _filters(self, mode):
        program = Path(__file__).with_name('partition_filter.py').read_text()
        def run(node):
            sources = [(p.index, self.macs[p.index]) for p in self.nodes if p.side != node.side]
            before = time.monotonic_ns()
            result = json.loads(docker('run', '--pull=never', '--rm', '--network', 'container:'+node.name,
                                '--cap-drop', 'ALL', '--cap-add', 'NET_ADMIN', '--security-opt', 'no-new-privileges',
                                self.image, 'python3', '-c', program, mode, node.transit, self.macs[node.index],
                                json.dumps(sources)))
            after = time.monotonic_ns()
            return dict(node=node.index, notBeforeMonotonicNs=before, notAfterMonotonicNs=after, **result)
        nodes = parallel(self.nodes, run)
        return dict(perNode=nodes, notBeforeMonotonicNs=min(n['notBeforeMonotonicNs'] for n in nodes),
                    notAfterMonotonicNs=max(n['notAfterMonotonicNs'] for n in nodes))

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
            if self.continuous or not (split and node in self.left):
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
        key = 'queuesBeforeIsolation' if self.continuous else 'beforeDetachCounters'
        report = {key: self.counters()}
        stamp(report, 'started')
        if self.continuous:
            report['filterInstallWindow'] = self._filters('add')
        else:
            parallel(self.left, lambda n: n.disconnect())
        stamp(report, 'linksChanged')
        report.update(self._topology(split=True))
        if self.continuous:
            report['queuesAfterIsolation'] = self.counters()
        stamp(report, 'verified')
        return report

    def heal(self):
        key = 'queuesBeforeRelease' if self.continuous else 'beforeReconnectCounters'
        report = {key: self.counters()}
        stamp(report, 'started')
        if self.continuous:
            report['filterRemovalWindow'] = self._filters('del')
        else:
            parallel(self.left, lambda n: n.connect())
        stamp(report, 'linksChanged')
        if self.continuous:
            # Include helper dispatch, exit and join overhead using the exact same
            # monotonic/wall-clock anchor consumed by the timeline.
            report['filterRemovalWindow']['notAfterMonotonicNs'] = report['linksChangedMonotonicNs']
            report['queuesAfterRelease'] = self.counters()
        else:
            # The two physical reattachments created new interfaces.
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
