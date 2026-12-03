"""Observe one authenticated commit recovered by a different block proposer."""
import re

from sdk_docker import common_hash, parallel, require, wait


def install_delayed_host(node):
    # Only this throwaway container's writable layer changes. All other nodes
    # keep the regular binary. The Wasm and the persisted wallet are identical.
    files = ['/usr/local/bin/silt-sdk-node', '/usr/local/share/silt/delayed-commit-node',
             '/usr/local/share/silt/runtime.wasm']
    hashes = [line.split()[0] for line in node.inside('sha256sum', *files).splitlines()]
    require(hashes[0] != hashes[1], 'build the fixture image with SILT_BUILD_DELAYED_COMMIT=true')
    node.inside('install', '-m', '755', files[1], files[0])
    return dict(stockNode=hashes[0], delayedNode=hashes[1], runtimeWasm=hashes[2])


def verify_retrieval(peers, roles, target, sample, hashes):
    # Across one four-block rotation the target can itself be proposer at a
    # height. Require a successful recovery by another node, over the network.
    nodes = dict(zip(roles, peers[:-1]))
    first = max(parallel(peers, lambda p: p.best())) + 4
    heights = list(range(first, first + len(roles)))
    nodes[target].inside('tee', '/silt/delay-commit-heights', stdin=''.join(f'{h}\n' for h in heights))
    rows = [sample(h + 1) for h in heights]
    read_log = ("python3", "-c", "from pathlib import Path\n"
                "for line in Path('/silt/node.log').read_text(errors='replace').splitlines():\n"
                " if 'Recovered parent commits' in line or 'Delayed original commit reply' in line: print(line)")
    logs = dict(zip(roles, parallel(peers[:-1], lambda node: node.inside(*read_log))))
    delayed = {int(h) for h in re.findall(r'Delayed original commit reply height=(\d+)', logs[target])}
    confirmed, sampled = [], []
    for row in rows:
        height = row['proofHeight']
        certificate = set(row['archiveParentCommits'])
        credited = set(row['signers'])
        merge_logs = {role: [line[line.index("Recovered parent commits"):] for line in output.splitlines()
                            if f"Recovered parent commits height={height} hash={row['parent']} view={row['view']} " in line]
                      for role, output in logs.items()}
        sampled.append(dict(parentHeight=height, payoutHeight=row['height'], parent=row['parent'], block=row['block'],
                            originalReplyDelayed=height in delayed, archiveView=row['archiveParentView'], childView=row['view'],
                            archiveCommits=row['archiveParentCommits'], paidSigners=row['signers'],
                            targetCredit=row['wallets'][target]['credit'], backerCredit=row['wallets']['offlineNominator']['credit'],
                            burned=row['unpaidBurned'], recoveryLogs={k: v for k, v in merge_logs.items() if v}))
        if (height not in delayed or row['archiveParentView'] != row['view'] or
                credited - certificate != {target} or credited != set(roles) or len(certificate) != 3):
            continue
        log = (f"Recovered parent commits height={height} hash={row['parent']} view={row['view']} "
               f"original={len(certificate)} merged={len(credited)}")
        proposers = [role for role in roles if role != target and log in logs[role]]
        if not proposers:
            continue
        wait("all five peers finalized the recovered payout", lambda: min(n.final() for n in peers) >= row['height'])
        require(common_hash(peers, row['height']) == row['block'] and row['unpaidBurned'] == 0 and
                all(w['credit'] == row['fullCommitteeCredits'][role] > 0 for role, w in row['wallets'].items()),
                "recovered proof, paid wallet credits, native burn or peer agreement differs")
        confirmed.append(dict(payout=row, recoveringPeers=proposers, recoveryLog=log))
    require(confirmed, "expected a different proposer to recover the delayed vote and pay its backers")
    print(f"Delayed original commit at #{confirmed[0]['payout']['proofHeight']} was recovered and paid.", flush=True)
    return dict(binarySha256=hashes, delayedValidator=target, originalReplyDelayMs=1200,
                requestedParentHeights=heights, delayedAt=sorted(delayed & set(heights)),
                samples=sampled, independentlyConfirmed=confirmed, agreeingNodes=len(peers))
