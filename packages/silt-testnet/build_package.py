#!/usr/bin/env python3
"""Build a deterministic Silt operator distribution from explicitly selected project files."""
import argparse
import gzip
import hashlib
import io
from pathlib import Path, PurePosixPath
import subprocess
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[2]
KIT = ROOT / 'packages/silt-testnet'
PREFIX = 'silt-operator-testnet'
TEXT_FILES = ('LICENSE','NOTICE','README.md','OVERVIEW.md','ROADMAP.md','AUDIT.md','package.json')
KIT_FILES = ('START-HERE.md', 'OPERATORS.md', 'REVIEW.md', 'silt_operator.py',
             'testnet-spec.json', 'MINING-PILOT.md', 'mining_pilot.py')
CRATES = ('runtime','election','consensus','node','replay')

def public_source_name(name):
    """Names allowed in a Git-derived source publication and its checksum inventory."""
    parts = name.split('/')
    if any(p in ('', '.', '..') for p in parts) or any(ord(c) < 32 or ord(c) == 127 or c == '\\' for c in name):
        return False
    path = PurePosixPath(name.lower())
    if any(p in ('.git', '.runs', '.ssh', '.gnupg', '.aws', '.silt', 'target', 'private-node')
           for p in path.parts):
        return False
    if path.name.startswith('.env.') and path.name not in ('.env.example', '.env.sample', '.env.template'):
        return False
    return (path.name not in ('.env', '.netrc', '.git-credentials', '.ds_store', 'control.token',
                              'id_rsa', 'id_ecdsa', 'id_ed25519', 'id_dsa', 'secret_ed25519',
                              'mnemonic.txt', 'seed.txt', 'wallet.key')
            and path.parts[-2:] != ('.docker', 'config.json')
            and '.key.' not in path.name and '.sqlite-' not in path.name and '.sqlite3-' not in path.name
            and path.suffix not in ('.key', '.p12', '.pfx', '.sqlite', '.sqlite3'))


def add_member(archive, name, data, executable=False, prefix=PREFIX):
    item = tarfile.TarInfo(prefix + '/' + name)
    item.size = len(data)
    item.mode = 0o755 if executable else 0o644
    item.mtime = 0
    archive.addfile(item,io.BytesIO(data))


def collect():
    # No globs over operator homes, build output, or the working tree at large.
    sources = {name:ROOT/name for name in TEXT_FILES}
    sources.update({name:KIT/name for name in KIT_FILES})
    sources.update({'packages/silt-testnet/'+name:KIT/name for name in (*KIT_FILES,'build_package.py')})
    def include(path):
        if path.is_symlink() or not path.is_file():
            raise ValueError('expected regular source file: ' + str(path))
        sources[path.relative_to(ROOT).as_posix()] = path
    for name in CRATES:
        base=ROOT/'substrate'/name
        for filename in ('Cargo.toml','Cargo.lock'):
            include(base/filename)
        for subtree in ('src','tests','examples'):
            for pattern in ('*.rs','*.mjs'):
                for path in (base/subtree).rglob(pattern):
                    include(path)
    for directory in ('src','test'):
        for path in (ROOT/directory).rglob('*.mjs'):
            include(path)
    for path in (ROOT/'test/fixtures').glob('*.csv'):
        include(path)
    include(ROOT/'substrate/clients/README.md')
    for path in (ROOT/'substrate/clients').glob('*.py'):
        include(path)
    localnet=ROOT/'substrate/localnet'
    for pattern in ('*.py','*.md','verified-*.json'):
        for path in localnet.glob(pattern):
            include(path)
    return sources


def build(output):
    sources=collect()
    if output.exists() or output.with_suffix(output.suffix+'.sha256').exists():
        raise FileExistsError('use a fresh output path')
    output.parent.mkdir(parents=True,exist_ok=True)
    hashes=[]
    with tempfile.TemporaryFile(dir=output.parent) as tmp:
        with gzip.GzipFile(filename='',mode='wb',fileobj=tmp,mtime=0) as zipped:
            with tarfile.open(fileobj=zipped,mode='w',format=tarfile.USTAR_FORMAT) as archive:
                for name,path in sorted(sources.items()):
                    if path.is_symlink() or not path.is_file():
                        raise ValueError('unavailable source file '+str(path))
                    data=path.read_bytes()
                    # Top-level copies are the operator entry points. Their canonical
                    # copies stay under packages/ so the archive can rebuild itself.
                    if name in KIT_FILES and name.endswith('.md'):
                        data=data.replace(b'](../../', b'](')
                    add_member(archive,name,data,name=='silt_operator.py')
                    hashes.append(hashlib.sha256(data).hexdigest()+'  '+name+'\n')
                add_member(archive,'FILES.sha256',''.join(hashes).encode())
        tmp.seek(0)
        digest=hashlib.sha256()
        with output.open('xb') as target:
            for chunk in iter(lambda:tmp.read(1024*1024),b''):
                digest.update(chunk)
                target.write(chunk)
    with output.with_suffix(output.suffix+'.sha256').open('x') as target:
        target.write(digest.hexdigest()+'  '+output.name+'\n')
    print(f'{len(hashes)} files; {output.stat().st_size} bytes; SHA-256 {digest.hexdigest()}')


def build_revision(output, revision):
    """Export exactly the reviewed commit. Local untracked content never enters the archive."""
    commit = subprocess.check_output(
        ['git', 'rev-parse', '--verify', '--end-of-options', revision + '^{commit}'], cwd=ROOT, text=True
    ).strip()
    archive_bytes = subprocess.check_output(['git', 'archive', '--format=tar', commit], cwd=ROOT)
    files = {}
    with tarfile.open(fileobj=io.BytesIO(archive_bytes), mode='r:') as archive:
        for member in archive:
            name = member.name
            parts = Path(name).parts
            if member.isdir() or parts[0] == 'dist':
                continue
            if not member.isfile() or not public_source_name(name):
                raise ValueError('private, non-regular or invalid Git source member')
            files[name] = (archive.extractfile(member).read(), bool(member.mode & 0o111))
    for required in ('substrate/sdk-node/Cargo.lock', 'substrate/clients/wallet/Cargo.lock',
                     'packages/silt-testnet/docker/SDK.Dockerfile', 'substrate/runtime/src/sdk.rs'):
        if required not in files:
            raise ValueError('this revision predates the SDK release: missing ' + required)
    if 'SOURCE_COMMIT' in files or 'FILES.sha256' in files:
        raise ValueError('reserved release manifest name in source tree')
    files['SOURCE_COMMIT'] = ((commit + '\n').encode(), False)
    inventory = ''.join(hashlib.sha256(data).hexdigest() + '  ' + name + '\n'
                        for name, (data, _) in sorted(files.items()))
    files['FILES.sha256'] = (inventory.encode(), False)
    checksum = output.with_suffix(output.suffix + '.sha256')
    if output.exists() or checksum.exists():
        raise FileExistsError('use a fresh output path')
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryFile(dir=output.parent) as tmp:
        with gzip.GzipFile(filename='', mode='wb', fileobj=tmp, mtime=0) as compressed:
            with tarfile.open(fileobj=compressed, mode='w', format=tarfile.USTAR_FORMAT) as archive:
                for name, (data, executable) in sorted(files.items()):
                    add_member(archive, name, data, executable, 'silt-sdk-testnet')
        tmp.seek(0)
        digest = hashlib.sha256()
        with output.open('xb') as out:
            for chunk in iter(lambda: tmp.read(1024*1024), b''):
                digest.update(chunk)
                out.write(chunk)
    with checksum.open('x') as out:
        out.write(f'{digest.hexdigest()}  {output.name}\n')
    print(f'{commit}  {digest.hexdigest()}  {output.name}')


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output',type=Path)
    parser.add_argument('--revision', help='package the SDK release from this exact Git revision')
    args = parser.parse_args()
    if args.revision:
        build_revision(args.output.resolve(), args.revision)
    else:
        build(args.output.resolve())
