import {
  linkSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { Chain, DEFAULTS, POS_DEFAULTS, V6_DEFAULTS, V7_DEFAULTS, V8_DEFAULTS, nativeSupply } from './chain.mjs';
import { NATIVE, balance, fields, need } from './common.mjs';
import { book, quoteBookFee } from './exchange.mjs';
import { transaction, wallet } from './keys.mjs';
import { LocalVoter } from './voter.mjs';
import { registrationTermsAtHeight } from './registration.mjs';
import { snapshotStake } from './stake.mjs';
import { heightSubsidy } from './emission.mjs';
import { formatUnits, parseUnits } from './units.mjs';
import { protocolContentHash, mineProgram, reviewArtifact } from './work.mjs';
import { enrollmentContext, enrollValidator, genesisConcentration } from './genesis.mjs';
import { acceptServiceOutput, authorizeDelivery, createDeliverySession, dotService, fulfillServiceOrder, getServiceOffer, runPaidService,
  serviceOrderId, verifyServiceResponse } from './services.mjs';

function display(value, asset = NATIVE, decimals = 9) {
  const [whole, fraction] = formatUnits(value, decimals).split('.');
  return BigInt(whole).toLocaleString('en-US') + (fraction ? '.' + fraction : '') + ' ' + asset;
}

function summary(chain) {
  const state = chain.state;
  const nativeDecimals = state.protocol >= 4 ? 9 : 6;
  const subnetDecimals = state.protocol >= 4 ? 9 : 0;
  console.log('Genesis hash  ' + chain.id);
  console.log('Final height  ' + state.height);
  console.log('Final hash    ' + chain.head);
  if (state.protocol >= 6) {
    console.log('PoW issuance  ' + display(state.launch.powIssued));
    console.log('PoS issuance  ' + display(state.launch.posIssued));
  } else {
    console.log('PoS issuance  ' + display(state.nativeMinted, NATIVE, nativeDecimals));
  }
  if (state.protocol >= 5) {
    const supply = nativeSupply(state);
    console.log('Lifetime issue ' + display(supply.lifetimeIssued) + ' including genesis');
    console.log('Total burned   ' + display(supply.totalBurned));
    console.log('Live SILT      ' + display(supply.existing) + ' including locked balances');
  }
  if (state.registration) console.log('Registrations ' + display(state.registration.burned, NATIVE, nativeDecimals) + ' burned');
  for (const [asset, supply] of Object.entries(state.supply).sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0)) {
    if (asset === NATIVE && state.protocol >= 5) continue;
    console.log('Supply        ' + display(supply, asset, asset === NATIVE ? nativeDecimals : subnetDecimals));
  }
}

// Publish a fully written file under a fresh name. linkSync refuses to replace
// an existing file, including if another writer creates it while we serialize.
function saveJournal(destination, journal) {
  const target = resolve(destination);
  const dir = mkdtempSync(join(dirname(target), '.silt-journal-'));
  try {
    const staging = join(dir, 'journal.json');
    writeFileSync(staging, JSON.stringify(journal, null, 2) + '\n');
    linkSync(staging, target);
  } finally {
    rmSync(dir, {recursive: true, force: true});
  }
  console.log('Saved journal ' + target);
}

function localReplicas(validators, voteDirectory, genesis, clock) {
  return validators.map((member, i) => {
    const dir = join(voteDirectory, String(i));
    mkdirSync(dir);
    return {address: member.address, chain: new Chain(genesis, clock),
      voter: new LocalVoter(member.privateKey, dir, clock, genesis.config.protocol)};
  }).sort((a, b) => a.address < b.address ? -1 : 1);
}

function signedActions(chain, actions, signed = []) {
  const nextNonce = new Map(signed.map(({body}) => [body.actor, body.nonce + 1]));
  return [...signed, ...actions.map(([signer, action, fee]) => {
    const nonce = nextNonce.get(signer.address) ?? chain.nonce(signer.address);
    nextNonce.set(signer.address, nonce + 1);
    return transaction(signer.privateKey, chain, nonce, action, fee);
  })];
}

function importOnReplicas(replicas, journal, envelope) {
  for (const replica of replicas) replica.chain.finalize(envelope);
  need(replicas.every(r => r.chain.head === replicas[0].chain.head), 'replicas disagree on block hash');
  journal.blocks.push(envelope);
}

function certify(replicas, txs, slot) {
  const block = replicas[0].chain.propose(txs, replicas.map(r => r.address), slot);
  return {block, signatures: replicas.map(r => r.voter.vote(r.chain, block))};
}

function demoV5(voteDirectory, destination) {
  const validators = Array.from({length: 4}, wallet);
  const owner = wallet(), worker = wallet(), buyer = wallet(), customer = wallet();
  const dualRole = validators[1];
  const reviewers = [dualRole, wallet(), wallet()];
  const units = text => String(parseUnits(text));
  const funding = (member, tokens) => ({owner: member.address, amount: units(tokens)});
  const genesis = {
    network: 'silt-local-demo',
    startTime: 1_700_000_000,
    config: {...POS_DEFAULTS, slotSeconds: 3, activation: 500_000_000, txFee: 1_000_000},
    allocations: [
      ...validators.map(member => funding(member, member === dualRole ? '201' : '200')), funding(owner, '500'),
      funding(worker, '5'), funding(buyer, '100'), ...reviewers.slice(1).map(member => funding(member, '1')),
    ],
  };
  const context = enrollmentContext(genesis);
  const hashContent = content => protocolContentHash(genesis.config.protocol, content);
  genesis.bonds = validators.map(member => enrollValidator(member.privateKey, context, units('100')));
  const journal = {genesis, blocks: []};
  let now = genesis.startTime;
  const replicas = localReplicas(validators, voteDirectory, genesis, () => now);
  const leader = replicas[0].chain;
  function finalize(actions, signed = []) {
    const slot = leader.height + 1;
    now = genesis.startTime + slot * genesis.config.slotSeconds;
    const txs = signedActions(leader, actions, signed);
    importOnReplicas(replicas, journal, certify(replicas, txs, slot));
  }

  console.log('Silt local demo | ML-DSA-65 accounts and validator votes | four local replicas | simulated slots');
  const concentration = genesisConcentration(genesis.bonds);
  console.log('Genesis   Four keys signed their self-bonds. ' + concentration.keysToHalt +
    ' keys can halt finality and ' + concentration.keysToCertify + ' can certify in this local model.');
  console.log('Three-second slots issue 0.25 SILT each in the first era. The demo opens registration at 0.5 SILT of issuance.');
  finalize([[buyer, {type: 'delegate', validator: validators[0].address, amount: units('20')}]]);
  console.log('Block 1   Buyer delegated 20 SILT. PoS issuance reached ' + display(leader.state.nativeMinted) + '.');
  finalize([]);
  console.log('Block 2   PoS issuance reached ' + display(leader.state.nativeMinted) + '. Registration is open.');

  const rules = 'Approve captions that expand the acronym and preserve the original units.';
  const brief = 'Edit the caption "GPU power: 60 W" to expand GPU.';
  const artifact = 'Graphics processing unit power: 60 W.';
  finalize([
    [owner, {type: 'registerSubnet', subnet: 'VEC', governance: 'fixed', maxBurn: units('100'), lotSize: '1000',
      policy: {kind: 'program', arity: 4, expression: ['add',
        ['mul', ['input', 0], ['input', 2]], ['mul', ['input', 1], ['input', 3]]]}}],
    [owner, {type: 'registerSubnet', subnet: 'EDIT', governance: 'owner', maxBurn: units('200'),
      admission: {kind: 'fee', asset: 'SILT', amount: units('0.01')},
      split: {miners: 5000, validators: 5000, owner: 0}, policy: {
      kind: 'review', rules, rulesHash: hashContent(rules),
      reviewers: reviewers.map(r => r.address), threshold: 2,
    }}],
    [worker, {type: 'registerMiner', subnet: 'EDIT', version: 1}],
    [owner, {type: 'openTask', subnet: 'VEC', worker: worker.address, deadline: 10, bounty: '0',
      spec: {inputs: [2, 3, 4, 5]}}],
    [owner, {type: 'openTask', subnet: 'EDIT', version: 1, worker: worker.address, deadline: 10, bounty: '0',
      spec: {briefHash: hashContent(brief)}}],
  ]);
  const nets = leader.state.subnets;
  console.log('Block 3   Registration burned ' + display(nets.VEC.registrationBurn) + ' for VEC and ' +
    display(nets.EDIT.registrationBurn) + ' for EDIT. VEC published a fixed arithmetic program.');
  console.log('Admission The worker paid the EDIT owner 0.01 SILT for a miner slot. VEC uses open admission.');
  const minerTx = mineProgram(leader, worker.privateKey, 'VEC');
  const editTask = leader.state.subnets.EDIT.active.task;
  finalize([[worker, {type: 'submitWork', subnet: 'EDIT', task: editTask, result: hashContent(artifact)}]], [minerTx]);
  console.log('Block 4   Chain checked 2 × 4 + 3 × 5 = 23. Worker earned ' + display(balance(leader.state, worker.address, 'VEC'), 'VEC') + '.');
  const ballots = reviewers.slice(0, 2).map(member => reviewArtifact(leader, member.privateKey, 'EDIT', {
    task: editTask, rules, brief, artifact, approve: true,
  }));
  const service = 'vector-dot';
  const nativeBeforeVote = balance(leader.state, dualRole.address, NATIVE);
  finalize([
    [worker, {type: 'order', asset: 'VEC', side: 'sell', quantity: units('0.1'), price: '3000'}],
    [worker, {type: 'publishService', subnet: 'VEC', service, terms: 'One dot product per input pair.',
      endpoint: 'local:vector-dot', unitPrice: '1000', deliveryBlocks: 8, sponsorFees: 2, settlement: 'buyerReceipt'}],
  ], ballots);
  const paid = leader.state;
  const minerPay = balance(paid, worker.address, 'EDIT');
  const reviewerPay = reviewers.slice(0, 2).map(r => balance(paid, r.address, 'EDIT'));
  console.log('Block 5   EDIT paid ' + display(minerPay, 'EDIT') + ' to the miner, ' + reviewerPay.map(v => display(v, 'EDIT')).join(' and ') +
    ' to the voting reviewers and ' + display(balance(paid, owner.address, 'EDIT'), 'EDIT') + ' to its owner.' +
    ' The approvals are scripted. Each service request costs 1,000 VEC grains (0.000001 VEC).');
  // This key's only native outflow in block 5 was its ballot's chain fee.
  const chainPay = balance(paid, dualRole.address, NATIVE) - nativeBeforeVote + BigInt(genesis.config.txFee);
  console.log('Roles     One operator earned ' + display(chainPay) + ' for certifying the block and ' +
    display(balance(paid, dualRole.address, 'EDIT'), 'EDIT') + ' for grading the work.');
  const before = balance(leader.state, worker.address, NATIVE);
  finalize([
    [buyer, {type: 'order', asset: 'VEC', side: 'buy', quantity: units('0.04'), price: '4000'}],
    [owner, {type: 'freezeSubnet', subnet: 'EDIT', version: 1}],
  ]);
  const state = leader.state;
  const market = book(state, 'VEC');
  console.log('Block 6   Buyer bid up to 4 SILT per VEC and received ' + display(balance(state, buyer.address, 'VEC'), 'VEC') +
    '. Seller received ' + display(balance(state, worker.address, NATIVE) - before) + ' at the resting price.');
  console.log('VEC book  ' + display(BigInt(market.asks[0].quantity), 'VEC') + ' offered at ' +
    market.asks[0].price + ' SILT grains per 1,000 VEC grains. The book has ' + market.bids.length + ' bids.');
  const offer = getServiceOffer(state, 'VEC', worker.address, service);
  const inputs = ['{"left":[2,3],"right":[4,5]}', '{"left":[-1,4],"right":[2,3]}'];
  const buyNonce = leader.nonce(customer.address);
  finalize([
    [buyer, {type: 'transfer', asset: 'VEC', to: customer.address, amount: units('0.04')}],
    [customer, {type: 'buyService', subnet: 'VEC', provider: worker.address, service,
      offerHash: offer.hash, requests: inputs.map(hashContent), sponsored: true}],
  ]);
  const orderId = serviceOrderId(leader.id, customer.address, buyNonce, offer.hash);
  console.log('Block 7   A customer holding zero SILT prepaid 2,000 VEC grains for two calls. The provider sponsored the chain fee.');
  const {outputs} = runPaidService(leader, worker.privateKey, orderId, inputs,
    {offerHash: offer.hash, handler: dotService});
  need(outputs[0] === '23' && outputs[1] === '10', 'buyer rejected numerical output');
  const acceptance = acceptServiceOutput(leader, customer.privateKey, orderId, inputs, outputs);
  const fulfillment = fulfillServiceOrder(leader, worker.privateKey, orderId, outputs, acceptance);
  finalize([], [fulfillment]);
  const session = createDeliverySession(leader, offer.hash, orderId, inputs, outputs);
  const delivered = session.receive(authorizeDelivery(customer.privateKey, leader.id, orderId, offer.hash, session.challenge));
  verifyServiceResponse(leader, customer.address, orderId, inputs, delivered);
  console.log('Block 8   Customer verified the returned values ' + delivered.join(' and ') +
    '. The receipt settled 0.000002 VEC to the provider.');

  const bidPrice = '2000'; // SILT grains per 1,000 VEC grains, or 2 SILT per whole VEC.
  finalize([[buyer, {type: 'order', asset: 'VEC', side: 'buy', quantity: units('0.003'), price: bidPrice}]]);
  const beforeTransfer = leader.state;
  const depth = book(beforeTransfer, 'VEC');
  const [bid] = depth.bids;
  need(bid.price === bidPrice && bid.quantity === units('0.003'), 'expected funded resting bid');
  need(balance(beforeTransfer, customer.address, NATIVE) === 0n &&
    balance(beforeTransfer, customer.address, 'VEC') === parseUnits('0.039998'), 'unexpected customer balances');
  console.log('Block 9   A buyer posted a funded bid for ' + display(BigInt(bid.quantity), 'VEC') +
    ' at 2 SILT per VEC. The customer holds 0.039998 VEC and zero SILT.');
  const quote = quoteBookFee(beforeTransfer, customer.address, 'VEC', bid.price);
  need(quote.tokensSold === units('0.0005') && quote.nativeChange === '0', 'unexpected fee trade quote');
  const fullTokenPrice = price => display(BigInt(price) * parseUnits('1') / BigInt(depth.lotSize));
  const lots = BigInt(quote.tokensSold) / BigInt(depth.lotSize);
  console.log('VEC/SILT  Best bid ' + fullTokenPrice(bid.price) + ' per VEC, best ask ' +
    fullTokenPrice(depth.asks[0].price) + ' per VEC. Fee sale fills ' + lots + ' lots at ' +
    bid.price + ' SILT grains per lot.');
  const fee = {asset: quote.asset, maxTokens: quote.tokensSold, minPrice: bid.price, maxChange: '0', validUntil: leader.height + 1};
  const sent = parseUnits('0.001');
  finalize([[customer, {type: 'transfer', asset: 'VEC', to: owner.address, amount: String(sent)}, fee]]);
  const end = leader.state;
  need(balance(end, owner.address, 'VEC') - balance(beforeTransfer, owner.address, 'VEC') === sent &&
    balance(end, buyer.address, 'VEC') - balance(beforeTransfer, buyer.address, 'VEC') === BigInt(quote.tokensSold) &&
    balance(end, customer.address, NATIVE) === 0n,
    'expected separate transfer and fee trade');
  console.log('Block 10  Customer transferred ' + display(sent, 'VEC') + ' and sold ' +
    display(BigInt(quote.tokensSold), 'VEC') + ' into the bid. The chain fee was ' + display(BigInt(end.config.txFee)) +
    ' and the customer received ' + display(balance(end, customer.address, NATIVE)) + ' in change.');
  summary(leader);
  if (destination !== undefined) saveJournal(destination, journal);
}

function demoLaunch(voteDirectory, destination, defaults, sameCadence) {
  const validators = Array.from({length: 3}, () => wallet(defaults.protocol));
  const [owner, buyer, third] = validators;
  const nominator = defaults.protocol === 9 ? wallet(9) : undefined;
  const units = text => String(parseUnits(text));
  const byHeight = defaults.protocol >= 7;
  const bootstrapAmount = parseUnits('10');
  const milestone = byHeight
    ? {activationHeight: Number(bootstrapAmount / heightSubsidy(1, defaults))}
    : {activation: Number(bootstrapAmount)};
  const genesis = {
    network: 'silt-launch-demo', startTime: 1_700_000_000,
    config: {...defaults, ...(sameCadence ? {posTargetSeconds: defaults.powTargetSeconds} : {}),
      ...milestone, minSelfBond: Number(parseUnits('1')),
      minReadyStake: Number(parseUnits('3')), minReadyValidators: 3, powMaturity: 2, powDifficulty: 8},
    allocations: [], bonds: [],
  };
  const journal = {genesis, blocks: []};
  let now = genesis.startTime;
  const replicas = localReplicas(validators, voteDirectory, genesis, () => now);
  const chain = replicas[0].chain;
  function mine(miner, actions = []) {
    now += genesis.config.powTargetSeconds;
    const envelope = chain.mine(miner.address, signedActions(chain, actions), chain.slotAt(now));
    importOnReplicas(replicas, journal, envelope);
  }
  function stakeBlock(actions = []) {
    now += genesis.config.posTargetSeconds ?? genesis.config.slotSeconds;
    importOnReplicas(replicas, journal, certify(replicas, signedActions(chain, actions), chain.slotAt(now)));
  }

  console.log('Silt launch demo | SHA-384 proof of work | ML-DSA-65 accounts | simulated clock');
  console.log('Timing    Mining targets one block every ' + genesis.config.powTargetSeconds +
    ' seconds on average. PoS schedules one block every ' + (genesis.config.posTargetSeconds ?? genesis.config.slotSeconds) +
    ' seconds. Timestamps use ' + genesis.config.slotSeconds + '-second ticks.');
  console.log('Genesis   Zero SILT and zero validators. This demo uses ' +
    (byHeight ? 'a handoff height of ' + milestone.activationHeight : 'a 10 SILT handoff threshold') + ' and low mining difficulty.');
  mine(owner);
  need(balance(chain.state, owner.address, NATIVE) === 0n, 'fresh coinbase should be immature');
  console.log('PoW       The first miner earned ' + display(chain.state.launch.powIssued) + ' in immature coinbase.');
  mine(buyer);
  mine(third);
  // Rotate mining rewards until each participant can fund its bond and fees.
  if (byHeight) {
    while (chain.height + 1 < milestone.activationHeight) mine(validators[chain.height % validators.length]);
  }
  const bond = {type: 'bond', amount: units('1')};
  const earlyBonds = [[owner, bond], [buyer, bond]];
  if (nominator) earlyBonds.push([owner, {type: 'transfer', asset: NATIVE, to: nominator.address, amount: units('0.201')}]);
  mine(owner, earlyBonds);
  const partial = chain.state;
  const reached = byHeight ? partial.height >= genesis.config.activationHeight : partial.nativeMinted >= BigInt(genesis.config.activation);
  need(reached && partial.launch.phase === 'pow', 'reaching the milestone alone must leave mining active');
  console.log('PoW       At ' + (byHeight ? 'height ' + partial.height : display(partial.nativeMinted)) +
    ', two miners have bonded matured SILT. Mining continues.');

  // Legacy v6 registrations require 70 SILT in the opening block.
  if (!byHeight) {
    while (chain.height < 36) mine(owner);
  }
  const lastMiningActions = [[third, bond]];
  if (nominator) lastMiningActions.push([nominator, {
    type: 'nominate', amount: units('0.2'), targets: [owner.address, third.address],
  }]);
  mine(owner, lastMiningActions);
  const lastPow = chain.state;
  if (nominator) {
    const backing = snapshotStake(lastPow).reduce((sum, validator) => sum + validator.power, 0n);
    console.log('Stake     Three candidates each locked 1 SILT. A holder nominated two of them with a total of 0.2 SILT. ' +
      'The three elected keys sign with ' + display(backing) + ' of backing.');
  }
  stakeBlock();
  const firstPos = chain.state;
  need(firstPos.launch.phase === 'pos' && firstPos.launch.powIssued === lastPow.launch.powIssued &&
    firstPos.launch.posIssued === firstPos.nativeMinted - lastPow.nativeMinted,
    'handoff must pay only the PoS allowance on the first certified block');
  console.log('Handoff   PoW block ' + lastPow.height + ' earned the final mining subsidy. Its child at height ' +
    firstPos.height + ' paid ' + display(firstPos.launch.posIssued) + ' to PoS and 0 SILT to mining.');

  const hasCooldown = defaults.protocol === 8;
  const subnets = defaults.protocol === 9 ? ['VEC', 'EDIT'] : hasCooldown ? ['VEC'] : ['VEC', 'EDIT', 'LAB'];
  const maxBurn = {6: units('40'), 7: '4', 8: units('1'), 9: units('2')}[defaults.protocol];
  const registrations = subnets.map(subnet => [defaults.protocol === 9 && subnet === 'EDIT' ? buyer : owner,
    {type: 'registerSubnet', subnet, policy: {kind: 'dot'},
    maxBurn}]);
  stakeBlock([...registrations, [owner, {type: 'openTask', subnet: 'VEC', worker: owner.address,
    deadline: chain.height + 4, bounty: '0', spec: {left: [2], right: [3]}}]]);
  const registered = chain.state;
  if (hasCooldown) {
    const next = registrationTermsAtHeight(registered, registered.height + 1);
    console.log('Subnets   VEC registered at height ' + registered.height + ' and burned ' +
      display(registered.subnets.VEC.registrationBurn) + '. The earliest next registration is height ' +
      next.nextEligibleHeight + ', quoted at ' + display(next.nextEligiblePrice) + '.');
  } else if (defaults.protocol === 9) {
    console.log('Subnets   VEC and EDIT registered in block ' + registered.height + ' and burned ' +
      display(registered.subnets.VEC.registrationBurn) + ' and ' + display(registered.subnets.EDIT.registrationBurn) +
      '. The next registration in the same block would cost ' +
      display(registrationTermsAtHeight(registered, registered.height).price) + '.');
  } else {
    const burns = subnets.map(subnet => formatUnits(registered.subnets[subnet].registrationBurn, byHeight ? 0 : 9));
    console.log('Subnets   ' + subnets.join(', ') + ' registered. Burns of ' + burns.join(' + ') +
      (byHeight ? ' grains totaled ' : ' SILT totaled ') + display(registered.registration.burned) +
      '. Each ticker starts its own issuance schedule.');
  }
  const task = registered.subnets.VEC.active.task;
  stakeBlock([
    [owner, {type: 'submitWork', subnet: 'VEC', task, result: '6'}],
    [owner, {type: 'order', asset: 'VEC', side: 'sell', quantity: units('0.01'), price: '2000'}],
    [buyer, {type: 'order', asset: 'VEC', side: 'buy', quantity: units('0.01'), price: '2000'}],
  ]);
  const settled = chain.state;
  need(balance(settled, buyer.address, 'VEC') === parseUnits('0.01'), 'expected trade to settle in the block');
  console.log('Trading   PoS block ' + chain.height + ' settled the work payout, both orders and their transaction fees. ' +
    'The buyer received 0.01 VEC at 2 SILT per VEC.');
  summary(chain);
  if (destination !== undefined) saveJournal(destination, journal);
}

function replay(path, pin) {
  const journal = JSON.parse(readFileSync(path, 'utf8'));
  fields(journal, ['genesis', 'blocks']);
  need(Array.isArray(journal.blocks), 'expected an array of blocks');
  const chain = new Chain(journal.genesis);
  if (pin !== undefined) need(chain.id === pin, 'trusted genesis hash mismatch');
  for (const [i, envelope] of journal.blocks.entries()) {
    try {
      chain.finalize(envelope);
    } catch (cause) {
      throw new Error('journal block ' + (i + 1) + ' failed verification (' + cause.message + ')');
    }
  }
  console.log(pin === undefined ? 'Verified journal from its supplied genesis.' : 'Verified journal from the pinned genesis.');
  summary(chain);
}

function main([mode, ...args]) {
  const launchConfigs = {demo: DEFAULTS, 'demo-v8': V8_DEFAULTS, 'demo-v7': V7_DEFAULTS, 'demo-v6': V6_DEFAULTS};
  const launchDemo = Object.hasOwn(launchConfigs, mode);
  const sameCadence = launchDemo && args[0] === '--same-cadence';
  if (sameCadence) args.shift();
  if ((launchDemo || mode === 'demo-v5') &&
      (args.length === 0 || (args.length === 2 && args[0] === '--save' && args[1]))) {
    const dir = mkdtempSync(join(tmpdir(), 'silt-demo-'));
    try {
      if (launchDemo) demoLaunch(dir, args[1], launchConfigs[mode], sameCadence);
      else demoV5(dir, args[1]);
    }
    finally { rmSync(dir, {recursive: true, force: true}); }
    return;
  }
  if (mode === 'replay' && (args.length === 1 || (args.length === 3 && args[1] === '--genesis'))) {
    replay(args[0], args[2]);
    return;
  }
  throw new Error('Usage: node src/cli.mjs demo|demo-v8|demo-v7|demo-v6 [--same-cadence] [--save NEW_FILE] | demo-v5 [--save NEW_FILE] | replay FILE [--genesis HASH]');
}

try { main(process.argv.slice(2)); }
catch (error) {
  console.error('Silt: ' + error.message);
  process.exitCode = 1;
}
