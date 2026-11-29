"""Verify delivery, settlement, expiry and fee sponsorship on a native PoS localnet."""
import argparse
import hashlib
import json
import subprocess
import tempfile
from pathlib import Path

from economy_network import BASE_FEE, GRAIN, Wallet, asset_view, network, new_wallet, submit_scale, token_balance
from handoff import account_entry, require, wait_for
from subnet_economy import register, subnet


def digest(data):
    return list(hashlib.sha384(data).digest())


def run(binary, work):
    with network(binary, work) as (client, nodes, handoff):
        miner = Wallet(nodes[0].key, nodes[0].account)
        provider = new_wallet(binary, work, 'provider')
        customer = new_wallet(binary, work, 'customer')
        spec = work / 'spec.json'
        public = nodes[-1]
        log = {}

        def service(actor, action, payload, sponsored=False):
            return client.paid(actor, {'Service': {action: payload}}, 'Service' if sponsored else 'Native')

        def snapshot(receipt):
            return public.rpc('/economy/' + str(receipt['height']))

        def buy(offer):
            return service(customer, 'Buy', dict(offer=offer, request=digest(b'Hello, Silt'),
                           max_price=1, valid_until=client.height()+100), True)

        def publish(window):
            action = service(provider, 'Publish', dict(asset=list(b'VEC'), terms=digest(b'Echo the request'),
                             endpoint=list(b'local:echo'), price=1, window=window, sponsorship=3*BASE_FEE))
            offer, terms = snapshot(action)['offers'][0]
            require(terms['provider'] == provider.raw and terms['price'] == 1, 'provider terms mismatch')
            return action, offer

        log['fund_provider'] = client.paid(miner, {'Transfer': {'to': provider.raw, 'amount': 2*GRAIN}})
        log['registration'] = client.paid(provider, register('VEC','Dot',10_000,0))
        log['assignment'] = client.paid(provider, subnet('Open','VEC',version=1,worker=customer.raw,
                           deadline=client.height()+100,assignment={'Dot': {'left':[3],'right':[4]}},
                           bounty=0,fee_per_vote=0))
        work_call = subnet('Submit','VEC',task=1,output={'Integer':12})
        log['grant'] = client.authorize(provider, customer, work_call, client.height()+100)
        log['reward'] = client.paid(customer, work_call, {'Grant': {'sponsor': provider.raw}})
        starting_balance = token_balance(asset_view(snapshot(log['reward']), 'VEC'), customer)
        log['publish'], offer = publish(32)
        log['purchase'] = buy(offer)
        order, purchase = snapshot(log['purchase'])['purchases'][0]
        require(purchase['price']==1 and purchase['refund_fee']==BASE_FEE, 'incorrect service escrow')

        # Roles use separate local seed files; only public attestations are exchanged.
        # A fixture carries the bytes between them. Artifact transport is application-specific.
        result = work / 'delivered.bin'
        result.write_bytes(b'Hello, Silt')
        options = ['--genesis', spec, '--order', bytes(order).hex(), '--file', result]
        attestation = json.loads(client.wallet('attest-file','--key',provider.key,*options))
        options2 = ['--key',customer.key,*options,'--provider',provider.account,
                    '--attestation',json.dumps(attestation['vote'])]
        result.write_bytes(b'wrong bytes')
        corrupt = subprocess.run([binary,'wallet','accept-file',*options2],capture_output=True)
        require(corrupt.returncode != 0, 'buyer accepted altered result')
        result.write_bytes(b'Hello, Silt')
        accepted = json.loads(client.wallet('accept-file',*options2))
        require(accepted['digest'] == attestation['digest'], 'parties accepted different content')
        log['delivery'] = service(provider,'Deliver',dict(order=order,result=digest(result.read_bytes()),
                                  buyer_acceptance=accepted['vote']))
        done = snapshot(log['delivery'])
        require(not done['purchases'] and token_balance(asset_view(done,'VEC'),provider)==1,
                'delivery did not pay the provider once')
        log['close_delivered'] = service(provider,'Close',dict(offer=offer))
        log['short_offer'], offer = publish(3)
        log['expiring_purchase'] = buy(offer)
        order, purchase = snapshot(log['expiring_purchase'])['purchases'][0]
        log['close_pending'] = service(provider,'Close',dict(offer=offer))
        wait_for('service refund eligible',lambda: client.height() > purchase['deadline'])
        log['refund'] = service(customer,'Refund',dict(order=order),True)
        done = snapshot(log['refund'])
        require(not done['purchases'] and not done['offers'] and
                token_balance(asset_view(done,'VEC'),customer)==starting_balance-1 and
                asset_view(done,'VEC')['service_escrow']==0, 'expiry did not restore buyer funds')
        block=client.block(log['refund']['height'])
        require(account_entry(block['ledger'],'balances',customer.account)==0,'customer unexpectedly held SILT')
        stale=client.sign(customer,{'Paid':{'fee':'Service','call':{'Service':{'Refund':{'order':order}}}}})
        require(submit_scale(public,stale['scale'])[0]!=200,'sponsor paid for duplicate refund')
        wait_for('all peers finalizing service payment', lambda: all(n.rpc('/status')['height']>=block['height'] for n in nodes))
        require(all(n.rpc('/block/'+str(block['height']))['hash']==block['hash'] for n in nodes),
                'peer payout disagreement')
        return {'genesis':block['genesis'],'first_staking_block':handoff['hash'],'height':block['height'],
                'final_hash':block['hash'],'state_root':block['stateRoot'],'provider_earned_grains':1,
                'buyer_silt':0,'altered_file_rejected':True,'duplicate_refund_rejected':True,
                'node_sha256':hashlib.sha256(binary.read_bytes()).hexdigest(),'actions':log}


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--node',required=True,type=Path)
    parser.add_argument('--report',required=True,type=Path)
    args=parser.parse_args()
    if args.report.exists():
        parser.error('use a fresh report path')
    with tempfile.TemporaryDirectory(prefix='silt-service-') as folder:
        report=run(args.node.resolve(),Path(folder))
    with args.report.open('x') as target:
        json.dump(report,target,indent=2)
        target.write('\n')
    print('Finalized service delivery and refund at block',report['height'])
