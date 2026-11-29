#!/usr/bin/env python3
"""Build a deterministic Silt operator distribution from explicitly selected project files."""
import argparse
import gzip
import hashlib
import io
from pathlib import Path
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[2]
KIT = ROOT / 'packages/silt-testnet'
PREFIX = 'silt-operator-testnet'
TEXT_FILES = ('README.md','ROADMAP.md','AUDIT.md','package.json')
KIT_FILES = ('START-HERE.md', 'OPERATORS.md', 'REVIEW.md', 'silt_operator.py',
             'testnet-spec.json', 'MINING-PILOT.md', 'mining_pilot.py')
CRATES = ('runtime','election','consensus','node','replay')


def add_member(archive, name, data, executable=False):
    item = tarfile.TarInfo(PREFIX + '/' + name)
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


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output',type=Path)
    build(parser.parse_args().output.resolve())
