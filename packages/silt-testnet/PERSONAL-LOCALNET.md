# Mine your first local SILT on private v42

From the Silt checkout, start Docker and run the following commands. The first `up` builds the private v42 operator image if needed, starts a chain at block zero and prints the genesis hash and the HTTPS endpoint. The Docker launcher is available from a checkout. [Set up the terminal commands](../../substrate/clients/SILTCLI.md#use-the-personal-docker-localnet-from-any-directory)

```sh
./siltcli localnet up
./siltcli localnet wallet create
./siltcli localnet status
```

The node runs in a network namespace with only loopback. A separate gateway publishes a port on the host's `127.0.0.1`. The CLI pins the gateway's ML-DSA-65 certificate, negotiates TLS 1.3 with X25519MLKEM768 and checks the saved chain genesis. Wallet spending uses its own ML-DSA key. The launcher supplies the RPC client and its pin automatically.

The default home is `~/.silt/localnet-v42`, and the default host port is 9944. Older practice chains and wallets are stored in their original directories. To run alongside an older node that still uses 9944, set `SILT_LOCALNET_PORT=9945` before the first `up`. To create another independent chain, also set `SILT_LOCALNET_HOME` to a new private directory. Each home retains its port, image, genesis and certificate across restarts.

## Mine and read the wallet

```sh
./siltcli localnet mine --until 8
./siltcli localnet wallet balance
./siltcli localnet status
```

`--until` selects an absolute height. A sole miner on a fresh chain earns 0.25 SILT per block. With one-block maturity, the first eight rewards leave 1.75 SILT spendable and 0.25 SILT maturing. To pay another Silt wallet that you control, pass its address with `mine --to ADDRESS --until HEIGHT`.

The private browser wallet profile is `browser-wallet.json` in the selected home. It contains the endpoint, genesis and public certificate. Import it under the extension's private network settings. The CLI uses the same certificate for its own requests. For an independently installed native CLI, the public certificate is `rpc-identity/rpc.crt`. [Wallet transport](../../substrate/localnet/private_launcher_tls.py)

## Pause, stop and resume

```sh
./siltcli localnet pause
./siltcli localnet stop
./siltcli localnet up
```

`pause` leaves RPC available and stops mining. `stop` stops both gateways and the node. `up` resumes the saved mode. Stop the localnet before backing up the entire directory. Keep the wallets, founding signer seed, RPC identity and database private. Restore the same certificate and genesis when resuming.

## Consensus on this chain

Private v42 commits a personal ML-DSA founding quorum at genesis. Its PoW phase extends through block 400000 and SCP begins at 400001. The personal launcher starts the PoW node and exposes the wallet RPC. The four-operator handoff and restart rehearsal runs the SCP signers at the boundary. Earlier personal networks used a short mining phase, a funded election and NPoS nomination. [Private SCP operator rehearsal](../../substrate/localnet/scp_handoff/README.md) · [Historical NPoS walkthrough](../../substrate/clients/MINE-AND-STAKE.md)

To retest the launcher on an empty temporary home, run the following from the checkout. The harness checks the host's published TLS port, negative handshakes, wallet reads and the mined block hash across a restart. It uses Docker and a host OpenSSL with ML-DSA-65 and X25519MLKEM768 support.

```sh
python3 substrate/localnet/personal_v42_rehearsal.py --default-port --output /tmp/personal-v42-result.json
```
