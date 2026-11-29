use super::*;
use checkpoint::{NewView, Prepared};

fn certificate(
    chain: &Chain,
    voters: &[Signer],
    value: &Proposal,
    view: u64,
    proof: &NewView,
) -> Certificate {
    let instance = chain.instance().unwrap();
    let committee = chain.electorate().unwrap();
    let dir = chain.votes_dir();
    let votes = voters
        .iter()
        .map(|s| {
            s.prepare(&dir, &instance, view, value, proof, &committee)
                .unwrap()
        })
        .collect();
    let prepared = Prepared {
        view,
        value: value.clone(),
        votes,
    };
    let commits = voters
        .iter()
        .map(|s| {
            s.commit_checkpoint(&dir, &instance, &prepared, &committee)
                .unwrap()
        })
        .collect();
    Certificate { prepared, commits }
}

#[test]
fn competing_transactions_recover_with_three_of_four_voters_and_replay_once() {
    let config = Genesis {
        bootstrap_height: 7,
        snapshot_height: 11,
        pow_blocks: 13,
        seats: 4,
        min_signers: 3,
        min_self_bond: 1_000_000,
        anchored_launch: true,
        economy: true,
        mining_start_ms: 0,
        session_upgrade_at: 16,
        sessions: false,
        ..spec()
    };
    let voters: Vec<_> = (71..75).map(|n| Signer::from_seed(&[n; 32])).collect();
    let empty = NewView { promises: vec![] };
    let home = Directory::fresh();
    let mut chain = Chain::open(config.clone(), &home.0).unwrap();
    for v in &voters {
        chain.mine(v.account()).unwrap();
    }
    for v in &voters {
        chain.queue(v, Action::Bond { amount: 1_000_000 }).unwrap();
    }
    while chain.height() < 13 {
        chain.mine(voters[0].account()).unwrap();
    }
    let anchor = chain.header(7).unwrap().hash();
    chain.install_launch_anchor(7, anchor).unwrap();
    for _ in 0..4 {
        let value = chain.next_proposal().unwrap();
        let branch = chain.branch(&chain.branch_key(&value)).unwrap();
        chain
            .finish_checkpoint(certificate(&chain, &voters, &value, 0, &empty), branch)
            .unwrap();
    }
    assert_eq!(chain.finalized(), 14);
    assert_eq!(chain.summary(14).unwrap()["posIssued"], 250_000_000u64);

    let remote_home = Directory::fresh();
    let mut remote =
        Chain::open_with_launch_anchor(config.clone(), &remote_home.0, Some((7, anchor)), None)
            .unwrap();
    remote
        .adopt(0, &hex::encode(chain.genesis), chain.blocks.clone())
        .unwrap();
    // Both histories spend the same owner's next nonce. Each is valid on the
    // finalized parent, but their bodies and resulting headers differ.
    let owner = &voters[0];
    let first = [112; 32];
    let second = [113; 32];
    chain
        .queue(
            owner,
            Action::Transfer {
                to: first,
                amount: 123,
            },
        )
        .unwrap();
    remote
        .queue(
            owner,
            Action::Transfer {
                to: second,
                amount: 321,
            },
        )
        .unwrap();
    let (left, body) = chain.ballot_proposal().unwrap();
    let (right, other) = remote.ballot_proposal().unwrap();
    let branch = vec![body.unwrap()];
    assert_ne!(left.hash, right.hash);
    assert!(remote.check_value(&left, &branch).is_ok());
    assert!(remote.check_value(&left, &[other.unwrap()]).is_err());
    assert!(remote.vote(owner, &right).is_err());
    let instance = chain.instance().unwrap();
    assert_eq!(instance.anchor, left.parent);
    let dir = chain.votes_dir();
    let committee = chain.electorate().unwrap();
    for (i, voter) in voters.iter().enumerate() {
        let value = if i < 2 { &left } else { &right };
        voter
            .prepare(&dir, &instance, 0, value, &empty, &committee)
            .unwrap();
    }
    chain.remember_branch(&left.hash, &branch).unwrap();
    drop(chain);
    let mut chain = Chain::open(config.clone(), &home.0).unwrap();
    let committee = chain.electorate().unwrap();
    assert!(voters[2]
        .prepare(&dir, &instance, 0, &left, &empty, &committee)
        .is_err());
    let retry = checkpoint::FIRST_LOGICAL_VIEW;
    let proof = NewView {
        promises: voters[..3]
            .iter()
            .map(|v| v.promise(&dir, &instance, retry).unwrap())
            .collect(),
    };
    assert_eq!(
        checkpoint::required_value(&instance, retry, &proof, &committee).unwrap(),
        None
    );
    let cert = certificate(&chain, &voters[..3], &left, retry, &proof);
    let saved = chain.branch(&left.hash).unwrap();
    chain.finish_checkpoint(cert.clone(), saved).unwrap();
    remote
        .finish_checkpoint(cert.clone(), branch.clone())
        .unwrap();
    assert!(remote.finish_checkpoint(cert, branch).is_err());
    assert_eq!(chain.hashes(), remote.hashes());
    assert!(remote.pending.is_empty());
    let tip = chain.summary(15).unwrap();
    let ledger = &chain.state(15).unwrap().ledger;
    assert_eq!(
        ledger
            .nonces
            .iter()
            .find(|row| row.0 == owner.account())
            .unwrap()
            .1,
        2
    );
    assert!(ledger.balances.contains(&(first, 123)));
    assert!(!ledger.balances.iter().any(|row| row.0 == second));
    assert_eq!(tip["posIssued"], 500_000_000u64);
    drop(remote);
    assert_eq!(
        Chain::open(config, &remote_home.0)
            .unwrap()
            .summary(15)
            .unwrap(),
        tip
    );

    // After the scheduled migration two importers repeatedly certify identical
    // proposals with different valid signer bundles. The omitted signers still
    // earn according to backing, including a nomination activated at turnover.
    let extension_home = Directory::fresh();
    let mut extension = Chain::open_with_launch_anchor(
        chain.config.clone(),
        &extension_home.0,
        Some((7, anchor)),
        None,
    )
    .unwrap();
    extension
        .adopt(0, &hex::encode(chain.genesis), chain.blocks.clone())
        .unwrap();
    chain
        .queue(
            &voters[1],
            Action::Nominate {
                amount: 1_000_000,
                targets: vec![voters[2].account()],
            },
        )
        .unwrap();
    for h in 16..=32 {
        if h == 32 {
            chain
                .queue(
                    &voters[1],
                    Action::Transfer {
                        to: first,
                        amount: 10,
                    },
                )
                .unwrap();
        }
        let (proposal, body) = chain.ballot_proposal().unwrap();
        let body = vec![body.unwrap()];
        let a = certificate(&chain, &voters[..3], &proposal, 0, &empty);
        let b = certificate(&extension, &voters[1..], &proposal, 0, &empty);
        chain.finish_checkpoint(a, body.clone()).unwrap();
        extension.finish_checkpoint(b, body).unwrap();
        let x = chain.summary(h).unwrap();
        let y = extension.summary(h).unwrap();
        assert_ne!(x["signers"], y["signers"]);
        assert_eq!(x["stateRoot"], y["stateRoot"]);
        assert_eq!(x["ledger"], y["ledger"]);
    }
    let before = &chain.state(31).unwrap().ledger;
    let after = &chain.state(32).unwrap().ledger;
    let free = |s: &silt_runtime::Status, signer: &Signer| {
        s.balances
            .iter()
            .find(|r| r.0 == signer.account())
            .unwrap()
            .1
    };
    let unit = (silt_runtime::INITIAL_SUBSIDY + silt_runtime::BASE_FEE) / 5;
    assert_eq!(after.profile_version, 8);
    assert_eq!(free(after, &voters[0]) - free(before, &voters[0]), unit);
    assert_eq!(free(after, &voters[3]) - free(before, &voters[3]), unit);
    assert_eq!(
        free(after, &voters[1]) - free(before, &voters[1]),
        2 * unit - silt_runtime::BASE_FEE - 10
    );
}
