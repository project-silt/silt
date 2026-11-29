"""Activate sessions with live escrow; verify settlement and all pre/post-upgrade Wasm roots."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
from economy_network import BASE_FEE, GRAIN, Wallet, asset_view, network, new_wallet, token_balance
from handoff import account_entry, require, wait_for
from subnet_economy import register, subnet

HEIGHT = 52
TICKER = list(b'VEC')


def run(binary, replay, predecessor, successor, work):
    with network(binary, work, session_upgrade_at=HEIGHT) as (client,nodes,first):
        miner = Wallet(nodes[0].key,nodes[0].account)
        buyer, seller = [new_wallet(binary,work,role) for role in ('buyer','seller')]
        observer=nodes[-1]
        client.paid(miner,{'Transfer':{'to':seller.raw,'amount':2*GRAIN}})
        client.paid(seller,register('VEC','Dot',10000,0))
        client.paid(seller,subnet('Open','VEC',version=1,worker=buyer.raw,deadline=HEIGHT+20,
            assignment={'Dot':{'left':[2],'right':[3]}},bounty=0,fee_per_vote=0))
        submission=subnet('Submit','VEC',task=1,output={'Integer':6})
        client.authorize(seller,buyer,submission,HEIGHT)
        client.paid(buyer,submission,{'Grant':{'sponsor':seller.raw}})
        client.paid(seller,{'Market':{'Place':{'asset':TICKER,'side':'Buy','quantity':10000,'price':500000}}})
        result=hashlib.sha384(b'service result').digest()
        offer=client.paid(seller,{'Service':{'Publish':{'asset':TICKER,'terms':list(result),'endpoint':list(b'local:service'),
            'price':17,'window':100,'sponsorship':3*BASE_FEE}}})
        offer_id=observer.rpc('/economy/'+str(offer['height']))['offers'][0][0]
        purchase=client.paid(buyer,{'Service':{'Buy':{'offer':offer_id,'request':list(result),'max_price':17,
            'valid_until':HEIGHT}}},'Service')
        require(purchase['height']<HEIGHT,'setup missed migration height')
        wait_for('session migration',lambda:client.height()>=HEIGHT)
        before=client.block(HEIGHT-1); after=client.block(HEIGHT)
        require(before['ledger']['profile_version']==7 and after['ledger']['profile_version']==8,
            'runtime profile did not change on schedule')
        past=observer.rpc('/economy/'+str(HEIGHT-1)); migrated=observer.rpc('/economy/'+str(HEIGHT))
        for field in ('subnets','offers','purchases'):
            require(past[field]==migrated[field],field+' changed during migration')
        net=asset_view(migrated,'VEC')
        require(net['service_escrow']==17 and net['book']['bids'][0]['remaining']==10000 and
            len(after['ledger']['bonds'])==2 and before['ledger']['bonds']==after['ledger']['bonds'],
            'migration missing live funds')
        order=migrated['purchases'][0][0]
        acceptance=json.loads(client.wallet('accept','--key',buyer.key,'--genesis',work/'spec.json',
                              '--order',bytes(order).hex(),'--result',result.hex()))
        paid=client.paid(seller,{'Service':{'Deliver':{'order':order,'result':list(result),'buyer_acceptance':acceptance}}})
        trade=client.paid(buyer,subnet('Transfer','VEC',to=seller.raw,amount=1),
            {'Book':{'asset':TICKER,'min_price':500000,'max_tokens':2000,'max_change':0,'valid_until':HEIGHT+100}})
        after_sale=asset_view(observer.rpc('/economy/'+str(trade['height'])),'VEC')
        require(token_balance(after_sale,seller)==2018 and after_sale['book']['bids'][0]['remaining']==8000
                and after_sale['service_escrow']==0 and account_entry(client.block(trade['height'])['ledger'],'balances',buyer.account)==0,
                'post-upgrade payout, order or fee mismatch')
        wait_for('all peers certifying settlement',lambda:all(n.rpc('/status')['height']>=trade['height'] for n in nodes))
        block=client.block(trade['height'])
        require(all(n.rpc('/block/'+str(trade['height']))['hash']==block['hash'] for n in nodes),'divergent upgraded history')
    spec=work/'spec.json'
    journal=observer.base/'chain.scale'
    checked=json.loads(subprocess.check_output([replay,spec,journal,predecessor,successor],text=True))
    require(checked['upgrade_height']==HEIGHT and checked['compared_blocks']>=trade['height'],'incomplete Wasm replay')
    return {'genesis':block['genesis'],'first_staking_block':first['hash'],'activation':HEIGHT,
            'old_version':7,'new_version':8,'bonds_grains':sum(v for _,v in after['ledger']['bonds']),
            'service_escrow_grains_at_upgrade':17,'bid_quantity_grains_at_upgrade':10000,
            'settled_service':paid,'filled_bid_fee':trade,'independent_tries':checked,
            'node_sha256':hashlib.sha256(binary.read_bytes()).hexdigest()}


if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    for name in ('node','replay','predecessor','successor','report'):
        parser.add_argument('--'+name,required=True,type=Path)
    args=parser.parse_args()
    if args.report.exists():
        parser.error('use a fresh report path')
    with tempfile.TemporaryDirectory(prefix='silt-native-wasm-') as tmp:
        work=Path(tmp)
        node=work/'silt-node'
        shutil.copy2(args.node,node)
        report=run(node,args.replay.resolve(),args.predecessor.resolve(),args.successor.resolve(),work)
    with args.report.open('x') as out:
        json.dump(report,out,indent=2);out.write('\n')
    print(json.dumps(report['independent_tries']))
