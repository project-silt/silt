# How Silt works

Silt is a universal incentive layer for any kind of task. Participants share one blockchain, and each subnet defines the work it wants to reward. A subnet can pay for a correct calculation, a human review, or a documented attempt to reproduce a research result. It pays contributors in its own token, called **alpha**.

**SILT** is the native currency. It pays for securing the shared chain and serves as the currency in which every alpha token is traded. For example, a chain validator can earn SILT for confirming a block that contains a researcher's submission. The researcher can earn the research subnet's alpha if the submission meets its rules. These payments come from separate issuance schedules.

## What is public, and what stays private?

Anyone running a node can check transfers, balances and open orders on the public ledger. Your wallet signs a transaction to authorize it, and an elected chain validator signs to confirm a block. Either signature can be checked publicly while its private key stays with its owner. The recommended wallet and the chain's validator keys use ML-DSA-65.

Encryption protects the wallet file on your device and can protect the connection you use to reach a node. Ordinary public peer discovery uses classical cryptography. Operators can also set up a private peer connection with post-quantum authentication. [Wallet guide](browser-wallet.md) · [Node and wallet connections](../packages/silt-testnet/TRANSPORT-SECURITY.md)

## Who earns which token?

| Activity | How the reward is earned | Currency |
| --- | --- | --- |
| Mine during launch | Find a valid proof of work for a block on the accepted chain | SILT |
| Validate the chain or nominate a validator | The elected validator signs and its signature is included in the rewarded proof. Its backers share in the reward. | SILT |
| Complete or grade subnet work | Meet the subnet's admission and scoring rules | That subnet's alpha |
| Back a subnet validator | Stake that subnet's alpha and earn a share of the validator's dividends after commission | That subnet's alpha |

A chain validator confirms the shared history. A subnet validator grades work under one subnet's rules. An operator can do either job or both. [Subnet participation](subnet-guide.md)

## The supply of SILT

SILT starts at zero. Accepted mining blocks distribute the first coins. Holders can bond the SILT they earn, and eligible candidates can enter the first validator election. After the handoff, elected validators and their nominators earn SILT for securing the same chain. The subsidy starts at 0.25 SILT per block, halves every 42 million produced blocks, and has a lifetime ceiling of 21 million SILT. Registering a subnet burns SILT permanently. [SILT tokenomics and handoff requirements](tokenomics.md) · [Nodes and mainnet launch](launch.md)

## How alpha is traded

The **Alpha Market** is one exchange built into the chain. Each subnet token has its own trading pair against SILT and its own order book. On GAMMA/SILT, a bid commits SILT to buy GAMMA and an ask commits GAMMA for sale. On VEC/SILT the orders are for VEC. Buyers and sellers choose their price and quantity. A large bid on GAMMA/SILT adds no depth to VEC/SILT.

Holding alpha gives a participant several choices. They can trade into a funded bid, back a validator of the subnet, or buy a service priced in that alpha. A holder with no SILT can authorize the chain to sell enough alpha to pay a transaction fee if eligible bids cover it. [Trading and fees in the Alpha Market](alpha-markets.md)

## Project background

Silt takes inspiration from Bittensor's model of subnets that reward different kinds of work. The litepaper explains the choice of order books, open mining and stake-based chain security. [Silt litepaper](../OVERVIEW.md)
