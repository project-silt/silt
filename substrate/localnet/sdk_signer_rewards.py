"""Measure canonical signer payouts during a four-validator outage and recovery."""
import argparse
from functools import partial
import json
import tempfile
from pathlib import Path

from sdk_cli_nominator import observed_receipt
from sdk_cli_rehearsal import BOND, run
from sdk_delayed_commit import install_delayed_host, verify_retrieval
from sdk_docker import CLIENTS, REWARD, RPC, STOP, common_hash, docker, parallel, require, wait

NOMINATION = 30_000_000
OUTAGE_BLOCKS = 5

OBSERVER_SCRIPT = Path(__file__).with_name('sdk_signer_rewards_observer.py')


def holder_cli(node, *args):
    return json.loads(node.inside(*node.cli_args(home="/silt/nomination-test"), *args, timeout=180))


def transfer(node, observer, account, amount):
    action = {"Transfer": {"to": list(bytes.fromhex(account)), "amount": amount}}
    result = node.inside("python3", CLIENTS + "/sdk_wallet.py", "--rpc", RPC, "--genesis", node.genesis,
                         "send", "/silt/cli/accounts/operator/wallet.key", "/dev/stdin", stdin=json.dumps(action))
    return observed_receipt(observer, json.loads(result), node.account)


def new_nominator(node, observer):
    ident = holder_cli(node, "wallet", "create", *node.disposable_wallet_args(node.cli_args()[0]))
    funding = transfer(node, observer, ident["account"], 80_000_000)
    return dict(account=ident["account"], address=ident["address"], validator=node.account, funding=funding)


def expected_credits(weights, amount):
    total = sum(weights.values())
    parts = {owner: divmod(stake * amount, total) for owner, stake in weights.items()}
    order = sorted(parts, key=lambda owner: (-parts[owner][1], owner))
    remaining = amount - sum(whole for whole, _ in parts.values())
    return {owner: parts[owner][0] + (i < remaining) for i, owner in enumerate(order)}


def audit_block(observer, height, accounts, validators, targets, version, nominees_active=True, fee=0, movements=None):
    row = json.loads(observer.inside("env", "PYTHONPATH=" + CLIENTS, "python3", "-c", OBSERVER_SCRIPT.read_text(),
                                     getattr(observer, "rpc_endpoint", RPC), observer.genesis, str(height), stdin=json.dumps(accounts)))
    proof = row.pop("signers")
    exposure = row.pop("exposure")
    roles = {account: role for role, account in accounts.items()}
    require(set(exposure) == validators and set(proof) <= validators, "election or signed cohort differs")
    for v in validators:
        expected = {v: BOND}
        if nominees_active:
            expected.update({n: NOMINATION for n, target in targets.items() if target == v})
        require(exposure[v] == expected, "election did not retain the expected principal")
    # Each of the six independent wallets in this rehearsal backs just one validator.
    # Fix all entitlements before using the observed signature list.
    elected = {owner: stake for owners in exposure.values() for owner, stake in owners.items()}
    require(len(elected) == sum(len(owners) for owners in exposure.values()), "overlapping wallets in the fixture")
    weights = {owner: stake for v in proof for owner, stake in exposure[v].items()}
    total = sum(elected.values())
    require(len(proof) >= row['minSigners'] and sum(weights.values()) >= row['minStake'] and
            sum(weights.values()) * 3 > 2 * total, "rewarded proof did not meet the elected quorum")
    require(row['powBefore'] == row['powAfter'] == 32 * REWARD and row['posAfter'] - row['posBefore'] == REWARD,
            "unexpected phase issuance")
    require(row['fees'] == fee, "unexpected fee in the measured block")
    full = expected_credits(elected, REWARD + fee)
    oracle = ({owner: full[owner] for owner in weights} if version == 13
              else expected_credits(weights, REWARD + fee))
    unpaid = REWARD + fee - sum(oracle.values())
    require(row['burnedAfter'] - row['burnedBefore'] == unpaid,
            f"native burn disagrees with omitted rewards at {height}")
    existing = sum(w['freeAfter'] + w['bonded'] + w['nominated'] for w in row['wallets'].values())
    require(existing + row['burnedAfter'] == row['powAfter'] + row['posAfter'],
            f"wallets, bonded principal and lifetime burns do not reconcile to issuance at {height}")
    movements = movements or {}
    for role, account in accounts.items():
        w = row['wallets'][role]
        require(w['freeAfter'] - w['freeBefore'] - movements.get(role, 0) == w['credit'] == oracle.get(account, 0),
                f"{role} balance, credit or independent calculation diverged at {height}")
        require(w['bonded'] == (BOND if account in validators else 0) and
                w['nominated'] == (NOMINATION if account in targets else 0) and
                not w['unlocking'] and w['suspension'] is None, f"{role} lost or unlocked principal")
    row['signers'] = [roles[who] for who in proof]
    row['archiveParentCommits'] = [roles[who] for who in row['archiveParentCommits']]
    row['signedBacking'] = sum(weights.values())
    row['totalBacking'] = total
    row['fullCommitteeCredits'] = {role: full.get(account, 0) for role, account in accounts.items()}
    row['unpaidBurned'] = unpaid
    return row


def exercise(operators, observer, delayed_commit=False, expected_version=None):
    peers = operators + [observer]
    version = observer.rpc("state_getRuntimeVersion", observer.rpc("chain_getFinalizedHead"))['specVersion']
    require(version in (12, 13, 14, 18, 19, 20, 21), "this rehearsal requires the SDK v12–v14 or v18–v21 payout runtime")
    require(expected_version is None or version == expected_version, "unexpected archival runtime version")
    require(not delayed_commit or version in (13, 14), "delayed commit recovery requires SDK v13 or v14")
    offline, control = operators[-1], operators[0]
    nominators = parallel([control, offline], lambda v: new_nominator(v, observer))
    wait("early in the staking session", lambda: observer.final() % 16 <= 6)

    def nominate(pair):
        node, holder = pair
        result = holder_cli(node, "nominate", "0.03", node.address)
        holder['nomination'] = observed_receipt(observer, result, holder['account'])

    parallel(list(zip([control, offline], nominators)), nominate)
    roles = ["controlValidator", "validator2", "validator3", "offlineValidator"]
    accounts = dict(zip(roles, [n.account for n in operators]))
    accounts.update(controlNominator=nominators[0]['account'], offlineNominator=nominators[1]['account'])
    require(len(set(accounts.values())) == 6, "expected six distinct stake owners")
    validators = {n.account for n in operators}
    targets = {n['account']: n['validator'] for n in nominators}
    # Session elections occur at 48,64,... . The outgoing set signs that height; a new
    # allocation earns on its first commit one block later and gets paid in the child.
    elections = {(n['nomination']['height'] + 15) // 16 * 16 for n in nominators}
    require(len(elections) == 1, "nominations missed their common election")
    election = elections.pop()

    def sample(height, nominees_active=True):
        wait(f"archive finalized #{height}", lambda: observer.final() >= height, 180)
        return audit_block(observer, height, accounts, validators, targets, version, nominees_active)

    boundary = sample(election + 1, nominees_active=False)
    first = election + 2
    baseline = []
    for h in range(first, first + 32):
        row = sample(h)
        baseline.append(row)
        if set(row['signers']) == set(roles):
            break
    full_block = baseline[-1]
    require(set(full_block['signers']) == set(roles), "expected a finalized proof with all four votes before the outage")
    print(f"At #{baseline[-1]['height']} all four validators and both nominators have earned.", flush=True)

    # Shut down the actual node cleanly, then its container; preserve both its chain database
    # and its signing journal for the subsequent restart. No duplicate signing process runs.
    offline.inside("python3", "-c", STOP)
    docker("stop", "--time", "1", offline.name)
    def running():
        return docker("inspect", "--format", "{{.State.Running}}", offline.name).strip() == 'true'

    require(not running(), "target container still running")
    online_peers = [n for n in peers if n is not offline]
    stop_head = max(parallel(online_peers, lambda n: n.best()))
    # The next block can contain commits already made before the shutdown. Every proof from
    # stop_head+1 onward concerns a newly produced parent after the container was stopped.
    first_absent = stop_head + 2
    outage = [sample(h) for h in range(first_absent, first_absent + OUTAGE_BLOCKS)]
    require(not running(), "target container restarted during the sampled outage")
    for row in outage:
        require(set(row['signers']) == set(roles[:-1]) and row['wallets']['offlineValidator']['credit'] == 0 and
                row['wallets']['offlineNominator']['credit'] == 0 and row['wallets']['controlNominator']['credit'] > 0,
                "offline participants earned, or online participants missed an outage payment")
        if version == 13:
            for role in ('controlValidator', 'validator2', 'validator3', 'controlNominator'):
                require(row['wallets'][role]['credit'] == full_block['wallets'][role]['credit'],
                        f"{role}: a missing vote changed an included account's ordinary payout")
            require(row['unpaidBurned'] == sum(full_block['wallets'][role]['credit']
                                                for role in ('offlineValidator', 'offlineNominator')),
                    "missing validator and nominator entitlement did not match the burn")
        else:
            require(row['unpaidBurned'] == 0 and sum(w['credit'] for w in row['wallets'].values()) == REWARD,
                    "a missed vote must leave the full block reward for active backing")
            require(all(row['wallets'][role]['credit'] > full_block['wallets'][role]['credit']
                        for role in (*roles[:-1], 'controlNominator')),
                    "the eligible staking accounts did not receive the redistributed reward")
    through = outage[-1]['height']
    wait("three validators and observer finalized outage blocks", lambda: min(n.final() for n in online_peers) >= through)
    require(common_hash(online_peers, through) == outage[-1]['block'], "online nodes disagree on the outage")
    print(f"Three validators finalized {OUTAGE_BLOCKS} measured payouts through #{through} with the fourth stopped.", flush=True)

    # Feed a real transaction fee through the same payout rule. Adjust only the known
    # transfer and payer debit when deriving staking credit from free-balance changes.
    gift = 17
    payment = transfer(control, observer, accounts['controlNominator'], gift)
    fee = payment['feeGrains']
    require(fee > 0 and payment['height'] > through and not running(), "expected a paid transfer during the outage")
    paid = audit_block(observer, payment['height'], accounts, validators, targets, version, fee=fee,
                       movements={'controlValidator': -gift - fee, 'controlNominator': gift})
    require(set(paid['signers']) == set(roles[:-1]), "offline signer included in fee distribution")

    before_restart = observer.final()
    docker("start", offline.name)
    fixture_hashes = install_delayed_host(offline) if delayed_commit else None
    offline.start()
    wait("restarted validator reconnected", lambda: offline.rpc('system_health')['peers'] >= 3, 100)
    recovered = []
    # The first recovered credit must be for a parent above the stop period and after
    # the target was actually restarted, not for a previously delayed result.
    for h in range(before_restart + 2, before_restart + 27):
        row = sample(h)
        recovered.append(row)
        if row['wallets']['offlineValidator']['credit'] > 0:
            break
    end = recovered[-1]
    require(end['wallets']['offlineValidator']['credit'] > 0 and end['wallets']['offlineNominator']['credit'] > 0,
            "target and its nominator did not resume earning")
    wait("restarted node finalized the shared result", lambda: min(n.final() for n in peers) >= end['height'], 180)
    require(common_hash(peers, end['height']) == end['block'], "nodes disagree after signing resumed")

    replay = {}
    for role, account in accounts.items():
        result = observer.inside("siltcli", "--json", "--rpc", RPC, "--genesis", observer.genesis, "rewards",
                                 "--address", account, "--from-block", str(first_absent), "--to-block", str(through))
        receipt = json.loads(result)
        expected = sum(b['wallets'][role]['credit'] for b in outage)
        require(receipt['earnedGrains'] == expected and receipt['throughHash'] == outage[-1]['block'],
                f"{role}: CLI rewards disagree with the canonical credit sum")
        replay[role] = expected
    custody = observer.custody(through)
    require(custody['block'] == outage[-1]['block'] and custody['burned'] == outage[-1]['burnedAfter'] and
            custody['existing'] + custody['burned'] == custody['pow_issued'] + custody['pos_issued'],
            "independent FRAME storage inventory disagrees with the outage supply")
    report = dict(runtimeVersion=version, accounts=accounts, nominators=nominators, activationElection=election,
                outgoingExposurePayout=boundary, baseline=baseline, allFourSignedAt=full_block['height'],
                bestAtStop=stop_head, offlineFromPayout=first_absent, offlineThroughPayout=through,
                containerStoppedThroughout=True, outage=outage, summedByCli=replay, custodyAtOutageEnd=custody,
                feeExample=dict(transferGrains=gift, receipt=payment, payout=paid), finalizedBeforeRestart=before_restart,
                recovered=recovered, agreeingNodes=len(peers), finalHash=end['block'])
    if delayed_commit:
        report['delayedCommit'] = verify_retrieval(peers, roles, 'offlineValidator', sample, fixture_hashes)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--image', required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--delayed-commit', action='store_true',
                        help='use the additional delayed host in the fixture image for the returning validator')
    parser.add_argument('--archived-v12', action='store_true',
                        help='verify the original v12 image and clients against its checked-in receipt')
    args = parser.parse_args()
    require(not args.output.exists(), 'choose a fresh receipt path')
    archived_hashes = None
    if args.archived_v12:
        archived = json.loads(Path(__file__).with_name('verified-sdk-signer-rewards.json').read_text())
        image = json.loads(docker('image', 'inspect', args.image))[0]['Id']
        require(image == archived['image'], 'archived v12 requires the exact image ID in its original receipt')
        archived_hashes = archived['clientSha256']
    drill = partial(exercise, delayed_commit=args.delayed_commit, expected_version=12 if args.archived_v12 else None)
    with tempfile.TemporaryDirectory(prefix='silt-signer-rewards-') as tmp:
        report = run(args.image, Path(tmp), True, False, False, after_handoff=drill,
                     packaged_hashes=archived_hashes)
    report['signerRewards'] = report.pop('subnetStaking')
    with args.output.open('x') as f:
        json.dump(report, f, indent=2)
        f.write('\n')
    print('Signed rewards, outage and recovery verified:', args.output, flush=True)


if __name__ == '__main__':
    main()
