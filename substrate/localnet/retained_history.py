"""Verify bounded finalized history, economic custody, archive catch-up and offline recovery."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import tempfile
import time

from economy_network import Wallet, network, stage_binary
from handoff import Node, require, reserve_ports, wait_for
from subnet_economy import register, subnet


def run(binary, work):
    binary=stage_binary(binary,work)
    depth=4
    with network(binary,work,retained_depth=depth) as (client,nodes,handoff):
        kept, archive, observer = nodes
        owner=Wallet(kept.key,kept.account)
        worker=Wallet(archive.key,archive.account)
        client.paid(owner,register('VEC','Dot',10_000,0))
        client.paid(owner,subnet('Open','VEC',version=1,worker=worker.raw,deadline=200,
            assignment={'Dot':{'left':[3],'right':[4]}},bounty=0,fee_per_vote=0))
        client.paid(worker,subnet('Submit','VEC',task=1,output={'Integer':12}))
        client.paid(worker,subnet('Transfer','VEC',to=owner.raw,amount=10_000))
        client.paid(worker,{'Market':{'Place':dict(asset=list(b'VEC'),side='Sell',quantity=10_000,price=30_000)}})
        client.paid(owner,{'Market':{'Place':dict(asset=list(b'VEC'),side='Buy',quantity=5_000,price=20_000)}})
        pay=client.paid(owner,subnet('Open','VEC',version=1,worker=worker.raw,deadline=250,
            assignment={'Dot':{'left':[3],'right':[4]}},bounty=1_000,fee_per_vote=0))
        wait_for('first retained state checkpoint',lambda: kept.rpc('/history')['oldestState']>0)
        saved=work/'old-snapshot.scale'
        shutil.copyfile(kept.base/'verified-state.scale',saved)
        wait_for('economic actions aging outside the recent state window',lambda:
                 kept.rpc('/history')['oldestState'] >= pay['height']+3*depth)
        for n in nodes:n.rpc('/pause',post=True)
        wait_for('same paused state',lambda:len({n.rpc('/status')['hash'] for n in nodes})==1)
        h=kept.rpc('/status')['height']
        history=kept.rpc('/history')
        require(0<h-history['oldestState']<2*depth and history['inMemoryStates']<=2*depth,
                'historical state grew beyond two windows')
        with sqlite3.connect(f'file:{kept.base}/chain.scale?mode=ro',uri=True) as db:
            start,end,count=db.execute('SELECT min(height),max(height),count(*) FROM blocks').fetchone()
        require((start,end,count)==(history['oldestState']+1,h,history['retainedBodies']), 'database kept pruned bodies')
        old=pay['height']
        require(kept.rpc(f'/economy/{old}',expect_error=True)==400 and archive.rpc(f'/economy/{old}')['height']==old,
                'old state must be available from the archive and expired on the retaining peer')
        live=archive.rpc(f'/economy/{h}')
        view=live['subnets'][0]
        require(view['subnet']['active']['bounty']==1_000 and len(view['book']['bids'])==len(view['book']['asks'])==1,
                'expected outstanding task escrow and funded orders')
        require(live==kept.rpc(f'/economy/{h}') and kept.rpc(f'/block/{h}')['ledger']==archive.rpc(f'/block/{h}')['ledger'],
                'chain or subnet custody differed after compaction')
        checkpoint_hash=kept.rpc('/status')['hash']
        snapshot_bytes=(kept.base/'verified-state.scale').stat().st_size
        sqlite_bytes=(kept.base/'chain.scale').stat().st_size
        previous=work/'previous-retained'
        previous.mkdir()
        shutil.copyfile(kept.base/'verified-state.scale',previous/'verified-state.scale')
        shutil.copyfile(kept.base/'launch-anchor.scale',previous/'launch-anchor.scale')
        with sqlite3.connect(f'file:{kept.base}/chain.scale?mode=ro',uri=True) as source, sqlite3.connect(previous/'chain.scale') as backup:
            source.backup(backup)
        journal_heights=[int(p.name.rsplit('-',1)[1].split('.')[0]) for p in (kept.base/'votes').glob('*.checkpoint')]
        require(journal_heights and min(journal_heights)>history['signingFloor'],'retired votes persisted below the safety watermark')
        kept.stop()
        kept.peers=[]
        kept.extra_args=()
        kept.start()
        kept.rpc('/pause',post=True)
        require(kept.rpc('/status')['hash']==checkpoint_hash and kept.rpc(f'/economy/{h}')==live
                and kept.rpc('/history')['depth']==depth,'offline replay lost state or retention policy')
        # A stale snapshot must not bootstrap a signer whose current durable journal says otherwise.
        shadow=work/'rollback-check'
        shadow.mkdir()
        for name in ('chain.scale','launch-anchor.scale'):
            shutil.copyfile(kept.base/name,shadow/name)
        shutil.copytree(kept.base/'votes',shadow/'votes')
        shutil.copyfile(saved,shadow/'verified-state.scale')
        port=reserve_ports(1)[0]
        checked=subprocess.run([binary,'run','--spec',work/'spec.json','--base-path',shadow,'--port',str(port)],
            env={**os.environ,'SILT_CONTROL_TOKEN':'retention-rehearsal-local'},capture_output=True,text=True,timeout=10)
        require(checked.returncode!=0 and 'differs from the verified local checkpoint' in checked.stderr,
                'stale state snapshot was accepted')

        fresh=Node('fresh-retained',port,[kept.port],work,binary,key=False)
        manifest=work/'reviewed.json'
        manifest.write_text(json.dumps(archive.rpc('/launch-manifest')))
        fresh.extra_args=('--launch-manifest',str(manifest),'--retain-blocks',str(depth))
        try:
            fresh.start()
            fresh.rpc('/pause',post=True)
            time.sleep(2)
            require(fresh.rpc('/status')['height']==0,'new observer trusted a peer-supplied state snapshot')
            fresh.stop()
            fresh.peers=[archive.port]
            fresh.start()
            fresh.rpc('/pause',post=True)
            wait_for('cold observer verifying genesis history from archive',lambda:fresh.rpc('/status')['hash']==checkpoint_hash)
            require(fresh.rpc('/history')['retainedBodies']<2*depth and fresh.rpc(f'/economy/{h}')==live,
                    'fresh archive sync failed to recreate live custody under retention')
        finally:
            fresh.stop()
        # After reopening, the voter must be able to sign a real settlement.
        # Save the immediately preceding SQL snapshot, then exercise the crash
        # point between publishing a newer watermark and replacing its snapshot.
        kept.stop()
        kept.peers=[archive.port,observer.port]
        kept.start()
        next_floor=history['oldestState']+depth
        wait_for('one more locally verified retention window',lambda:kept.rpc('/history')['oldestState']>=next_floor)
        kept.rpc('/pause',post=True)
        require(kept.rpc('/history')['oldestState']==next_floor and h>=next_floor,'missed adjacent checkpoint')
        shutil.copytree(kept.base/'votes',previous/'votes')
        recovered=Node('previous-retained',reserve_ports(1)[0],[],work,binary,key=False)
        try:
            recovered.start()
            require(recovered.rpc('/status')['hash']==checkpoint_hash and
                    recovered.rpc('/history')['signingFloor']==next_floor,
                    'interrupted checkpoint rotation failed to replay the previous valid snapshot')
        finally:
            recovered.stop()
        for n in nodes:n.rpc('/resume',post=True)
        cancellation=client.paid(owner,{'Market':{'Cancel':{'asset':list(b'VEC'),'id':view['book']['bids'][0]['id']}}})
        wait_for('restored signer replaying released collateral',lambda:kept.rpc('/status')['height']>=cancellation['height'])
        settled=kept.rpc('/economy/'+str(cancellation['height']))['subnets'][0]
        require(not settled['book']['bids'] and len(settled['book']['asks'])==1 and settled['subnet']['active']['bounty']==1000 and
                kept.account in kept.rpc('/block/'+str(cancellation['height']))['signers'],
                'restored voter failed to certify the refund and preserve the remaining custody')
        for node in nodes: node.rpc('/pause',post=True)
        wait_for('stable reviewed export height',lambda:len({n.rpc('/status')['hash'] for n in nodes})==1)
        tip=archive.rpc('/status')['hash']
        manifest=work/'reviewed.json'
        # An intentionally tiny pre-PoS ceiling cannot admit block 17. Keep and
        # resume that verified prefix while the independent archival host runs.
        limited=Node('bounded-bootstrap',reserve_ports(1)[0],[archive.port],work,binary,key=False,
                     extra_args=('--launch-manifest',str(manifest),'--retain-blocks',str(depth),'--bootstrap-limit','16'))
        try:
            limited.start()
            wait_for('bounded fresh node verifying first sixteen mined blocks',lambda:limited.rpc('/status')['height']==16)
            time.sleep(1.3)
            require(limited.rpc('/status')['height']==16 and limited.rpc('/history')['inMemoryStates']==17,
                    'bootstrap verification exceeded the operator budget')
            limited.stop()
            limited.extra_args=()
            limited.start()
            require(limited.rpc('/status')['height']==16 and limited.rpc('/history')['bootstrapBlockLimit']==16,
                    'bootstrap work or its resource limit was lost on restart')
        finally:
            limited.stop()
        archive.stop()
        export_path=work/'reviewed-state.scale'
        export=json.loads(subprocess.check_output([binary,'checkpoint','export','--spec',work/'spec.json',
            '--base-path',archive.base,'--height',str(h),'--retain-blocks',str(depth),'--out',export_path],text=True))
        require(export['hash']==checkpoint_hash,'archive export differs from independently reviewed header')
        archive.start()
        archive.rpc('/pause',post=True)
        item=Node('assisted-observer',reserve_ports(1)[0],[archive.port],work,binary,key=False)
        def install(target, digest, anchor):
            return subprocess.run([binary,'checkpoint','import','--spec',work/'spec.json','--base-path',target,
                '--file',export_path,'--snapshot-digest',digest,'--trusted-finalized',f'{h}:{anchor}',
                '--launch-manifest',manifest],capture_output=True,text=True)
        require(install(work/'wrong-digest','09'*32,checkpoint_hash).returncode!=0 and
                install(work/'wrong-head',export['snapshot_blake2_256'],'03'*32).returncode!=0,
                'unreviewed observer checkpoint accepted')
        require(install(item.base,export['snapshot_blake2_256'],checkpoint_hash).returncode==0,
                'reviewed observer checkpoint import failed')
        refused=subprocess.run([binary,'run','--spec',work/'spec.json','--base-path',item.base,'--port',str(item.port),
            '--key',kept.key],env={**os.environ,'SILT_CONTROL_TOKEN':'retention-rehearsal-local'},
            capture_output=True,text=True,timeout=10)
        require(refused.returncode!=0 and 'observer-only' in refused.stderr,'old key could start from a foreign snapshot')
        try:
            item.start()
            item.rpc('/pause',post=True)
            wait_for('assisted observer verifying newer certificates and live custody',lambda:item.rpc('/status')['hash']==tip)
            require(item.rpc('/history')['assistedObserverOnly'] and item.rpc('/economy')==archive.rpc('/economy'),
                    'reviewed ancestry or economic custody lost during post-checkpoint replay')
        finally:
            item.stop()
        return dict(genesis=handoff['genesis'],height=h,hash=checkpoint_hash,history=history,
            sqlite=dict(first_body=start,last_body=end,body_count=count,bytes=sqlite_bytes),
            snapshot_bytes=snapshot_bytes,expired_height=old,
            task_escrow=1000,remaining_bid=view['book']['bids'][0],remaining_ask=view['book']['asks'][0],
            offline_restart=True,old_snapshot_refused=True,verified_archive_catchup=True,
            interrupted_rotation_replayed=True,lowest_retained_vote=min(journal_heights),restored_signer_cancel=cancellation,
            bootstrap_limit_verified=16,assisted_observer_export=export,assisted_observer_tip=tip,
            assisted_signer_refused=True,wrong_digest_and_trust_hash_refused=True,
            binary_sha256=hashlib.sha256(binary.read_bytes()).hexdigest())


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--node',required=True,type=Path)
    p.add_argument('--report',required=True,type=Path)
    args=p.parse_args()
    if args.report.exists():p.error('choose a fresh report path')
    with tempfile.TemporaryDirectory(prefix='silt-retained-state-') as home:
        report=run(args.node.resolve(strict=True),Path(home))
    with args.report.open('x') as out:
        json.dump(report,out,indent=2)
        out.write('\n')
