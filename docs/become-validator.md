# Become a validator candidate

A chain validator makes blocks and votes on finality. This page is the list of steps to put your account forward as one. You can do most of them now.

## Where things stand

Silt runs one validator today. More validators are added after a node update and a multi-validator test. Candidates must run that updated node, not the launch node, and we'll announce it here.

Until the set opens, a candidate waits and earns nothing. While you wait, you can nominate the current validator and earn rewards that way. An account is either a nominator or a validator, never both. When you ask to validate, your nominations stop (see step 6).

## What you need

- A synced node that you run yourself. [Run a node](launch.md) has the hardware, the ports and the release checks. Start it as a plain full node first. To validate, use the node update released for more validators, not the launch node. We'll announce it on this page.
- A Silt account (a `5…` address) with enough SILT for the bond and for fees.
- [siltcli 2.0](siltcli.md), set up with that account.

## The steps

Do them in this order. Steps 1 to 4 need no bond and work while your account is still nominating, so you can finish them ahead of time.

1. **Sync a node.** Follow [Run a node](launch.md) until the node has caught up with the chain. Don't start it with `--validator` yet.

2. **Make the seat key.** On the node's machine, stop the node and run:

   ```
   node-subtensor seat-key generate --seat-keystore-path <folder>
   ```

   It prints a `key_hash` and a `public` key. Copy both. The folder holds your key and must be owned by, and writable by, the user that runs the node. Never run two copies of a validator's key. If you keep an encrypted backup for disaster recovery, never start it while the original is running, and never restore it to a machine that has already signed. For now, recover with a new key, not the backup: if the host or the key folder is lost, make a new key on the new host and register it (steps 2 to 4). A backup's record of the rounds the key has voted in is out of date from the moment it is made, so a restored key can sign the same round twice, and signing twice gets the key banned. For the same reason, never restore a validator's machine from a snapshot (for example a droplet snapshot).

3. **Make the proof of possession.** On any computer with siltcli set up with your account, run:

   ```
   siltcli validator pop-command --key-hash <key hash from step 2>
   ```

   It prints a `node-subtensor seat-key sign-pop` command, wrapped over several lines. Join it into one line, add `--seat-keystore-path <folder>` to the end, and run it on the node's machine, the one that holds the key folder. It prints only a long `0x…` value. That is your proof. It doesn't print the public key; you need that from step 2 for the next step.

4. **Register the key.** Send the public key and the proof to the chain:

   ```
   siltcli validator set-keys --public-key <public key from step 2> --pop <proof from step 3>
   ```

   If you no longer have the public key from step 2, print it again on the node's machine with `node-subtensor seat-key inspect --key-hash <key hash from step 2> --seat-keystore-path <folder>`.

5. **Start the node as a validator.** Restart it with `--validator --seat-keystore-path <folder>` added to the start command from [Run a node](launch.md). The node only loads a seat key that is in the folder when it starts. A node started as a validator without a key doesn't make blocks or vote, and says so in its log. A node that has a key but isn't elected yet waits about a minute before it votes, and logs `local voting seats []`. That is normal.

6. **Bond at least 1,000 SILT, then validate.** When the set opens, bond enough SILT to reach 1,000 and ask to validate:

   ```
   siltcli stake bond --amount-silt <amount>
   siltcli validator validate --commission <percent>
   ```

   If you already have 1,000 SILT bonded, for example from nominating, you don't need to bond more. **Validating removes your nominations straight away**, though you still earn this era's reward from them, and siltcli doesn't warn you. Unbonding after you have validated takes 28 eras (see below). Your bond is held, not spent, and a chain validator's bond can be slashed. [How staking works](silt-consensus.md)

To see where you stand, run `siltcli validator list`. A candidate who isn't elected shows as waiting.

## To stop validating and unbond

While your account is a validator, unstaking below the 1,000 SILT minimum fails. Stop validating first:

1. Run `siltcli validator chill`.
2. Keep the node running until it's no longer elected, which happens from the next era. Stopping it earlier while it's still elected can get it reported offline.
3. Run `siltcli stake unstake`.
4. After 28 eras, run `siltcli stake withdraw`.

## Why wait to validate

Bonding and validating only matter once the set has room, and a waiting candidate earns nothing. Until then, you can keep earning by nominating the current validator. Once you call `validate`, unbonding takes 28 eras, even while you're waiting and earning nothing. So do steps 1 to 5 now and wait to validate until the set has room. When it does, you only bond (if you need to) and validate.

Until day 90 (block 2,592,000) the stewards set the number of seats. After that the chain sets it each era by a fixed rule ([how the set grows](silt-consensus.md#launch-one-chain-validator-first)). [Starting a new validator](silt-consensus.md#starting-a-new-validator) has the rules for a new node to catch up quickly.
