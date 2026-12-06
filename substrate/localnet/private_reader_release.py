"""Offline signing and private promotion rehearsal for the explorer's actual static distribution."""
import argparse
import base64
from functools import partial
import hashlib
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import ssl
import subprocess
import sys
import tempfile
from threading import Thread
import urllib.request

ROOT = Path(__file__).resolve().parents[2]
APP = ROOT/"tools/siltapp"
MANIFEST = ROOT/"packages/silt-testnet/release_manifest.mjs"
PROMOTE = APP/"ops/site/release.py"
RELEASE = "siltapp-v38-private-signing-rehearsal"

def command(*args, **kwargs):
    return subprocess.run(args, check=True, capture_output=True, **kwargs).stdout

def sha(data):
    return hashlib.sha256(data).hexdigest()

def make_cert(work, name):
    key, cert = work/(name+".key"), work/(name+".pem")
    command("openssl","req","-x509","-newkey","ML-DSA-65","-nodes","-days","2",
            "-subj","/CN=private-reader","-addext","basicConstraints=critical,CA:FALSE",
            "-addext","subjectAltName=IP:127.0.0.1","-keyout",str(key),"-out",str(cert))
    return base64.b64encode(ssl.PEM_cert_to_DER_cert(cert.read_text())).decode()

def rehearse(download, output):
    genesis = json.loads((ROOT/"substrate/localnet/verified-private-v38-explorer-history-transport.json").read_bytes())["genesis"]
    download.mkdir(mode=0o700, parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="siltapp-offline-signing-") as private:
        private=Path(private)
        reader = dict(endpoint="https://127.0.0.1:27446/", genesis=genesis, cert=make_cert(private,"reader"))
        substitute = make_cert(private, "replacement")
        profile = private/"reader.json";profile.write_text(json.dumps(reader))
        site = download/"site"
        command("sh", str(APP/"ops/build-static.sh"), str(site), env=dict(os.environ,SILTAPP_READER_PROFILE=str(profile)))
        private_key, public_key = private/"offline.key", private/"trusted.pem"
        command("openssl","genpkey","-algorithm","ML-DSA-65","-out",str(private_key))
        command("openssl","pkey","-in",str(private_key),"-pubout","-out",str(public_key))
        # Provision the verifier's trust input separately from the downloaded public key and detached signature.
        pin = sha(command("openssl","pkey","-pubin","-in",str(public_key),"-pubout","-outform","DER"))
        trusted=private/"operator-trust.json";trusted.write_text(json.dumps(dict(pin=pin,release=RELEASE,genesis=genesis)))
        (download/"release-public.pem").write_bytes(public_key.read_bytes())
        manifest=download/"release.json";signature=download/"release.sig"
        manifest.write_bytes(command("node",str(MANIFEST),"prepare-site","--bundle",str(site),"--release",RELEASE,"--genesis-hash",genesis))
        command("openssl","pkeyutl","-sign","-rawin","-inkey",str(private_key),"-in",str(manifest),"-out",str(signature))
        conf=json.loads(trusted.read_bytes())
        served=private/"served"
        promote=[sys.executable,str(PROMOTE),str(served),"--signed-download",str(download),"--pin",conf["pin"],
                 "--release",conf["release"],"--expected-genesis",conf["genesis"]]
        command(*promote)
        current=served/"current"; old=os.readlink(current)
        checks={}
        def refuse(case,args):
            result=subprocess.run(args,capture_output=True,text=True)
            assert result.returncode and os.readlink(current)==old,case
            reason=next((line.strip() for line in result.stderr.splitlines() if line.startswith("silt-release:")),None)
            assert reason, result.stderr
            checks[case]=reason
        for name in ("index.html","app.mjs","silt-pq/worker.js","silt-pq/client.wasm","reader-profile.mjs"):
            asset=site/name; original=asset.read_bytes()
            try:
                if name=="reader-profile.mjs":
                    altered=original.replace(reader["cert"].encode(),substitute.encode())
                    assert altered!=original
                elif name.endswith(".wasm"):altered=original[:-1]+bytes([original[-1]^1])
                else:altered=original+b"\n"
                asset.write_bytes(altered);refuse("changed:"+name,promote)
            finally:asset.write_bytes(original)
        (site/"unexpected.mjs").write_text("export default 1")
        refuse("extraAsset",promote);(site/"unexpected.mjs").unlink()
        wrong=promote.copy(); wrong[wrong.index(pin)]="0"*64;refuse("wrongTrustedFingerprint",wrong)
        wrong=promote.copy();wrong[wrong.index(genesis)]="0x"+"00"*32;refuse("wrongGenesis",wrong)
        wrong=promote.copy();wrong[wrong.index(RELEASE)]="wrong-release";refuse("wrongRelease",wrong)
        original=signature.read_bytes();signature.write_bytes(bytes([original[0]^1])+original[1:])
        refuse("modifiedSignature",promote);signature.write_bytes(original)
        rollback=[sys.executable,str(PROMOTE),str(served),"--use",Path(old).parent.name,"--pin",pin,
                  "--release",RELEASE,"--expected-genesis",genesis]
        command(*rollback)
        # Serve exactly what the verified activation selected. No blockchain endpoint is contacted.
        inventory = json.loads(manifest.read_bytes())
        class Silent(SimpleHTTPRequestHandler):
            def log_message(self, *_): pass
        with ThreadingHTTPServer(("127.0.0.1",0),partial(Silent,directory=str(current))) as http:
            thread=Thread(target=http.serve_forever,daemon=True);thread.start()
            try:
                for file in inventory["files"]:
                    url=urllib.parse.quote(file["path"])
                    with urllib.request.urlopen(f"http://127.0.0.1:{http.server_port}/{url}",timeout=5) as response:
                        data=response.read()
                    assert sha(data)==file["sha256"] and len(data)==file["bytes"],file["path"]
            finally:http.shutdown();thread.join()
        file_hashes={f["path"]:f["sha256"] for f in inventory["files"]}
        output.write_text(json.dumps(dict(release=RELEASE,genesis=genesis,format=inventory["format"],
            signingKey="disposable offline ML-DSA-65",trustedFingerprint=pin,reader=inventory["reader"],
            manifestSha256=sha(manifest.read_bytes()),signatureSha256=sha(signature.read_bytes()),filesServed=len(file_hashes),
            nativeVerifierSha256=sha(MANIFEST.read_bytes()),checkedAssets=file_hashes,refused=checks,
            retainedActiveRelease=True,verifiedRollback=True,scope="Operator verification before static serving; private signing rehearsal with a fresh reader certificate."),indent=2)+"\n")
        print(f"Verified all {len(file_hashes)} served assets and {len(checks)} refusal cases.")

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--download",required=True,type=Path);p.add_argument("--output",required=True,type=Path)
    a=p.parse_args();rehearse(a.download.resolve(),a.output.resolve())
