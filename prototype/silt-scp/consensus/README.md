# Private SCP slot runner

The default slot mode accepts 32-byte reward-block commitments from the SILT rehearsal. The private handoff peer is documented below. It uses Bob Glickstein’s standalone Go implementation of SCP, pinned to commit `bd9cd44cb8d3`. Each of seven nodes runs the upstream nomination and ballot implementation with separate protocol state and a fresh ML-DSA-65 signing key. Their transport is in memory. Each node requires itself and any four of its six peers for a quorum slice. [Upstream implementation](https://github.com/bobg/scp/tree/bd9cd44cb8d3088a4c1cf79b8a3483f0a441db63)

With Go 1.27 or later, run these commands from this directory:

```sh
go test ./...
go build -o /tmp/silt-scp-slots .
```

The process reads one JSON request and writes one JSON receipt per line. The first request has height 1 and a parent of 64 zeroes. Each subsequent height extends the previous externalized value. Offline names disconnect the specified logical peers for that attempt. Use `founder` or `v1` through `v6`. A stalled attempt leaves the slot pending for retry with the same commitment. A returning node replays signed prior externalizations and catches up before nominating. The optional `-slot-timeout` bounds observation time. The receipt distinguishes each emitted phase and counts ML-DSA-65 verifications at receiving peers, including replay.

The default is one common candidate commitment. For competing proposals, `nominations` maps peer names to alternate initial commitments. Each peer's `admissible` list contains the commitments its own application approved, defaulting to the single `value`. The caller computes these verdicts from its receipt policy. For example, a censor can nominate only a payout excluding one signer and six other peers can accept only the payout including that signer. The runner immediately broadcasts the divergent nominee's signed proposal to model attempted omission, even if it would usually wait for nomination priority. Each receiving peer checks the envelope signature and every proposed or balloted value against its own list. Recipients discard an inadmissible envelope whole. Reports include signed nomination values and local rejection counts.

The result records the value that peers actually externalized. With this fixed trust configuration, five matching signed externalizations suffice even if a censor refuses to finalize. At the observation deadline a smaller set is reported as stalled. Retrying a pending slot preserves its nominated values and admissibility rules. When catching up, a peer that persistently considers an already finalized value inadmissible returns an error.

The runner exercises the real nomination, prepare, confirm and externalize message transitions and tests outage, dissent, recovery and envelope authentication. Each envelope binds the test network, a fresh session ID, slot, sender, quorum set, phase and full topic. A receiver verifies using its locally registered sender key. The JSON envelope encoding belongs to this prototype. These experiments use in-memory transport and fixed trust settings. A production integration would also need durable restart, independently computed application verdicts on real hosts, WAN testing and protocol review.

## Private handoff peer

The `-handoff-config` mode runs one signer per process. The initial anchor pins the private genesis hash, terminal PoW block hash, fixed authority roster and threshold. The SCP slot number is the chain height. At height 400,001 the caller supplies the exact terminal parent hash and the candidate's SCALE header hash. Before sending a start command, the application must check the candidate block and its parent against its own chain state. The validator can subsequently execute a sibling against the same parent and approve its header. The signer considers up to 16 locally approved candidates and runs SCP nomination and ballot rules over that set.

Create a seed with `-handoff-new-seed SEED_FILE`. This creates a mode-0600 file and prints the base64 public key. Provision the following anchor independently to every signer and verifier.

```
{"genesis":"<32-byte lowercase hex>","terminal":"<32-byte lowercase hex>","threshold":1,"publicKeys":{"founder":"<base64 ML-DSA-65 public key>"}}
```

Start each process with `-handoff-config ANCHOR.json -handoff-id ID -handoff-seed SEED_FILE -handoff-state STATE_FILE`. The signer locks its state, records the SCP phase, ballots, peer statements, timer state and its exact outgoing signature, then publishes. Restart resumes that slot. An older pending journal retains its original single-value restriction until the slot closes.

Supply `-handoff-witness-dir DIRECTORY` on a separately restored volume for rollback recovery. Each save updates the full witness first, then the primary journal using atomic rename and fsync. On startup a newer intact witness restores an older primary. A missing initialized witness or conflicting copies fail closed. The default puts both files in the same directory. Simultaneous rollback of both copies or duplication of the seed requires an independently trusted recovery process.

For unattended starts, pin the initial witness identity from the provisioned journal in read-only operator configuration. Pass `-handoff-existing-witness ID` and the path to the authoritative witness volume on each boot. A replacement can use a fresh primary directory. The old process must have released its exclusive witness lock. The signer stops if that volume or its pinned identity differs. The private failover test interrupts a real pending slot and resumes its original vote on another local host. [Signer failover receipt](../../../substrate/localnet/scp_handoff/verified-private-signer-failover.json)

Submit one JSON object per line on stdin. The peer emits JSON events on stdout.

- `{"op":"start","height":400001,"parent":"…","value":"…","header":"…"}` starts or resumes the slot. Supply the SCALE header in base64.
- After local SDK execution, send the same fields with `"op":"approve"` to admit a sibling. The control channel belongs to the local block verifier. Remote peer statements cannot approve new candidates.
- Send each outbound `envelope` to the other configured peers through their authenticated gateways as `{"op":"deliver","envelope":{"statement":"…","signature":"…"}}`. The envelope contains base64 signed statement bytes and a base64 signature. A singleton verifies and loops back its own actual statements locally.
- Assemble the unique signed externalizations for the same height and value as `{"op":"advance","certificate":{"slot":400001,"value":"…","envelopes":[…]}}`. Each signer checks the certificate before saving its new head. Its next slot must name that head as parent.

The session commits to the genesis, terminal block, threshold and ordered public keys. Each signed statement includes that session, the fixed private-handoff network name, actual slot, sender, expected quorum, phase and topic. This mode uses a flat threshold configuration. Any two three-of-four certificates share at least two signers. Safety therefore requires at most one equivocating signer, and progress requires three available signers. A one-of-one founder has sole finality authority and a single outage stops progress. The optional scheduled transition below authenticates one change in advance. The private relay rehearsal ran one signing process and seed per Linux network namespace, routed live ballots over mutual ML-DSA-65 TLS and checked consecutive certificates. [Ballot mesh](../../../substrate/localnet/scp_handoff/ballot_mesh.py)

The contained [SCP source](third_party/bobg-scp) is the root Go package and tests from upstream commit `bd9cd44cb8d3088a4c1cf79b8a3483f0a441db63` under its MIT license. In `quorum.go`, a zero-peer singleton evaluates and narrows its quorum predicate on its own emitted statement. In `slot.go`, that singleton processes authenticated local ballots through all phases and obtains prepare candidates from its own published ballots. In `cmd.go`, a canceled slot wakes its command reader using the same condition-variable mutex. The private peer uses these corrections in a normal Go build. The multi-peer engine keeps its upstream quorum search.

### Scheduled successor

The opt-in `successor` entry contains `startHeight`, `threshold` and `publicKeys`. A roster may contain its own successor, up to 16 scheduled changes at strictly increasing heights starting at 400,002 or later. Every generation signs in a domain bound to the complete plan. The signer and wallet check the departing certificate at every change. `-handoff-commitment ANCHOR.json` prints the genesis-independent roster or schedule commitment and the separate session bound to this genesis and terminal. A static anchor still uses its original signature session.

A scheduled `start` also requires `header`, the base64 SCALE header bytes of the local candidate. Each signer checks their BLAKE2b-256 hash, actual parent hash, canonical block number, state/extrinsics root lengths and digest encoding. A joining signer begins at the terminal checkpoint. It must receive every preceding signed header in sequence with `{"op":"observe","header":"…","certificate":{…}}`; it validates the generation active at that height, the threshold, header and parent, and saves the certified result. The new generation can sign once the verified head is the predecessor. A signer advances its own active slot after verifying a quorum certificate for a locally approved header. The SDK importer accepts a repeated matching certificate. With `collectCertificate: true` at slot start, each signer collects and verifies peer externalizations, stores its exact quorum certificate before emitting it, and restores the same bytes after interruption. The last advanced certificate remains available at restart.

A private rehearsal finalized the private FRAME economic fixture’s graded payout header at 400,001 under a single founding key. Three authorities from a separate four-key roster then finalized the following transfer header 400,002, each running in its own Linux network namespace with authenticated gateways. The refusal controls include an old signer after rotation, a successor before activation, an incomplete old certificate and a swapped old header. [Transition and actual signatures](../../../substrate/localnet/scp_handoff/verified-scheduled-transition.json) · [Rehearsal](../../../substrate/localnet/scp_handoff/scheduled_transition.py)
