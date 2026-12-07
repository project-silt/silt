# Replay a private SCP checkpoint

Five logical validators voted on the hash of finalized block 102 from the private Silt v38 worker-payout rehearsal. That chain finalized block 102 using its existing consensus. A separate Go SCP instance used the hash as its candidate in slot 1, starting from its own empty history. The founder and v6 were offline. The five other validators externalized the same value. A fresh Node process verified their signatures after the Go process exited. [Original chain receipt](../verified-private-v38-worker-grade-handoff.json) · [Checkpoint rehearsal](verified-rehearsal.json)

Run the verifier with Node 26 with ML-DSA support from this directory.

```sh
node verify.mjs verified-trust.json verified-certificate.json
node controls.mjs verified-trust.json verified-certificate.json
```

The trust file supplies the session, seven ML-DSA-65 public keys, expected slot and locally expected value. The exporter wrote it before the slot ran. A real observer needs an independently authenticated source for the roster and network identity. Each signed envelope includes the private rehearsal’s network label, session, slot, sender, quorum set, phase and ballot. The verifier checks the original signed bytes, the pinned keys, the exact five-of-seven graph and five distinct matching externalizations. The fixture holds public keys and signatures only. The controls exercise a short quorum, duplicate signer, substitution, replay and altered messages. [Verifier](verify.mjs) · [Controls](controls.mjs)

To repeat with fresh ephemeral validator keys, run the following from the repository root. Go 1.27 or later needs the upstream modules from the prototype’s go.sum already cached. Set `GO` if the toolchain is outside PATH.

```sh
python3 substrate/localnet/scp_checkpoint/rehearse.py --output /tmp/silt-private-scp-checkpoint-new
```

The runner copies the Go module to a temporary directory and adds a test-only public envelope exporter there. It disables module downloads and runs the existing Go tests along with the exporter. All peer messages travel in memory. The Go process and the independent Node verifier run on the same host. Validator keys in this experiment expire with the process. Durable enrollment, signed changes of trust configuration, native block import and the transition from PoW remain separate integration work. [SCP prototype](../../../prototype/silt-scp/consensus/README.md)

The [peer transport rehearsal](peer_transport.py) serves the archived certificate across two private Silt peer gateways. Run it with `python3 -B substrate/localnet/scp_checkpoint/peer_transport.py --output /tmp/scp-peer-receipt.json` with the locally cached transport and Python images. The consensus trust file stays with the verifier. The test also checks that a valid TLS identity cannot make an insufficient set of votes pass verification. [Recorded result](verified-peer-transport.json)

The same runner now observes a single upstream Go SCP node with one ML-DSA identity and no external peers. In two eight-second windows, naming itself in its quorum or requiring zero additional peers yielded two verified nomination messages apiece. Neither reached EXTERNALIZE. The fixture records the phases it sees, including a final vote if a future engine produces one. [Singleton observation](verified-singleton.json) · [Test driver](singleton_test.go.fixture)
