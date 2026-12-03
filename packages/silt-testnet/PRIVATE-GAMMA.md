# Use the GAMMA practice subnet

Start the persistent five-node Docker testnet and wait for the first NPoS block. The following commands run from the Silt project directory.

```sh
./silt-testnet-demo run
./silt-testnet-demo status
```

**Run** creates five separate practice accounts in the private observer’s Docker volume. Validator 1 funds the subnet owner from its earned SILT. The owner burns 1 SILT to register GAMMA and assigns the miner a dot product. The miner reads the assignment, submits the answer and earns its initial GAMMA. A holder backs a subnet validator with part of that earned GAMMA. The owner enables Yuma, the validator checks the finalized answer and submits its score, and the observer verifies the miner, validator, backer and owner rewards. The demonstration submits one grade. Later rounds follow the subnet’s activity settings.

A miner posts two asks and a trader posts two funded bids. A third account buys part of the best ask. The same account nominates a chain validator with 0.05 SILT. Its native chain reward and its share of the subnet validator’s GAMMA dividends are checked independently. The receipt records amounts in grains, with one billion grains per whole token.

Repeated runs return the original completed receipt. **Status** reads the live book and current balances at one finalized block. Keys and the transaction journal stay in Docker volumes. The public receipt is saved at `.runs/private-testnet/gamma.json`. The rehearsal assumes this is the new network’s first subnet and limits its registration burn to 1 SILT.

In the first private deployment, block 100 settled an eight-block window of 2 GAMMA. The miner received 0.82 GAMMA, the validator side received 0.82 before allocation among its participants, and the owner received 0.36. The alpha backer’s redeemable position increased by 0.668452354 GAMMA in that block. At block 105 the buyer received 0.01 GAMMA for 0.0011 SILT plus its normal transaction fee. The native nomination earned its first 0.019230769 SILT at block 114. [Finalized transaction and balance evidence](../../substrate/localnet/verified-sdk-v20-private-gamma.json)

## Fund your browser wallet

1. Connect Silt Wallet to the private observer and check the genesis hash shown by `./silt-testnet status`. Use **Receive** in the account you want to fund and copy its Silt receiving address.
2. In Terminal, send it 1 practice SILT. Substitute your copied address for the example placeholder.

```sh
./silt-testnet-demo fund YOUR_SILT_RECEIVING_ADDRESS
```

3. The paying validator covers the network fee. Open **Markets**, select **GAMMA**, and check the funded bids and asks. Each fill changes the remaining quantity in the book.

On the private testnet, the browser showed bids at 0.09 and 0.08 SILT per GAMMA and asks at 0.11 and 0.12. The wallet quantities matched the finalized book after the first purchase. [Wallet screenshot](../../substrate/localnet/full-wallet/private-gamma-market.png) · [Installed wallet verification](../../substrate/localnet/verified-private-v20-wallet-networks.json)

To specify an amount, append it after the address, such as `./silt-testnet-demo fund YOUR_SILT_RECEIVING_ADDRESS 0.5`. Every invocation of **fund** is a separate signed transfer. The command uses the Docker testnet genesis recorded on this machine.
