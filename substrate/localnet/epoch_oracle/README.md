# Subtensor epoch comparison

The driver exercises Silt’s working-tree Rust scorer against functions extracted from Subtensor commit `24e1fc7b12ea7ce9d390925dac602ba961997824`. It compiles the comparison in a temporary Cargo project. It uses the same fixed-point dependency as upstream, pinned to `d5f70362f2e05b5f33fb51cd7baa825323e4e6c5`. [Subtensor epoch implementation](https://github.com/RaoFoundation/subtensor/blob/24e1fc7b12ea7ce9d390925dac602ba961997824/pallets/subtensor/src/epoch/run_epoch.rs) · [Fixed-point library](https://github.com/encointer/substrate-fixed/tree/d5f70362f2e05b5f33fb51cd7baa825323e4e6c5)

With Python 3.9+, Cargo supporting Rust 2024, and the two checkouts at those commits, run from the Silt checkout:

```sh
python3 substrate/localnet/epoch_oracle/check.py \
  --subtensor ../subtensor --fixed ../substrate-fixed
```

The driver reads the pinned Git objects, so local edits in either reference checkout do not change the oracle. `--fixed` also accepts the checksum-verified GitHub source tarball for the listed commit. For offline runs with other Cargo dependencies cached, pass `--offline` and optionally `--typenum-crate path/to/substrate-typenum-1.17.0.crate`. The driver checks that crate’s SHA-256 against Subtensor’s lockfile. `CARGO_TARGET_DIR` can point to a reusable compilation cache.

The deterministic generator uses seed `17477331`. It compares 4,000 fixed-smoothing YC3 cases and 4,000 liquid-alpha cases on miner scores, validator dividends, stored bonds and consensus. Inputs include 1–15 participants, varying stake and activity, sparse or zero weights, multiple penalties and bond moving averages, prior-consensus selection, and liquid-alpha steepness. A further 4,000 cases compare Null’s winning validator, miner payouts, integer division of a funded dividend budget and the validator commission payable in whole grains. Across all three modes the oracle compares the published incentive, dividend, validator trust and combined emission in alpha grains. The Yuma check executes the pinned upstream normalization, stake fallback and I96F32 rounding on the same participant budget. A mismatch fails the process and identifies the case. The scorer receives already-masked rows; enrollment, permissions, custody and epoch scheduling have separate native runtime tests.

## Opposing burn and grading votes

The driver gives one validator's whole vote to a burn target. A second validator scores two miners approximately 4:1. It compares Silt's virtual burn target with a fifth, zero-stake Subtensor UID. Both implementations score the same weights. On Bittensor the later payout step withholds miner incentives for an eligible owner-associated hotkey and applies the configured burn or recycle policy. [Subtensor payout code](https://github.com/RaoFoundation/subtensor/blob/24e1fc7b12ea7ce9d390925dac602ba961997824/pallets/subtensor/src/coinbase/run_coinbase.rs#L819-L853)

With an 820,000,000-grain miner budget, no bond history, zero smoothing, full clipping penalty and the default `kappa = 32767`, the miner budgets match grain for grain.

| Burner's active stake | First miner | Second miner | Burn target |
| ---: | ---: | ---: | ---: |
| 40% | 655,997,998 | 164,002,002 | 0 |
| 50% | 327,998,999 | 82,001,000 | 410,000,001 |
| 60% | 0 | 0 | 820,000,000 |

The tie is sensitive to the encoded threshold. With 500,007 of 1,000,000 stake units backing the burner, the grader still clears the default threshold. At 500,008, both miner scores drop to zero. Changing `kappa` to 32768 makes both disjoint rows miss consensus at equal stake. A separate dividend check gives the burner a prior bond on the first miner and sets bond smoothing to 90%. Its 40% burn vote still burns zero, yet it earns 531,889,917 of 820,000,000 validator grains from that prior bond. [Bittensor κ documentation](https://www.bittensor.com/docs/hyperparameters/kappa) · [Subtensor dividend calculation](https://github.com/RaoFoundation/subtensor/blob/24e1fc7b12ea7ce9d390925dac602ba961997824/pallets/subtensor/src/epoch/run_epoch.rs#L1033-L1083)
