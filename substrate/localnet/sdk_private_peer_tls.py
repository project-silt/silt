"""Sync two real Silt nodes over a private, mutually authenticated hybrid TLS link."""
import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import secrets
import subprocess
import tempfile
import time

from sdk_docker import Node, ROOT, boot_network, common_hash, docker, parallel, require, wait


class PrivatePeer(Node):
    def network_options(self):
        options = super().network_options()
        options[options.index("--listen-addr")+1] = "/ip4/127.0.0.1/tcp/30333"
        for i, option in enumerate(options):
            if option == "--reserved-nodes":
                options[i+1] = f"/ip4/127.0.0.1/tcp/30335/p2p/{self.peers[0].id}"
        return [*options, "--reserved-only"]


def credentials(home, name):
    def ssl(*args):
        subprocess.run(["openssl", *args], cwd=home, check=True, capture_output=True)
    ca, leaf = name+"-ca", name+"-leaf"
    ssl("req","-x509","-new","-newkey","ML-DSA-65","-noenc","-days","1","-subj","/CN="+ca,
        "-addext","basicConstraints=critical,CA:TRUE","-addext","keyUsage=critical,keyCertSign",
        "-keyout",ca+".key","-out",ca+".pem")
    ssl("req","-new","-newkey","ML-DSA-65","-noenc","-subj","/CN="+name,
        "-keyout",leaf+".key","-out",leaf+".csr")
    ext = home/(name+".ext")
    ext.write_text(f"basicConstraints=critical,CA:FALSE\nsubjectAltName=DNS:{name}\n"
                   "keyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth,clientAuth\n")
    ssl("x509","-req","-in",leaf+".csr","-CA",ca+".pem","-CAkey",ca+".key","-set_serial","2",
        "-days","1","-extfile",str(ext),"-out",leaf+".pem")
    return (home/(leaf+".pem")).read_bytes() + (home/(leaf+".key")).read_bytes()


def gateway(node, peer, peer_name):
    template = (ROOT/"packages/silt-testnet/private-peer-tls.cfg.in").read_text()
    return template.replace("@LISTEN_IP@", node.transit).replace("@REMOTE_IP@", peer.transit).replace(
        "@REMOTE_CERT_NAME@", peer_name)


def run(home, args):
    run = "silt-peer-tls-"+secrets.token_hex(5)
    label = "org.silt.localnet.run="+run
    operator = docker("image","inspect","--format","{{.Id}}",args.image)
    proxy = docker("image","inspect","--format","{{.Id}}",args.proxy_image)
    params = json.loads((ROOT/"packages/silt-testnet/sdk-testnet-spec.json").read_text())
    params["difficulty"] = 600_000
    raw = home/"raw.json"
    raw.write_text(docker("run","--pull=never","--rm","--network","none","-i",operator,"silt-sdk-node",
                          "build-spec","--parameters","/dev/stdin","--runtime-wasm","/usr/local/share/silt/runtime.wasm",
                          input_text=json.dumps(params)))
    names = ["silt-a.test","silt-b.test"]
    keys = [credentials(home, n) for n in names]
    with ExitStack() as stack:
        networks, subnets = boot_network(stack, run, label)
        nodes = [PrivatePeer(i,run,operator,stack,networks,subnets,raw,label,validator=i==0) for i in range(2)]
        parallel(nodes, lambda n:n.start())
        genesis = common_hash(nodes,0)
        require(genesis, "genesis mismatch")
        for i,node in enumerate(nodes):
            peer = nodes[1-i]
            node.genesis, node.peers = genesis, [peer]
            private = home/names[i]
            private.mkdir(mode=0o700)
            cert = private/"identity.pem"
            cert.write_bytes(keys[i])
            cert.chmod(0o600)
            (private/"peer-ca.pem").write_bytes((home/(names[1-i]+"-ca.pem")).read_bytes())
            (private/"haproxy.cfg").write_text(gateway(node,peer,names[1-i]))
            name = node.name+"-tls"
            docker("run","--pull=never","-d","--name",name,"--label",label,"--network","container:"+node.name,
                   "--cap-drop","ALL","--read-only","--security-opt","no-new-privileges",
                   "--mount",f"type=bind,source={private},target=/link,readonly",proxy,
                   "haproxy","-db","-f","/link/haproxy.cfg")
            stack.callback(docker,"rm","-f",name)
            require(docker("inspect","--format","{{.State.Running}}",name) == "true",docker("logs",name))
        parallel(nodes,lambda n:n.restart())
        wait("mutually authenticated peers", lambda: all(
            {row["peerId"] for row in n.rpc("system_peers")} == {n.peers[0].id} for n in nodes), 75)
        # The inner P2P port is loopback-only. Verify from the other container, while both are live.
        for node in nodes:
            for addr in (node.peers[0].transit, node.peers[0].local):
                node.inside("python3","-c","import socket,sys; s=socket.socket(); s.settimeout(2); assert s.connect_ex((sys.argv[1],30333)) != 0", addr)
        miner, observer = nodes
        miner.restart(4)
        wait("first four blocks across authenticated link", lambda:common_hash(nodes,4))
        # Use the observer's own CA trust for the real server, while omitting the required client cert.
        rejected = observer.name+"-tls"
        result = subprocess.run(["docker","exec",rejected,"openssl","s_client","-connect",miner.transit+":30334",
                                 "-tls1_3","-groups","X25519MLKEM768","-sigalgs","mldsa65","-verify_return_error",
                                 "-CAfile","/link/peer-ca.pem","-verify_hostname",names[0],"-brief","-ign_eof"],
                                capture_output=True,input=b"",timeout=10)
        require(result.returncode != 0 and b"certificate required" in result.stderr.lower(),"missing mTLS peer credential was not rejected")
        docker("stop",rejected)
        wait("link closed",lambda:observer.rpc("system_health")["peers"] == 0)
        miner.restart(8)
        wait("miner advanced locally",lambda:miner.best() >= 8)
        time.sleep(3)
        require(observer.best() == 4, "observer received blocks without its authenticated route")
        docker("start",rejected)
        observer.restart()
        agreed = wait("restored certificate path and synced missing blocks",lambda:common_hash(nodes,8))
        return dict(scope="Two isolated Silt nodes and HAProxy gateways on one local Docker Engine; PoW sync",
                    operatorImage=operator,gatewayImage=proxy,genesis=genesis,negotiation=dict(
                        tls="1.3",onlyPermittedGroup="X25519MLKEM768",mutualAuthentication="ML-DSA-65",
                        nativePeerIdentity="Ed25519",nativeHandshake="Noise/X25519"),
                    peers=[n.id for n in nodes],nativePortExternallyReachable=False,missingClientCertRejected=True,
                    observerHeightWhileGatewayStopped=4,commonHeightAfterReconnect=8,commonHash=agreed)

if __name__ == "__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image",default="silt-sdk:equal-votes-v30")
    parser.add_argument("--proxy-image",default="silt-test:transport")
    parser.add_argument("--output",type=Path,required=True)
    args=parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        result=run(Path(tmp),args)
    args.output.write_text(json.dumps(result,indent=2)+"\n")
