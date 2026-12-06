"""Rehearse the normal browser and indexer on an existing private v38 launcher."""
import argparse
import base64
from contextlib import contextmanager, ExitStack
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread
import hashlib
import json
import os
from pathlib import Path
import socket
import ssl
import subprocess
import sys
import tempfile
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[2]
APP = ROOT / "tools/siltapp"
CODE = "0x71a71b69c0fe3d10e01426b54dd2e171ed142b4bb53eb42d936ea7941312e8b6"

@contextmanager
def background(command, log, env=None):
    with log.open("ab") as f:
        p = subprocess.Popen(command, stdout=f, stderr=f,env=env)
        try: yield p
        finally:
            p.terminate()
            try:p.wait(timeout=12)
            except subprocess.TimeoutExpired:p.kill();p.wait()

def wait(check, proc, log):
    for _ in range(200):
        if proc.poll() is not None: raise RuntimeError(log.read_text()[-1500:])
        if check(): return
        time.sleep(.1)
    raise RuntimeError("Local service timeout: "+log.read_text()[-500:])

def listening(port):
    try:
        with socket.create_connection(("127.0.0.1",port),.3): return True
    except OSError: return False

@contextmanager
def site_server(static, ports):
    class Static(SimpleHTTPRequestHandler):
        def end_headers(self):
            self.send_header("Cache-Control","no-store")
            self.send_header("Content-Security-Policy", "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; "
                f"worker-src 'self'; connect-src 'self' ws://127.0.0.1:{ports[1]}; style-src 'self' 'unsafe-inline'; "
                "img-src 'self' data:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'")
            super().end_headers()
        def log_message(self, *args): pass
    with ThreadingHTTPServer(("127.0.0.1",ports[0]),partial(Static,directory=str(static))) as http:
        thread=Thread(target=http.serve_forever,daemon=True);thread.start()
        try: yield
        finally: http.shutdown();thread.join()

def run(net, bridge, output):
    meta=json.loads((net/"network.json").read_text()); observer=meta["endpoint"]
    assert meta["ready"] and meta["chain_id"].startswith("silt_private_") and meta["transport"]=="pq-tls-v1"
    assert observer.startswith("https://127.0.0.1:") and meta["private_fee_candidate"]==CODE
    pin=net/meta["rpc_certificate"]; genesis=meta["genesis"]
    assert hashlib.sha256(pin.read_bytes()).hexdigest()==meta["transport_pins"]["observer:rpc"]
    with tempfile.TemporaryDirectory(prefix="silt-reader-") as work:
        work=Path(work); sock=str(work/"reader.sock"); backend=str(work/"history.sock"); assert len(sock.encode())<102
        ports=[]
        for _ in range(2):
            with socket.socket() as s:s.bind(("127.0.0.1",0));ports.append(s.getsockname()[1])
        assert len(set(ports))==2
        site=f"http://127.0.0.1:{ports[0]}";endpoint=f"https://127.0.0.1:{ports[1]}/"
        for tag in ("first","replacement"):
            cert,key=work/(tag+".pem"),work/(tag+".key")
            subprocess.run(["openssl","req","-x509","-newkey","ML-DSA-65","-nodes","-days","2","-subj","/CN=reader",
                "-addext","basicConstraints=critical,CA:FALSE","-addext","subjectAltName=IP:127.0.0.1",
                "-keyout",str(key),"-out",str(cert)],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,check=True)
            seed=subprocess.check_output(["openssl","pkey","-provparam","ml-dsa.output_formats=seed-only","-in",str(key)])
            (work/(tag+".identity")).write_bytes(cert.read_bytes()+seed)
            (work/(tag+".identity")).chmod(0o600)
            profile=dict(genesis=genesis,endpoint=endpoint,cert=base64.b64encode(ssl.PEM_cert_to_DER_cert(cert.read_text())).decode())
            (work/(tag+".json")).write_text(json.dumps(profile))
        def service(cert):
            return dict(os.environ,SILT_HISTORY_DB=str(work/"history.sqlite"),SILT_HISTORY_RPC=observer,
                SILT_HISTORY_GENESIS=genesis,SILT_HISTORY_RPC_CERT=str(pin),SILT_READER_SOCKET=backend)
        static=work/"static"
        def build(tag):
            target=work/("site-"+tag)
            subprocess.run(["sh",str(APP/"ops/build-static.sh"),str(target)],check=True,
                env={**{k:v for k,v in os.environ.items() if k!="SILTAPP_READER_PROFILE"},
                     **({"SILTAPP_READER_PROFILE":str(work/(tag+".json"))} if tag != "missing" else {})})
            if static.is_symlink():static.unlink()
            static.symlink_to(target)
        build("missing")
        record=dict(genesis=genesis,observerCertificateSha256=hashlib.sha256(pin.read_bytes()).hexdigest(),
            readerCertificateDerSha256={t:hashlib.sha256(ssl.PEM_cert_to_DER_cert((work/(t+".pem")).read_text())).hexdigest()
              for t in ("first","replacement")},tls="TLS 1.3 / X25519MLKEM768 / ML-DSA-65")
        node=["node",str(APP/"history/server.mjs")]; log=work/"history.log"
        for test, overrides in (("wrongObserverGenesis",{"SILT_HISTORY_GENESIS":"0x"+"00"*32}),
                                 ("wrongObserverPin",{"SILT_HISTORY_RPC_CERT":str(work/"first.pem")})):
            bad=subprocess.run(node,env={**service("first"),"SILT_HISTORY_DB":":memory:",**overrides},capture_output=True,text=True,timeout=25)
            assert bad.returncode and not os.path.exists(backend),test
            record[test]=bad.stderr.strip().splitlines()[-1]
        def chrome(mode,label):
            result=work/(label+".json")
            try: subprocess.run(["node",str(Path(__file__).with_name("private_reader_browser.cjs")),site,genesis,mode,str(result)],check=True,timeout=100)
            except subprocess.CalledProcessError:
                print(log.read_text()[-1200:],file=sys.stderr);raise
            record[label]=json.loads(result.read_bytes())
        carrierLog=work/"carrier.log"
        with site_server(static,ports), \
             background([str(bridge),"-site-origin",site,"-target",sock,"-listen-loopback",f"127.0.0.1:{ports[1]}"],carrierLog) as carrier:
            wait(lambda:listening(ports[1]),carrier,carrierLog)
            chrome("missing","missingProfile")
            build("first")
            from urllib.error import HTTPError
            foreign=urllib.request.Request("http://127.0.0.1:"+str(ports[1])+"/pq-rpc",headers={"Origin":"https://untrusted.invalid"})
            try: urllib.request.urlopen(foreign,timeout=3); raise AssertionError("foreign site admitted")
            except HTTPError as e: assert e.code==403;record["foreignSiteOriginRefused"]=True
            for tag in ("first","replacement"):
                with ExitStack() as stack:
                    server=stack.enter_context(background(node,log,service(tag)))
                    wait(lambda:os.path.exists(backend),server,log)
                    origin=stack.enter_context(background([str(bridge.with_name("reader-origin")),"-listen",sock,
                        "-host","127.0.0.1","-private-port",str(ports[1]),"-identity",str(work/(tag+".identity")),
                        "-reader-backend-socket",backend],log))
                    wait(lambda:os.path.exists(sock),origin,log)
                    probe=subprocess.run(["openssl","s_client","-unix",sock,"-tls1_3","-groups","X25519"],input="",capture_output=True,text=True)
                    assert probe.returncode and "alert" in probe.stderr.lower(),probe.stderr
                    record["classicalKeyExchangeRefused"]=True
                    no_sig=subprocess.run(["openssl","s_client","-unix",sock,"-tls1_3","-groups","X25519MLKEM768","-sigalgs","ed25519"],input="",capture_output=True,text=True)
                    assert no_sig.returncode and "alert" in no_sig.stderr.lower(),no_sig.stderr
                    record["classicalOnlySignatureRefused"]=True
                    good=subprocess.run(["openssl","s_client","-unix",sock,"-tls1_3","-groups","X25519MLKEM768","-sigalgs","mldsa65",
                                         "-CAfile",str(work/(tag+".pem")),"-verify_return_error","-verify_ip","127.0.0.1","-brief"],input="",capture_output=True,text=True)
                    assert good.returncode==0,good.stderr

                    if tag=="replacement":
                        chrome("reject","retiredPin");build(tag)
                    chrome("accept",tag+"Browser")
        output.write_text(json.dumps(record,indent=2)+"\n")
        print("Verified pinned reader, history, refusal and rotation:",output)

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for field in ("network","carrier","output"):p.add_argument("--"+field,type=Path,required=True)
    a=p.parse_args();run(a.network.resolve(),a.carrier.resolve(),a.output.resolve())
