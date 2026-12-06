"""Four isolated Silt nodes connected exclusively through pairwise pinned PQ TLS."""

import base64
import hashlib
import json
import subprocess
import sys

from sdk_docker import ROOT, docker, wait

sys.path.insert(0, str(ROOT / "substrate/clients"))
sys.path.insert(0, str(ROOT / "packages/mainnet"))
from pq_transport import DEFAULTS, TLS
from sdk_signer_rewards_observer import commit_signers
from signature_rehearsal.run import verify_checkpoint
from sdk_wallet import extrinsic_bytes


def local_rpc(ns, method, *params):
    script = (
        "import json,urllib.request,sys;"
        "req=urllib.request.Request('http://127.0.0.1:9944',data=sys.argv[1].encode(),"
        "headers={'Content-Type':'application/json'});"
        "print(json.dumps(json.load(urllib.request.urlopen(req,timeout=4))['result']))"
    )
    return json.loads(
        docker(
            "exec",
            ns,
            "python3",
            "-c",
            script,
            json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=params)),
        )
    )


def negotiated_peer_routes(prefix, count):
    """Authenticate each direction with that source gateway's actual client key."""
    routes = []
    for sender in range(count):
        for receiver in range(count):
            if receiver == sender:
                continue
            hostname = FinalityMesh.host(receiver)
            result = subprocess.run(
                [
                    "docker",
                    "exec",
                    "-i",
                    f"{prefix}-egress-{sender}",
                    "openssl",
                    "s_client",
                    "-brief",
                    "-tls1_3",
                    "-connect",
                    f"{hostname}:{31000 + sender}",
                    "-CAfile",
                    f"/id/peer-{receiver}.pem",
                    "-verify_hostname",
                    hostname,
                    "-verify_return_error",
                    "-cert",
                    "/id/identity.pem",
                    "-key",
                    "/id/identity.pem",
                ],
                input=b"",
                capture_output=True,
                timeout=10,
                check=True,
            )
            transcript = result.stderr.decode().lower().replace("ml-dsa-65", "mldsa65")
            for expected in ("verification: ok", "tlsv1.3", "mldsa65", "x25519mlkem768"):
                assert expected in transcript, (sender, receiver, transcript)
            routes.append([FinalityMesh.host(sender), hostname])
    return routes


class FinalityMesh:
    def __init__(self, home, prefix, network, clean, node_image, primary_ns):
        self.clean = clean
        self.root = home / "mesh"
        self.root.mkdir(mode=0o700)
        self.prefix = prefix
        self.network = network
        self.node_image = node_image
        self.proxy = docker("image", "inspect", "-f", "{{.Id}}", "silt-test:transport")
        self.participants = range(4)
        self.ns = [primary_ns]
        self.edges = []
        self.sockets = []
        self.pin_hashes = []
        for i in self.participants:
            if i:
                self.ns.append(self._start(f"isolated-{i}", "none", [], self.node_image, "sleep", "infinity"))
            self.edges.append(
                self._start(
                    f"edge-{i}", network, ["--network-alias", self.host(i)], self.proxy, "sleep", "infinity"
                )
            )
            volume = f"{prefix}-link-{i}"
            docker("volume", "create", volume)
            clean.callback(docker, "volume", "rm", volume)
            self.sockets.append(["-v", volume + ":/link"])
            folder = self.root / str(i)
            folder.mkdir(mode=0o700)
            subprocess.run(
                [
                    "openssl",
                    "req",
                    "-x509",
                    "-newkey",
                    "ML-DSA-65",
                    "-noenc",
                    "-days",
                    "1",
                    "-subj",
                    "/CN=" + self.host(i),
                    "-addext",
                    "subjectAltName=DNS:" + self.host(i),
                    "-addext",
                    "basicConstraints=critical,CA:FALSE",
                    "-addext",
                    "keyUsage=critical,digitalSignature",
                    "-keyout",
                    folder / "peer.key",
                    "-out",
                    folder / "peer.crt",
                ],
                check=True,
                capture_output=True,
            )
            (folder / "identity.pem").write_bytes(
                (folder / "peer.crt").read_bytes() + (folder / "peer.key").read_bytes()
            )
            self.pin_hashes.append(hashlib.sha256((folder / "peer.crt").read_bytes()).hexdigest())
        for i in self.participants:
            self._gateways(i)
        self.peer_ids = []

    @staticmethod
    def host(i):
        return f"finality-{i}.silt.test"

    def _start(self, label, ns, options, image, *cmd):
        name = self.prefix + "-" + label
        docker("run", "-d", "--pull=never", "--network", ns, "--name", name, *options, image, *cmd)
        self.clean.callback(docker, "rm", "-f", name)
        return name

    def _gateways(self, i):
        folder = self.root / str(i)
        native = [
            DEFAULTS,
            "listen ingress\n    bind /link/in.sock mode 660\n    server node 127.0.0.1:30333",
        ]
        edge = [DEFAULTS]
        for j in self.participants:
            if j == i:
                continue
            pin = folder / f"peer-{j}.pem"
            pin.write_bytes((self.root / str(j) / "peer.crt").read_bytes())
            # Only the expected opposite leaf is a trust anchor on this listener.
            edge.append(f"""listen from-{j}
    bind :{31000 + j} ssl crt /id/identity.pem ca-file /id/{pin.name} verify required {TLS} client-sigalgs mldsa65
    server native /link/in.sock
listen to-{j}
    bind /link/to-{j}.sock mode 660
    server peer {self.host(j)}:{31000 + i} ssl crt /id/identity.pem ca-file /id/{pin.name} verify required verifyhost {self.host(j)} sni str({self.host(j)}) {TLS}""")
            native.append(f"""listen to-{j}
    bind 127.0.0.1:{32000 + j}
    server dialer /link/to-{j}.sock""")
        (folder / "outer.cfg").write_text("\n".join(edge) + "\n")
        (folder / "inner.cfg").write_text("\n".join(native) + "\n")
        self._start(
            f"egress-{i}",
            "container:" + self.edges[i],
            [*self.sockets[i], "-v", f"{folder}:/id:ro"],
            self.proxy,
            "haproxy",
            "-db",
            "-f",
            "/id/outer.cfg",
        )
        self._start(
            f"loop-{i}",
            "container:" + self.ns[i],
            [*self.sockets[i], "-v", f"{folder / 'inner.cfg'}:/cfg:ro"],
            self.proxy,
            "haproxy",
            "-db",
            "-f",
            "/cfg",
        )

    def collect_ids(self):
        self.peer_ids = [
            wait("native peer ID", lambda n=ns: local_rpc(n, "system_localPeerId"), 55) for ns in self.ns
        ]
        if len(set(self.peer_ids)) != 4:
            raise RuntimeError("finality nodes must have independent peer identities")

    def reserved(self, i):
        args = []
        for j in self.participants:
            if j != i:
                args += ["--reserved-nodes", f"/ip4/127.0.0.1/tcp/{32000 + j}/p2p/{self.peer_ids[j]}"]
        return args

    def identity_controls(self):
        folder = self.root / "probe"
        folder.mkdir(mode=0o700)
        for i, label in [(0, "server"), (1, "enrolled"), (2, "other")]:
            name = "peer.crt" if i == 0 else "identity.pem"
            (folder / (label + ".pem")).write_bytes((self.root / str(i) / name).read_bytes())
        probe = self._start(
            "pq-probe", self.network, ["-v", f"{folder}:/probe:ro"], self.proxy, "sleep", "infinity"
        )

        def connect(identity, *extra):
            cred = (
                ["-cert", "/probe/" + identity + ".pem", "-key", "/probe/" + identity + ".pem"]
                if identity
                else []
            )
            result = subprocess.run(
                [
                    "docker",
                    "exec",
                    "-i",
                    probe,
                    "openssl",
                    "s_client",
                    "-tls1_3",
                    "-brief",
                    "-connect",
                    self.host(0) + ":31001",
                    "-CAfile",
                    "/probe/server.pem",
                    "-verify_hostname",
                    self.host(0),
                    "-verify_return_error",
                    *cred,
                    *extra,
                ],
                input=b"",
                capture_output=True,
                timeout=12,
            )
            return result.stderr.decode().lower().replace("ml-dsa-65", "mldsa65")

        positive = connect("enrolled")
        for word in ("verification: ok", "mldsa65", "x25519mlkem768"):
            assert word in positive, (word, positive)
        for label, error in [
            (connect("enrolled", "-groups", "X25519"), "handshake failure"),
            (connect("enrolled", "-sigalgs", "ecdsa_secp256r1_sha256"), "handshake failure"),
            (connect("other", "-ign_eof"), "unknown ca"),
            (connect(None, "-ign_eof"), "certificate required"),
        ]:
            assert error in label, (error, label)
        return dict(
            negotiated="TLSv1.3 / X25519MLKEM768 / ML-DSA-65 mTLS",
            distinctEndpointPins=self.pin_hashes,
            perPeerPinnedDirectedRoutes=12,
            authenticatedDirectedRoutes=negotiated_peer_routes(self.prefix, len(self.participants)),
            classicalKeyExchangeRejected=True,
            classicalSignatureRejected=True,
            wrongPeerLeafRejected=True,
            missingPeerCredentialRejected=True,
            publiclyPublishedPorts=0,
        )

    def certificate(self, chain, height, committee):
        block = chain.call("chain_getBlockHash", height)
        parent = chain.call("chain_getHeader", block)["parentHash"]
        record = chain.call("chain_getBlock", block)
        (proof,) = [wire for engine, wire in record["justifications"] if extrinsic_bytes(engine) == b"SILT"]
        temp = self.root / f"checkpoint-{height}"
        temp.mkdir()
        verified = verify_checkpoint(chain, height, block, record, temp)
        prepares = sorted(verified["prepare"])
        commits = sorted(verified["commit"])
        assert len(prepares) >= 3 and len(commits) >= 3
        assert set(prepares + commits) <= set(committee)
        assert all(suite == 65 for phase in ("prepare", "commit") for suite in verified[phase].values())

        # The independent verifier leaves the last validated commit signature in temp.
        def verify_last(phase):
            result = subprocess.run(
                [
                    "openssl",
                    "pkeyutl",
                    "-verify",
                    "-rawin",
                    "-pubin",
                    "-inkey",
                    "key.der",
                    "-keyform",
                    "DER",
                    "-in",
                    "message",
                    "-sigfile",
                    "signature",
                    "-pkeyopt",
                    "context-string:silt-checkpoint-v2/" + phase,
                ],
                cwd=temp,
                capture_output=True,
            )
            if result.returncode not in (0, 1):
                raise RuntimeError(f"OpenSSL verifier failed: {result.stderr.decode()}")
            return result.returncode == 0

        assert verify_last("commit")
        assert not verify_last("prepare")
        signature = temp / "signature"
        original = signature.read_bytes()
        signature.write_bytes(bytes([original[0] ^ 1]) + original[1:])
        assert not verify_last("commit")
        next_block = wait(
            "child of finalized payout", lambda: chain.call("chain_getBlockHash", height + 1), 75
        )
        child = chain.call("chain_getBlock", next_block)["block"]
        assert child["header"]["parentHash"] == block
        view, rewarded = commit_signers(child["extrinsics"][0])
        assert len(rewarded) >= 3 and set(rewarded) <= set(committee)
        observations = []
        for i, ns in enumerate(self.ns):

            def matches():
                head = local_rpc(ns, "chain_getFinalizedHead")
                final_height = int(local_rpc(ns, "chain_getHeader", head)["number"], 16)
                return final_height >= height and local_rpc(ns, "chain_getBlockHash", height) == block

            wait(f"finality node {i} agrees at {height}", matches, 80)
            observations.append(dict(peer=self.peer_ids[i], height=height, finalizedBlock=block))
        raw_proof = extrinsic_bytes(proof)
        return dict(
            height=height,
            block=block,
            parent=parent,
            certificateSha256=hashlib.sha256(raw_proof).hexdigest(),
            scaleCertificateBase64=base64.b64encode(raw_proof).decode("ascii"),
            verifier="OpenSSL pkeyutl ML-DSA-65 with Silt prepare and commit contexts",
            wrongPhaseRejected=True,
            alteredSignatureRejected=True,
            preparers=prepares,
            committers=commits,
            childCommitView=view,
            childIncludedCommitters=rewarded,
            independentFinalizedObservations=observations,
        )
