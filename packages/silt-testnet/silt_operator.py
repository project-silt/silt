#!/usr/bin/env python3
"""Initialize a private SILT node home, operate its local interface and export public evidence."""
import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys


def read(path):
    return json.loads(Path(path).read_bytes())


def new_file(path, contents):
    with Path(path).open('x', encoding='utf8') as out:
        out.write(contents)


def write_json(path, value):
    new_file(path, json.dumps(value, indent=2) + '\n')


def file_hash(path):
    digest = hashlib.sha256()
    with Path(path).open('rb') as source:
        for page in iter(lambda: source.read(1024*1024), b''):
            digest.update(page)
    return digest.hexdigest()


def wallet(binary, *args):
    return json.loads(subprocess.check_output([binary, 'wallet', *args], text=True))


def initialize(args):
    binary = args.node.resolve(strict=True)
    spec = args.spec.read_bytes()
    genesis = wallet(binary, 'genesis', '--genesis', args.spec)
    home = args.home.resolve()
    home.mkdir(mode=0o700, parents=True, exist_ok=False)
    (home / 'spec.json').write_bytes(spec)
    new_file(home / 'control.token', secrets.token_hex(32) + '\n')
    identity = None
    if not args.observer:
        key = home / 'operator.key'
        subprocess.run([binary, 'keygen', key], check=True, stdout=subprocess.DEVNULL)
        identity = wallet(binary, 'address', '--key', key)
    cfg = dict(binary=str(binary), binary_sha256=file_hash(binary), genesis=genesis,
               evidence_source=secrets.token_hex(16),
               rpc=args.port, listen=args.peer_listen, peers=args.peer, identity=identity)
    write_json(home / 'operator.json', cfg)
    return dict(genesis=genesis, identity=identity, peer_listener=args.peer_listen,
                binary_sha256=cfg['binary_sha256'])


class Operator:
    def __init__(self, home):
        self.home = home.resolve()
        self.cfg = read(self.home / 'operator.json')
        self.spec = read(self.home / 'spec.json')

    def rpc(self, route, *, control=False, data=None):
        conn = http.client.HTTPConnection('127.0.0.1', self.cfg['rpc'], timeout=25)
        headers = {}
        if control:
            headers['Authorization'] = 'Bearer ' + (self.home / 'control.token').read_text().strip()
        try:
            conn.request('POST' if control or data is not None else 'GET', route, data or b'', headers)
            response = conn.getresponse()
            body = response.read()
            if response.status != 200:
                error = json.loads(body).get('error', str(response.status))
                raise ValueError(f'local node declined {route}: {error}')
            return json.loads(body) if body else None
        finally:
            conn.close()

    def checked_status(self):
        status = self.rpc('/status')
        if status['genesis'] != self.cfg['genesis']:
            raise ValueError('local port is serving a different genesis')
        return status

    def holdings(self, status, field):
        identity = self.cfg['identity']
        if identity is None:
            return 0
        return next((row[1] for row in status['ledger'][field]
                     if bytes(row[0]).hex() == identity['account']), 0)

    def run(self, args):
        binary = self.cfg['binary']
        if file_hash(binary) != self.cfg['binary_sha256']:
            raise ValueError('node binary changed since initialization; verify and explicitly adopt the release')
        if wallet(binary, 'genesis', '--genesis', self.home / 'spec.json') != self.cfg['genesis']:
            raise ValueError('chain spec changed since initialization')
        command = [binary, 'run', '--base-path', str(self.home/'data'), '--spec', str(self.home/'spec.json'),
                   '--port', str(self.cfg['rpc']), '--peers', ','.join(self.cfg['peers'] if args.peer is None else args.peer),
                   '--interval-ms', str(args.interval_ms)]
        if self.cfg['listen']:
            command += ['--peer-listen', self.cfg['listen']]
        if args.signer_key and args.observe:
            raise ValueError('select either a signing key or observer mode')
        if not args.observe and (self.cfg['identity'] or args.signer_key):
            command += ['--key', str(args.signer_key or self.home/'operator.key')]
        elif args.mine:
            raise ValueError('mining requires a local signing key')
        if args.mine:
            command.append('--mine')
        if args.manifest:
            if read(args.manifest)['genesis'] != self.cfg['genesis']:
                raise ValueError('launch manifest has a different genesis')
            command += ['--launch-manifest', str(args.manifest)]
        env = dict(os.environ, SILT_CONTROL_TOKEN=(self.home/'control.token').read_text().strip())
        os.execve(binary, command, env)

    def election(self):
        status = self.checked_status()
        candidate = self.rpc('/launch-anchor')['candidate']
        if not candidate:
            raise ValueError('the first funded election has not been mined')
        block = self.rpc(f'/block/{candidate["height"]}')
        if block['hash'] != candidate['hash']:
            raise ValueError('local mining history changed while checking the candidate; retry')
        manifest = dict(genesis=status['genesis'], election_height=block['height'], election_hash=block['hash'])
        return manifest, block['committee']

    def signed_account_call(self, status, action):
        binary=self.cfg['binary']
        if file_hash(binary)!=self.cfg['binary_sha256']:
            raise ValueError('local signing binary differs from the verified release')
        nonce=self.holdings(status,'nonces')
        wire=wallet(binary,'sign','--genesis',self.home/'spec.json','--key',self.home/'operator.key',
                    '--nonce',str(nonce),'--action',json.dumps(action))
        self.rpc('/transaction',data=bytes.fromhex(wire['scale']))
        return dict(submitted=wire['tx_id'],account_nonce=nonce)

    def rotate(self, args):
        status=self.checked_status()
        identity=self.cfg['identity']
        if not identity or status['ledger']['profile_version']<8:
            raise ValueError('rotation requires a stash account and active sessions')
        binary=self.cfg['binary']
        dest=wallet(binary,'decode-address','--address',args.new_account)
        package=read(args.proof)
        nonce=self.holdings(status,'nonces')
        if (package['genesis'],package['stash'],package['nonce'],package['key'])!=(
                self.cfg['genesis'],identity['account'],nonce,dest):
            raise ValueError('proof does not match the expected chain, stash, nonce and new signing account')
        wallet(binary,'verify-rotation','--genesis',self.home/'spec.json','--stash',identity['account'],
               '--new-account',dest,'--nonce',str(nonce),'--proof',json.dumps(package['proof']))
        return self.signed_account_call(status,{'Paid':{'fee':'Native','call':{'Stake':{'Rotate':{
            'key':list(bytes.fromhex(dest)),'proof':package['proof']}}}}})

    def bond(self, grains):
        status = self.checked_status()
        free = self.holdings(status, 'balances')
        fee = self.rpc('/economy')['fee']
        if not self.cfg['identity'] or grains <= 0 or grains > free-fee:
            raise ValueError(f'bond needs a signing identity and mature funds for stake plus fee; free={free}, fee={fee}')
        if self.holdings(status,'bonds') + grains < self.spec['min_self_bond']:
            raise ValueError('bond would leave the signer below the configured self-bond minimum')
        signed=self.signed_account_call(status,{'Bond':{'amount':grains}})
        return dict(submitted_bond_grains=grains,fee_grains=fee,account=self.cfg['identity']['account'],**signed)

    def evidence(self, args):
        status = self.checked_status()
        final = self.rpc('/sync/tip')['finalized']
        anchor = self.rpc('/launch-anchor')['configured']
        first = status['handoffHeight']
        heights = {0, final, *args.height}
        if anchor:
            heights.add(anchor['height'])
        if first:
            heights.update(h for h in (first-1, first, first+15, first+16) if h <= final)
        rows = []
        for h in sorted(heights):
            if h < 0 or h > final:
                raise ValueError(f'height {h} is outside the finalized prefix through {final}')
            block = self.rpc(f'/block/{h}')
            rows.append({k:block[k] for k in ('height', 'kind', 'hash', 'parent', 'stateRoot', 'extrinsicsRoot',
                                               'powIssued', 'posIssued', 'existing', 'committee', 'signers')})
        manifest = self.rpc('/launch-manifest') if self.rpc('/launch-anchor')['matched'] else None
        result = dict(format=1, genesis=self.cfg['genesis'], binary_sha256=self.cfg['binary_sha256'],
                      spec_sha256=file_hash(self.home/'spec.json'), identity=self.cfg['identity'],
                      launch_manifest=manifest, first_pos=first, finalized=final, blocks=rows)
        if 'evidence_source' in self.cfg:
            result['evidence_source'] = self.cfg['evidence_source']
        write_json(args.out, result)
        return dict(saved=str(args.out), finalized=final, sha256=file_hash(args.out))


def verify_evidence(paths):
    if len(paths) < 2:
        raise ValueError('comparison requires evidence from at least two nodes')
    reports = [read(p) for p in paths]
    first = reports[0]['first_pos']
    if not first or any(r['format'] != 1 or not r['launch_manifest'] for r in reports):
        raise ValueError('all evidence must cover a configured handoff')
    for k in ('genesis','launch_manifest','first_pos'):
        if any(r[k] != reports[0][k] for r in reports):
            raise ValueError(f'evidence disagrees on {k}')
    sources, documents, accounts = set(), set(), set()
    indexes, observed = [], {}
    fields = ('kind','hash','parent','stateRoot','extrinsicsRoot','powIssued','posIssued','existing','committee')
    for report in reports:
        document = json.dumps(report, sort_keys=True, separators=(',', ':'))
        source = report.get('evidence_source')
        account = (report.get('identity') or {}).get('account')
        if document in documents or (source and source in sources) or (account and account in accounts):
            raise ValueError('repeated operator evidence; collect each report from a different node')
        documents.add(document)
        if source:
            sources.add(source)
        if account:
            accounts.add(account)
        index = {}
        for block in report['blocks']:
            height = block['height']
            if height in index or not 0 <= height <= report['finalized']:
                raise ValueError('evidence contains a duplicate or unfinalized height')
            index[height] = block
            earlier = observed.setdefault(height, block)
            for key in fields:
                if block[key] != earlier[key]:
                    raise ValueError(f'evidence disagrees at height {height} on {key}')
        indexes.append(index)
    common = sorted(set.intersection(*(set(index) for index in indexes)))
    if first-1 not in common or first not in common:
        raise ValueError('missing the finalized handoff or its mining parent')
    last_mining, handoff = indexes[0][first-1], indexes[0][first]
    if (last_mining['kind'] != 'pow' or handoff['kind'] != 'pos' or handoff['parent'] != last_mining['hash'] or
        handoff['powIssued'] != last_mining['powIssued'] or last_mining['posIssued'] != 0 or
        handoff['posIssued'] != 250_000_000):
        raise ValueError('unexpected first staking subsidy or broken handoff ancestry for this short testnet')
    return dict(agreeing_heights=common, genesis=reports[0]['genesis'], handoff_hash=handoff['hash'],
                mining_issued=handoff['powIssued'], first_staking_grains=handoff['posIssued'],
                binary_hashes=sorted({r['binary_sha256'] for r in reports}), input_files=len(paths))


def main():
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--home', type=Path)
    cmd = parser.add_subparsers(dest='cmd', required=True)
    init = cmd.add_parser('init')
    init.add_argument('--node', type=Path, required=True)
    init.add_argument('--spec', type=Path, default=Path(__file__).with_name('testnet-spec.json'))
    init.add_argument('--port', type=int, default=9944)
    init.add_argument('--peer-listen')
    init.add_argument('--peer', action='append', default=[])
    init.add_argument('--observer', action='store_true')
    start = cmd.add_parser('run')
    start.add_argument('--mine', action='store_true')
    start.add_argument('--observe', action='store_true')
    start.add_argument('--signer-key',type=Path)
    start.add_argument('--peer', action='append')
    start.add_argument('--manifest', type=Path)
    start.add_argument('--interval-ms', type=int, default=3000)
    cmd.add_parser('status')
    rotate=cmd.add_parser('rotate')
    rotate.add_argument('--proof',required=True,type=Path)
    rotate.add_argument('--new-account',required=True)
    for name in ('mine-on','mine-off','mine-once','pause','resume'):
        cmd.add_parser(name)
    cmd.add_parser('bond').add_argument('--grains', type=int, required=True)
    cmd.add_parser('election').add_argument('--out', type=Path)
    cmd.add_parser('install').add_argument('--manifest', type=Path, required=True)
    evidence = cmd.add_parser('evidence')
    evidence.add_argument('--out', type=Path, required=True)
    evidence.add_argument('--height', type=int, action='append', default=[])
    cmd.add_parser('compare').add_argument('reports', nargs='+', type=Path)
    args = parser.parse_args()
    if args.cmd == 'compare':
        return verify_evidence(args.reports)
    if not args.home:
        parser.error('provide --home before the command')
    if args.cmd == 'init':
        return initialize(args)
    op = Operator(args.home)
    if args.cmd == 'run':
        op.run(args)
    elif args.cmd == 'rotate':
        return op.rotate(args)
    elif args.cmd == 'bond':
        return op.bond(args.grains)
    elif args.cmd == 'election':
        manifest, committee = op.election()
        if args.out:
            write_json(args.out, manifest)
        return dict(manifest=manifest, elected=committee)
    elif args.cmd == 'install':
        received = read(args.manifest)
        local, _ = op.election()
        if received != local:
            raise ValueError('local candidate and supplied manifest differ; compare histories before configuring an anchor')
        return op.rpc('/launch-manifest', control=True, data=json.dumps(received).encode())
    elif args.cmd == 'evidence':
        return op.evidence(args)
    elif args.cmd == 'status':
        status = op.checked_status()
        return dict(account_nonce=op.holdings(status,'nonces'),height=status['height'], phase=status['phase'], genesis=status['genesis'],
                    hash=status['hash'], finalized=op.rpc('/sync/tip')['finalized'],
                    account=op.cfg['identity'], mature_free=op.holdings(status, 'balances'),
                    self_bond=op.holdings(status, 'bonds'), handoff=status['handoffHeight'],
                    committee=status['committee'], launch=op.rpc('/launch-anchor'))
    else:
        op.checked_status()
        path = {'mine-on':'/mining/on','mine-off':'/mining/off','mine-once':'/mine-once',
                'pause':'/pause','resume':'/resume'}[args.cmd]
        return {k:v for k,v in op.rpc(path, control=True).items() if k in ('height','hash','phase')}


if __name__ == '__main__':
    try:
        print(json.dumps(main(), indent=2))
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError, http.client.HTTPException) as error:
        sys.exit(f'silt operator: {error}')
