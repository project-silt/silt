"""Launch objective and research subnets and verify fee payment from a wallet with zero SILT."""
import argparse
import hashlib
import http.client
import json
import tempfile
from pathlib import Path

from economy_network import BASE_FEE, GRAIN, Wallet, asset_view, network, new_wallet, stage_binary, token_balance
from handoff import SUBSIDY, account_entry, require, wait_for


def subnet(action, ticker, **fields):
    return {'Subnet': {action: {'id': list(ticker.encode()), **fields}}}


def register(ticker, policy, miner, reviewers):
    return subnet('Register', ticker, rules={'policy': policy,
                  'split': {'miner': miner, 'reviewers': reviewers, 'owner': 0},
                  'admission': 'Open'}, fixed=True, lot_size=1000,
                  max_burn=2 * GRAIN, bootstrap_miner=None)


def check_public_reads(port, height, worker, balance):
    def get(path):
        conn = http.client.HTTPConnection('127.0.0.1', port, timeout=5)
        try:
            conn.request('GET', path)
            res = conn.getresponse()
            return res.status, json.loads(res.read())
        finally:
            conn.close()

    tickers = []
    cursor = '-'
    while cursor:
        status, result = get(f'/subnets/{height}/1/{cursor}')
        require(status == 200 and len(result['ids']) == 1, 'incorrect public registry page')
        ticker = bytes(result['ids'][0]).decode()
        require(ticker not in tickers, 'duplicate registry entry')
        tickers.append(ticker)
        cursor = bytes(result['next_after']).decode() if result['next_after'] else None
    require(set(tickers) == {'SCI', 'VEC'}, 'incomplete public registry')
    status, record = get(f'/holding/{height}/VEC/{worker.account}')
    require(status == 200 and record['balance'] == balance and record['subnet']['issued'] == SUBSIDY,
            'public holding disagrees with finalized custody')
    require(get(f'/subnets/{height}/65/-')[0] >= 400 and get('/economy')[0] >= 400,
            'public listener served an unbounded registry')
    return {'pages': len(tickers), 'tickers': tickers, 'workerVecGrains': balance}


def run(binary, work, timed_pow=False):
    binary = stage_binary(binary, work)
    with network(binary, work, timed_pow=timed_pow, public_reads=True) as (client, nodes, first):
        a, _, observer = nodes
        owner, worker, reviewer_a, reviewer_b, recipient = [
            new_wallet(binary, work, name) for name in ('owner','worker','reviewer-a','reviewer-b','recipient')]
        actions = {}

        def paid(label, wallet, call, fee='Native'):
            actions[label] = client.paid(wallet, call, fee)
            return actions[label]

        def sponsored(label, wallet, call):
            actions[label + '_authorization'] = client.authorize(owner, wallet, call, client.height() + 160)
            return paid(label, wallet, call, {'Grant': {'sponsor': owner.raw}})

        def state_at(receipt):
            return observer.rpc('/economy/' + str(receipt['height']))

        paid('fund_operator', Wallet(a.key, a.account),
                      {'Transfer': {'to': owner.raw, 'amount': 4 * GRAIN}})
        vec_registration = paid('register_vec', owner, register('VEC', 'Dot', 10_000, 0))
        sci_policy = {'Review': {'rules': list(b'Independently inspect the submitted research artifact.'),
                                 'reviewers': [reviewer_a.raw, reviewer_b.raw], 'threshold': 2}}
        sci_registration = paid('register_sci', owner, register('SCI', sci_policy, 5000, 5000))
        born_a = vec_registration['height']
        born_b = sci_registration['height']
        snap = state_at(sci_registration)
        v = asset_view(snap, 'VEC')['subnet']
        s = asset_view(snap, 'SCI')['subnet']
        expected_sci_burn = max(GRAIN, 2 * GRAIN - GRAIN * (born_b - born_a) // 9600)
        require(v['registration_burn'] == GRAIN and s['registration_burn'] == expected_sci_burn and
                (v['issued'], s['issued']) == (0, 0) and v['born'] == born_a and s['born'] == born_b,
                'incorrect registration burn or early token issuance')
        paid('open_objective',owner,subnet('Open','VEC',version=1,worker=worker.raw,
             deadline=client.height()+200,assignment={'Dot': {'left': [4,7], 'right': [-1,2]}},
             bounty=0,fee_per_vote=0))
        require(account_entry(client.block()['ledger'], 'balances', worker.account) == 0 and
                token_balance(asset_view(observer.rpc('/economy'),'VEC'), worker) == 0,
                'first-time worker received prior funding')
        objective = sponsored('first_worker_submission',worker,subnet('Submit','VEC',task=1,
                              output={'Integer': 10}))
        require(token_balance(asset_view(state_at(objective),'VEC'),worker) == SUBSIDY,
                'objective worker failed to receive the full subnet subsidy')
        paid('place_funded_bid',owner,{'Market': {'Place': {'asset': list(b'VEC'),
                   'side':'Buy','quantity': 100_000,'price': 20_000}}})
        quote = json.loads(client.wallet('quote', '--asset','VEC','--account',worker.account,
                           '--min-price','20000','--port',str(observer.port)))
        require((quote['tokens_sold'],quote['native_fee'],quote['native_change']) == (50_000,BASE_FEE,0),
                'unexpected funded fee quote')
        spend = paid('spend_vec_with_zero_silt',worker,subnet('Transfer','VEC',to=recipient.raw,amount=17),
                     {'Book': {'asset':list(b'VEC'), 'min_price':20_000,'max_tokens':50_000,
                               'max_change':0, 'valid_until':client.height()+30}})
        require((spend['sold'],spend['fee'],spend['change']) == (50_000,BASE_FEE,0),
                'fractional sale paid the wrong fee')
        after_spend = asset_view(state_at(spend),'VEC')
        require(token_balance(after_spend,worker) == SUBSIDY-50_017 and
                token_balance(after_spend,recipient)==17 and token_balance(after_spend,owner)==50_000
                and account_entry(client.block(spend['height'])['ledger'],'balances',worker.account)==0,
                'incorrect post-spend balances')
        paid('open_research',owner,subnet('Open','SCI',version=1,worker=worker.raw,
             deadline=client.height()+200,assignment={'Review':{'brief':list(hashlib.sha384(b'brief').digest())}},
             bounty=0,fee_per_vote=0))
        artifact = list(hashlib.sha384(b'work delivered to both reviewers').digest())
        sponsored('submit_research',worker,subnet('Submit','SCI',task=1,output={'Artifact':artifact}))
        sponsored('first_review',reviewer_a,subnet('Vote','SCI',task=1,artifact=artifact,approve=True))
        closed = sponsored('second_review',reviewer_b,subnet('Vote','SCI',task=1,artifact=artifact,approve=True))
        snap = state_at(closed)
        science = asset_view(snap,'SCI')
        require(science['book']['bids'] == science['book']['asks'] == [] and
                science['subnet']['issued'] == SUBSIDY and science['subnet']['last']['verdict'] == 'Accepted',
                'research reward depended on an active market')
        for wallet, owed in [(worker,SUBSIDY//2),(reviewer_a,SUBSIDY//4),(reviewer_b,SUBSIDY//4)]:
            require(token_balance(science,wallet) == owed, 'incorrect 50/50 research reward allocation')
        require(asset_view(snap,'VEC') == after_spend, 'research activity affected objective subnet')
        block = client.block(closed['height'])
        require(block['ledger']['native_burned'] == GRAIN+expected_sci_burn and
                block['existing'] + block['ledger']['native_burned'] == closed['height']*SUBSIDY,
                'registration burn changed gross SILT issuance')
        wait_for('all peers agreeing on both subnet settlements', lambda:
                 all(n.rpc('/status')['height']>=closed['height'] for n in nodes))
        for node in nodes:
            require(node.rpc('/block/'+str(closed['height']))==block and
                    node.rpc('/economy/'+str(closed['height']))==snap, 'peer finalized state mismatch')
        reads = check_public_reads(observer.reader_port, closed['height'], worker, token_balance(after_spend,worker))
        return {'boundedPublicReads': reads, 'profile':'v9' if timed_pow else 'v7', 'genesis':block['genesis'], 'binarySha256':hashlib.sha256(binary.read_bytes()).hexdigest(),
                'firstStakingBlock':{'height':first['height'],'hash':first['hash'],'posIssued':first['posIssued']},
                'finalized':{'height':block['height'],'hash':block['hash'],'stateRoot':block['stateRoot'],
                             'agreeingPeers':len(nodes)},
                'burnedGrains':block['ledger']['native_burned'], 'operator':owner.account,'worker':worker.account,
                'reviewers':[reviewer_a.account,reviewer_b.account],
                'assets':{'VEC':{'issued':SUBSIDY,'worker':token_balance(after_spend,worker),
                                 'recipient':17,'bidder':50_000,'workerSiltAfterSpending':0},
                          'SCI':{'issued':SUBSIDY,'worker':SUBSIDY//2,'perReviewer':SUBSIDY//4,
                                 'bids':0,'asks':0}},'feeQuote':quote,'actions':actions}


if __name__ == '__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node',required=True,type=Path)
    parser.add_argument('--report',required=True,type=Path)
    parser.add_argument('--timed-pow', action='store_true', help='Also exercise the v9 timed mining handoff')
    parser.add_argument('--work',type=Path,help='Fresh directory for process logs and throwaway local keys')
    args=parser.parse_args()
    if args.report.exists():
        parser.error('choose a fresh report path')
    if args.work:
        args.work.mkdir(mode=0o700)
        result=run(args.node.resolve(strict=True),args.work,args.timed_pow)
    else:
        with tempfile.TemporaryDirectory(prefix='silt-native-subnets-') as d:
            result=run(args.node.resolve(strict=True),Path(d),args.timed_pow)
    with args.report.open('x') as f:
        json.dump(result,f,indent=2)
        f.write('\n')
    print(f"Verified both subnet economies at finalized block {result['finalized']['height']}.")
