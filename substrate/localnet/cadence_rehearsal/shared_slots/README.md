# Shared three-second slots on a disposable v32 localnet

This fixture builds a separate node and runtime from the frozen Silt v32 source at
`dbc82bf772be457c03fff4f71c951f03e8936d11`. Its runtime hash and genesis differ
from the stock v32 candidate. Launch all participants from the trial image and
create a fresh spec using its bundled Wasm.

## What the clock controls

Once staking starts, validators use the same three-second intervals counted from
the Unix epoch. A proposer puts the current slot number in the header. The host
checks that each slot advances, and the runtime independently checks the same
rule, starting from the timestamp on the last mined block. The first NPoS
proposal for a height still belongs to the validator selected by height. A
quorum can authorize the next validator to take over that same height.

A validator preparing a fresh candidate checks its clock even after a change
of proposer. If a quorum already prepared a block, the next proposer can
recover that exact block with its original slot. A prepared block can therefore
finish later than its stamped interval. Certified history can be imported
without comparing any block with the downloading node's clock.

An unused slot has no block, transaction or reward. The reward is still issued
once per block height. Clocks schedule when proposals are eligible. Signature
collection, peer latency and recovery determine when finality is observed.
The experiment uses v32's existing timeout and quorum rules.

## Reproduce

The build expects the v32 operator image, the pinned SDK toolchain image and
Cargo dependency caches on the local Docker host. The Git checkout must contain
the frozen source commit. Set `SILT_SOURCE_REPO` to its path when the fixture
is run from a different checkout. If the toolchain tag needs
to be populated, build the `toolchain` target of
`packages/silt-testnet/docker/SDK.Dockerfile` and tag it
`silt-sdk-toolchain:snapshot-20261123`.

```sh
./substrate/localnet/cadence_rehearsal/shared_slots/build.sh
```

The build runs four timing tests and produces `silt-sdk:shared-slots-v32`. It
adds an experimental node and Wasm to the existing operator image. The
signing journals, authenticated view changes and delayed payout for a
parent's signatures use the ordinary v32 code.

RPC clients can observe the slot using `chain_getHeader`. The staking digest
begins with `0x06534c545320`, followed by the little-endian eight-byte slot.
A certificate records the selected view. A slot-number jump measures skipped
opportunities. Separately timestamp RPC observations if measuring finality
latency or the interval between visible confirmations.
