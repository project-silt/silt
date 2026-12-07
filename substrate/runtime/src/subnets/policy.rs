//! Bounded, public task checkers. A stack program encodes an expression in postfix order.
use super::*;

pub type Reviewers = BoundedVec<Account, ConstU32<31>>;
pub type Digest48 = BoundedVec<u8, ConstU32<48>>;
pub type RulesText = BoundedVec<u8, ConstU32<8192>>;

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum Instruction {
    Input(u8),
    Constant(i64),
    Add,
    Subtract,
    Multiply,
    Min,
    Max,
    Equal,
    LessThan,
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum Policy {
    Dot,
    Program {
        arity: u8,
        code: BoundedVec<Instruction, ConstU32<127>>,
    },
    Review {
        rules: RulesText,
        reviewers: Reviewers,
        threshold: u8,
    },
    Epoch {
        config: crate::epochs::Config,
    },
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum Assignment {
    Dot {
        left: BoundedVec<i32, ConstU32<64>>,
        right: BoundedVec<i32, ConstU32<64>>,
    },
    Program {
        inputs: BoundedVec<i64, ConstU32<32>>,
    },
    Review {
        brief: Digest48,
    },
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum Output {
    Integer(i128),
    Artifact(Digest48),
}

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub struct Split {
    pub miner: u16,
    pub reviewers: u16,
    pub owner: u16,
}

impl Policy {
    pub(super) fn voters(&self) -> &[Account] {
        match self {
            Self::Review { reviewers, .. } => reviewers,
            _ => &[],
        }
    }

    pub(super) fn validate(&self, split: Split) -> Result<(), String> {
        if u32::from(split.miner) + u32::from(split.reviewers) + u32::from(split.owner) != 10_000 {
            return Err("role shares must total 10000 basis points".into());
        }
        if split.reviewers > 0 && !matches!(self, Self::Review { .. } | Self::Epoch { .. }) {
            return Err("objective checkers cannot allocate reviewer rewards".into());
        }
        match self {
            Self::Dot => Ok(()),
            Self::Epoch { config } => config.validate(),
            Self::Review {
                rules,
                reviewers,
                threshold,
            } => {
                let text =
                    core::str::from_utf8(rules).map_err(|_| "review policy must be UTF-8")?;
                let distinct: alloc::collections::BTreeSet<_> = reviewers.iter().collect();
                let quorum = usize::from(*threshold);
                if text.trim().is_empty()
                    || distinct.len() != reviewers.len()
                    || quorum * 2 <= reviewers.len()
                    || quorum > reviewers.len()
                {
                    return Err("review policy requires public rules and a reachable majority of distinct reviewers".into());
                }
                Ok(())
            }
            Self::Program { arity, code } => {
                if !(1..=32).contains(arity) {
                    return Err("invalid program arity".into());
                }
                let mut depths = Vec::<u8>::new();
                for op in code.iter() {
                    match op {
                        Instruction::Input(i) if i >= arity => {
                            return Err("input outside program arity".into())
                        }
                        Instruction::Input(_) | Instruction::Constant(_) => depths.push(1),
                        _ => {
                            let right = depths.pop().ok_or("program operand missing")?;
                            let left = depths.pop().ok_or("program operand missing")?;
                            let depth = left.max(right) + 1;
                            if depth > 12 {
                                return Err("program exceeds expression depth".into());
                            }
                            depths.push(depth);
                        }
                    }
                }
                if depths.len() != 1 {
                    return Err("program must produce one result".into());
                }
                Ok(())
            }
        }
    }

    /// Returns the expected objective result. Reviewers assess artifact bytes off chain.
    pub(super) fn expected(&self, work: &Assignment) -> Result<Option<i128>, String> {
        match (self, work) {
            (Self::Dot, Assignment::Dot { left, right }) => {
                if left.is_empty()
                    || left.len() != right.len()
                    || left
                        .iter()
                        .chain(right.iter())
                        .any(|x| x.unsigned_abs() > 1_000_000)
                {
                    return Err("invalid dot-product vectors".into());
                }
                Ok(Some(
                    left.iter()
                        .zip(right.iter())
                        .map(|(l, r)| i128::from(*l) * i128::from(*r))
                        .sum(),
                ))
            }
            (Self::Program { arity, code }, Assignment::Program { inputs })
                if usize::from(*arity) == inputs.len() =>
            {
                let mut stack = Vec::new();
                for op in code.iter() {
                    let value = match op {
                        Instruction::Input(i) => {
                            i128::from(*inputs.get(usize::from(*i)).ok_or("missing input")?)
                        }
                        Instruction::Constant(value) => i128::from(*value),
                        binary => {
                            let b = stack.pop().ok_or("missing right operand")?;
                            let a: i128 = stack.pop().ok_or("missing left operand")?;
                            match binary {
                                Instruction::Add => a.checked_add(b),
                                Instruction::Subtract => a.checked_sub(b),
                                Instruction::Multiply => a.checked_mul(b),
                                Instruction::Min => Some(a.min(b)),
                                Instruction::Max => Some(a.max(b)),
                                Instruction::Equal => Some(i128::from(a == b)),
                                Instruction::LessThan => Some(i128::from(a < b)),
                                _ => unreachable!("binary operator"),
                            }
                            .ok_or("signed checker arithmetic overflow")?
                        }
                    };
                    stack.push(value);
                }
                if stack.len() != 1 {
                    return Err("invalid program output count".into());
                }
                Ok(stack.pop())
            }
            (Self::Review { .. }, Assignment::Review { brief }) if brief.len() == 48 => Ok(None),
            _ => Err("assignment differs from registered policy".into()),
        }
    }
}

// D'Hondt allocations start at each role's lower quota. At most two grains
// remain. Tie order matches the reference role names (miners, owner, validators).
pub(super) fn entitlements(split: Split, pot: u64) -> [u64; 3] {
    let weights = [split.miner, split.owner, split.reviewers].map(u128::from);
    let mut paid = weights.map(|w| (w * u128::from(pot) / 10_000) as u64);
    let remaining = pot - paid.iter().sum::<u64>();
    for _ in 0..remaining {
        let mut best = 0;
        for i in 1..3 {
            if weights[i] * (u128::from(paid[best]) + 1) > weights[best] * (u128::from(paid[i]) + 1)
            {
                best = i;
            }
        }
        paid[best] += 1;
    }
    paid
}
