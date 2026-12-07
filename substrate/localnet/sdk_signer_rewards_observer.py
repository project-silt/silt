"""Read one finalized payout and its parent commit evidence from a local archive node."""
import hashlib
import json
import sys

from sdk_wallet import Chain, extrinsic_bytes, require
from silt_cli_status import Scale, certified_phases, consensus
from silt_nominations import elected_exposures
from silt_rewards import RECENT_KEY, receipt_fees


def commit_signers(inherent):
    # Read the canonical child body. A peer's separately stored justification can carry a
    # different valid subset of votes for the same parent and does not determine rewards.
    raw = extrinsic_bytes(inherent)
    data = Scale('0x' + raw.hex())
    length = data.length(1024 * 1024)
    require(length == len(raw) - data.offset and bytes(data.take(3)) == bytes([5, 2, 2]),
            'expected a bare v5 SiltTransactions::begin_pos inherent')
    view = data.number(8)
    signers = []
    for _ in range(data.length(64)):
        require(data.length(1952) == 1952, 'unexpected ML-DSA public key length')
        public_key = data.take(1952)
        account = hashlib.sha384(b'silt-ml-dsa-65-account-v9\0' + public_key).digest()[:32]
        signers.append(account.hex())
        require(data.length(3309) == 3309, 'unexpected ML-DSA signature length')
        data.take(3309)
    data.finish()
    require(len(signers) == len(set(signers)), 'duplicate commit signer in block body')
    return view, signers


def inspect_block(chain, height, accounts):
    require(chain.head()[0] >= height, 'archive has not finalized this height')
    block = chain.call('chain_getBlockHash', height)
    body = chain.call('chain_getBlock', block)['block']
    parent = body['header']['parentHash']
    parent_record = chain.call('chain_getBlock', parent)
    grandparent = parent_record['block']['header']['parentHash']
    require(int(body['header']['number'], 16) == height and chain.call('chain_getBlockHash', height - 1) == parent,
            'unexpected block ancestry')
    inherent = body['extrinsics'][0]
    view, signers = commit_signers(inherent)
    # Block H-1 used the committee and exposure installed at H-2. This is important for
    # the outgoing committee's final vote on a block that installs new allocations.
    exposure = elected_exposures(chain, grandparent)
    committee = consensus(chain, grandparent)
    proof, = [wire for engine, wire in parent_record['justifications'] if extrinsic_bytes(engine) == b'SILT']
    cert_view = Scale(proof).number(8)
    archive_signers = [key for key in committee['committee'] if 'commit' in
                       certified_phases(proof, chain.genesis, grandparent, height - 1, parent, key)]
    before, after = chain.query('Supply', parent), chain.query('Supply', block)
    fees = receipt_fees(chain.call('state_getStorage', RECENT_KEY, block))
    wallets = {}
    for role, account in accounts.items():
        query = {'Account': {'account': list(bytes.fromhex(account))}}
        start, end = chain.query(query, parent), chain.query(query, block)
        stake = end['stake']
        credit = Scale(chain.call('state_call', 'SiltApi_staking_reward', '0x' + account, block))
        amount = credit.number(8)
        credit.finish()
        wallets[role] = dict(freeBefore=start['free'], freeAfter=end['free'], credit=amount,
                             bonded=stake['bonded'], nominated=(stake['nomination'] or [0])[0],
                             unlocking=stake['unlocking'], suspension=stake['suspended_until_generation'])
    return dict(height=height, block=block, parent=parent, proofHeight=height - 1, view=view, signers=signers,
                archiveParentView=cert_view, archiveParentCommits=archive_signers,
                inherentBytes=len(extrinsic_bytes(inherent)),
                exposure=exposure, minSigners=committee['minSigners'], minStake=committee['minSigningStakeGrains'],
                fees=fees, powBefore=before['pow'], powAfter=after['pow'], posBefore=before['pos'],
                posAfter=after['pos'], burnedBefore=before['burned'], burnedAfter=after['burned'],
                wallets=wallets)


if __name__ == '__main__':
    rpc, genesis, height = sys.argv[1:]
    print(json.dumps(inspect_block(Chain('silt-wallet', rpc, genesis), int(height), json.load(sys.stdin))))
