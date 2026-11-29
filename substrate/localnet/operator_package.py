"""Rehearse the distributed operator package from four fresh homes plus a cold observer."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from handoff import require, reserve_ports, wait_for


class Participant:
    def __init__(self, package, root, name, rpc, peer, neighbors):
        self.script = package/'silt_operator.py'
        self.home = root/name
        self.rpc, self.peer, self.neighbors = rpc, peer, neighbors
        self.child = None

    def command(self, *options):
        return [sys.executable, str(self.script), '--home', str(self.home), *map(str,options)]

    def invoke(self, *options):
        return json.loads(subprocess.check_output(self.command(*options), text=True))

    def init(self, binary, observer=False):
        args = ['init','--node',binary,'--port',self.rpc,'--peer-listen',f'127.0.0.1:{self.peer}']
        for peer in self.neighbors:
            args += ['--peer',f'127.0.0.1:{peer}']
        if observer:
            args += ['--observer']
        return self.invoke(*args)

    def start(self, *options):
        with (self.home/'rehearsal.log').open('ab') as log:
            self.child = subprocess.Popen(self.command('run', '--interval-ms', 650, *options),
                                          stdout=log, stderr=log)
        def ready():
            require(self.child.poll() is None, 'packaged operator exited during startup')
            result = subprocess.run(self.command('status'), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            return result.returncode == 0
        wait_for('starting fresh packaged operator', ready)

    def stop(self):
        if self.child is not None and self.child.poll() is None:
            self.child.terminate()
            self.child.wait(timeout=8)


def run(package, binary, work, holder_exercise=None):
    ports = reserve_ports(10)
    nodes = [Participant(package,work,name,ports[i],ports[i+5],[p for p in ports[5:9] if p != ports[i+5]])
             for i,name in enumerate(['a','b','c','d','observer'])]
    voters, observer = nodes[:4], nodes[-1]
    try:
        identities = [n.init(binary)['identity']['account'] for n in voters]
        require(len(set(identities)) == 4, 'packaged init did not create distinct local keys')
        observer.init(binary, observer=True)
        require(not (observer.home/'operator.key').exists(), 'observer received a signing seed')
        require(all((n.home/'control.token').stat().st_mode & 0o077 == 0 for n in nodes) and
                all((n.home/'operator.key').stat().st_mode & 0o077 == 0 for n in voters),
                'private credentials must be owner-only')
        for n in voters:
            n.start()
        for h in range(1,33):
            if h == 14:
                for n in voters:
                    result = n.invoke('bond','--grains',150_000_000)
                    require(result['fee_grains'] == 1_000_000, 'unexpected signed bond fee')
            winner = voters[(h-1) % len(voters)].invoke('mine-once')
            require(winner['height'] == h, 'wrong mining height')
            wait_for(f'package syncing mining block {h}', lambda:
                     all(n.invoke('status')['hash'] == winner['hash'] for n in voters))
        proposals = []
        for i,n in enumerate(voters):
            proposed = work/f'proposed-{i}.json'
            value = n.invoke('election','--out',proposed)
            require(set(m['account'] for m in value['elected']) == set(identities), 'wrong funded electorate')
            proposals.append(json.loads(proposed.read_bytes()))
        require(len({json.dumps(p,sort_keys=True) for p in proposals}) == 1, 'candidate review differs')
        manifest = work/'proposed-0.json'
        require(proposals[0]['election_height'] == 20, 'unexpected launch height')
        # Stop this key before enough peers activate the common hash. It returns with its own journal.
        voters[3].invoke('install','--manifest',manifest)
        voters[3].stop()
        began = time.monotonic()
        for n in voters[:3]:
            n.invoke('install','--manifest',manifest)
        wait_for('quorum completing handoff with one key offline', lambda:
                 all(n.invoke('status')['height'] >= 34 for n in voters[:3]))
        handoff_seconds = round(time.monotonic()-began, 3)
        voters[3].start()
        observer.start('--manifest',manifest)
        wait_for('returning validator and cold package observer verifying turnover', lambda:
                 all(n.invoke('status')['height'] >= 49 for n in nodes))
        if holder_exercise is not None:
            return holder_exercise(voters,observer)
        rotating=voters[0]
        successor_key=rotating.home/'next-signing.key'
        successor=subprocess.check_output([binary,'keygen',successor_key],text=True).strip()
        nonce=rotating.invoke('status')['account_nonce']
        proof=work/'rotation-public.json'
        proof.write_bytes(subprocess.check_output([binary,'wallet','rotation-proof','--key',successor_key,
                         '--genesis',rotating.home/'spec.json','--stash',identities[0],'--nonce',str(nonce)]))
        rotation=rotating.invoke('rotate','--proof',proof,'--new-account',successor)
        wait_for('successor elected at session boundary',lambda:
                 successor in [row['account'] for row in observer.invoke('status')['committee']],timeout=100)
        rotating.stop()
        rotating.start('--signer-key',successor_key)
        voters[1].stop()
        required=observer.invoke('status')['height']+2
        wait_for('new key participating after turnover',lambda: observer.invoke('status')['height']>=required)
        check=work/'rotation-check.json'
        observer.invoke('evidence','--out',check,'--height',required)
        block=next(row for row in json.loads(check.read_bytes())['blocks'] if row['height']==required)
        require(successor in block['signers'] and identities[0] not in block['signers'] and
                rotating.invoke('status')['self_bond']==150_000_000,'new signer or original stake mismatch')
        voters[1].start()
        wait_for('all operators seeing post-rotation block',lambda:all(n.invoke('status')['height']>=required for n in nodes))
        reports = [work/f'public-evidence-{i}.json' for i in range(len(nodes))]
        for n,path in zip(nodes,reports):
            n.invoke('evidence','--out',path,'--height',49,'--height',required)
        compare = json.loads(subprocess.check_output([sys.executable,package/'silt_operator.py','compare',*reports],text=True))
        require(compare['mining_issued'] == 8_000_000_000 and compare['first_staking_grains'] == 250_000_000,
                'public reports disagreed on the handoff')
        by_node = {n.home.name:dict(public_account=read['identity'], finalized=read['finalized'],
                                    evidence_sha256=hashlib.sha256(p.read_bytes()).hexdigest())
                   for n,p in zip(nodes,reports) for read in [json.loads(p.read_bytes())]}
        return dict(scope='one host, four independently generated local signing homes and one fresh observer',
                    spec_sha256=hashlib.sha256((package/'testnet-spec.json').read_bytes()).hexdigest(),
                    helper_sha256=hashlib.sha256((package/'silt_operator.py').read_bytes()).hexdigest(),
                    binary_sha256=hashlib.sha256(binary.read_bytes()).hexdigest(), manifest=proposals[0],
                    handoff_seconds_with_one_offline=handoff_seconds, public_evidence=by_node, comparison=compare,
                    rotation=dict(stash=identities[0],signer=successor,tx=rotation['submitted'],
                                  confirmed_height=required,confirmed_hash=block['hash'],bond=150_000_000))
    finally:
        for n in nodes:
            n.stop()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node', type=Path, required=True)
    parser.add_argument('--package', type=Path,
                        default=(Path(__file__).resolve().parents[2] if (Path(__file__).resolve().parents[2]/'silt_operator.py').is_file()
                                 else Path(__file__).resolve().parents[2]/'packages'/'silt-testnet'))
    parser.add_argument('--report', type=Path, required=True)
    args = parser.parse_args()
    if args.report.exists():
        parser.error('choose a new report path')
    with tempfile.TemporaryDirectory(prefix='silt-operator-package-') as folder:
        report = run(args.package.resolve(), args.node.resolve(strict=True), Path(folder))
    with args.report.open('x') as file:
        json.dump(report,file,indent=2)
        file.write('\n')
