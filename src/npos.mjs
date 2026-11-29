// Sequential Phragmén with deterministic fixed-point loads. A winning seat
// adds one unit of load, spread among its backers in proportion to their stake.
// Use integer grains throughout. The scale exceeds the maximum SILT supply.
const LOAD_UNIT = (1n << 128n) - 1n;
export const MAX_NOMINEES = 16;
export const MAX_COMMITTEE = 64;

function compareAddress(a, b) {
  return a < b ? -1 : a > b ? 1 : 0;
}

function stakedShares({budget, load, edges}) {
  // sp-npos-elections 45.0.0 drops edges that round to zero *before*
  // normalizing the other edges. A small ballot can have no exposure at all.
  const shares = edges.map(({validator, added}) => ({validator, amount: budget * added / load}))
    .filter(share => share.amount > 0n);
  if (!shares.length) return shares;
  const residue = budget - shares.reduce((sum, share) => sum + share.amount, 0n);
  if (residue === 0n) return shares;
  // sp-arithmetic 29's unsigned upward normalization visits the smallest
  // position until it reaches the average, then advances in stable target order.
  shares.sort((a, b) => a.amount === b.amount ? compareAddress(a.validator, b.validator)
    : a.amount < b.amount ? -1 : 1);
  const count = BigInt(shares.length);
  const threshold = budget / count;
  let index = 0;
  function bump(value) {
    shares[index].amount += value;
    if (shares[index].amount >= threshold) index = (index + 1) % shares.length;
  }
  const quotient = residue / count;
  if (quotient > 0n) for (let i = 0; i < shares.length; i++) bump(quotient);
  for (let i = 0; i < Number(residue % count); i++) bump(1n);
  // The pinned Rust adapter then round-trips via Perquintill (10^18).
  // A floored ratio loses <1 unit, normalization adds <16 units to any
  // ratio. Even on 21e15 grains the error is <16*21e15/1e18 < 0.5 grain.
  // The SDK's nearest-grain conversion thus recovers these exact integers.
  return shares;
}

// Each row is a separately locked amount. A nominator who approves sixteen
// candidates still has only one budget to distribute across the winners.
export function electCommittee(state) {
  const {validators, nominations} = state.stake;
  const candidates = new Map(Object.keys(validators).sort().map(validator =>
    [validator, {validator, voters: [], approval: 0n}]));
  const voters = [];
  function addBallot(owner, budget, targets) {
    const voter = {owner, budget, load: 0n, edges: []};
    for (const target of targets) {
      const candidate = candidates.get(target);
      if (!candidate) continue; // Nominations survive retirement and can be edited.
      candidate.approval += budget;
      candidate.voters.push(voter);
    }
    voters.push(voter);
  }
  for (const [validator, positions] of Object.entries(validators)) {
    for (const [owner, budget] of Object.entries(positions)) addBallot(owner, budget, [validator]);
  }
  for (const [owner, {amount, targets}] of Object.entries(nominations)) addBallot(owner, amount, targets);

  const winners = new Map();
  while (winners.size < state.config.maxActiveValidators && candidates.size > 0) {
    let best, bestScore;
    for (const candidate of candidates.values()) {
      // The SDK floors each voter's increment separately and saturates at u128::MAX.
      const {approval} = candidate;
      const rawScore = candidate.voters.reduce((sum, voter) => sum + voter.budget * voter.load / approval,
        LOAD_UNIT / approval);
      const score = rawScore < LOAD_UNIT ? rawScore : LOAD_UNIT;
      // Map iteration is in lexical address order, including after deletions.
      if (!best || score < bestScore) {
        best = candidate;
        bestScore = score;
      }
    }
    for (const voter of best.voters) {
      const added = bestScore - voter.load;
      if (added > 0n) voter.edges.push({validator: best.validator, added});
      voter.load = bestScore;
    }
    candidates.delete(best.validator);
    winners.set(best.validator, new Map());
  }

  for (const voter of voters) {
    for (const {validator, amount} of stakedShares(voter)) {
      const positions = winners.get(validator);
      positions.set(voter.owner, (positions.get(voter.owner) ?? 0n) + amount);
    }
  }
  return [...winners.keys()].sort().map(validator => {
    const positions = [...winners.get(validator)].sort(([a], [b]) => compareAddress(a, b))
      .map(([owner, amount]) => ({owner, amount}));
    const power = positions.reduce((sum, position) => sum + position.amount, 0n);
    return {validator, positions, power};
  });
}
