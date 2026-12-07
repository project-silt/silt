"""Create a disposable NPoS localnet with four elected validators and one funded wallet."""
from contextlib import contextmanager, ExitStack
import hashlib
import itertools
import json
import secrets
import socket
import subprocess
import sys

from sdk_docker import Node, boot_network, common_hash, docker, parallel, submit_bonds, wait
from sdk_graded_work import ROOT
from sdk_wallet import Chain, require
from silt_cli_status import consensus, status


@contextmanager
def launch_funded_localnet(home, image, wallet, *, expected_version, before_election=None, after_election=None,
                          scheduled_upgrade=None, genesis_image=None, node_log=None, tcp_retry_cap_ms=None):
    home.mkdir(mode=0o700, parents=True)
    image = docker("image", "inspect", "--format", "{{.Id}}", image)
    genesis_image = docker("image", "inspect", "--format", "{{.Id}}", genesis_image) if genesis_image else image
    parameters = json.loads((ROOT / "packages/silt-testnet/sdk-testnet-spec.json").read_text())
    parameters.update(difficulty=600_000, min_launch_validators=4)
    if before_election:
        # Leave enough mined blocks for separate signed transactions to
        # propagate before the first committee can be fixed.
        parameters.update(difficulty=3_000_000, bootstrap_height=44, snapshot_height=48, pow_blocks=56)
    if scheduled_upgrade is not None:
        parameters["scheduled_upgrade"] = scheduled_upgrade
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    raw = home / "raw.json"
    raw.write_text(docker("run", "--pull=never", "--rm", "--network", "none", "-i", genesis_image,
                          "silt-sdk-node", "build-spec", "--parameters", "/dev/stdin", "--runtime-wasm",
                          "/usr/local/share/silt/runtime.wasm", input_text=json.dumps(parameters)) + "\n")
    run = "silt-funded-" + secrets.token_hex(6)
    label = "org.silt.localnet.run=" + run
    with ExitStack() as stack:
        networks, subnets = boot_network(stack, run, label, publish_observer=True)
        nodes = [Node(i, run, image, stack, networks, subnets, raw, label,
                      observer_port=port if i == 4 else None, tcp_retry_cap_ms=tcp_retry_cap_ms) for i in range(5)]
        for node in nodes:
            node.log_filter = node_log
        operators, observer = nodes[:4], nodes[4]
        parallel(nodes, lambda n: n.start())
        genesis = common_hash(nodes, 0)
        require(genesis, "all five nodes must share genesis")
        chain = Chain(str(wallet), observer.endpoint, genesis)
        require(chain.call("state_getRuntimeVersion", genesis)["specVersion"] == expected_version and
                status(chain, None)["minimumLaunchValidators"] == 4,
                f"expected runtime v{expected_version} with four founding validators")
        for node in nodes:
            node.genesis = genesis
            node.peers = [p for p in nodes if p is not node]
        parallel(nodes, lambda n: n.restart())
        wait("five connected peers", lambda: all(n.rpc("system_health")["peers"] >= 4 for n in nodes))
        for i, node in enumerate(operators, 1):
            node.restart(i * 3)
            wait("operator mined spendable SILT", lambda: common_hash(nodes, i * 3))
        preview = (lambda: before_election(chain, nodes)) if before_election else None
        election = submit_bonds(operators, parameters["min_self_bond"], preview,
                                election_height=parameters["bootstrap_height"])
        first = election["height"]
        require(common_hash(nodes, first) == election["hash"], "observer did not see the elected committee")
        state = consensus(chain, election["hash"])
        terminal = state["terminalMiningHeight"]
        require(first == parameters["bootstrap_height"] and terminal == parameters["pow_blocks"],
                "unexpected handoff schedule on the short localnet")
        if after_election:
            after_election(chain, nodes)
        for node in nodes:
            node.anchor = f"{first}:{election['hash']}"
        parallel(nodes, lambda n: n.restart(terminal if n is operators[0] else None))
        wait("all five finalized the first staking block",
             lambda: min(parallel(nodes, lambda n: n.final())) >= terminal + 1, 240)
        staked = common_hash(nodes, terminal + 1)
        expected = {n.account: parameters["min_self_bond"] for n in operators}
        active = consensus(chain, staked)
        require(staked and active["pos"] and active["committee"] == expected,
                "four funded validators required at the first finalized NPoS block")
        launch = dict(genesis=genesis, rawSpecSha256=hashlib.sha256(raw.read_bytes()).hexdigest(),
                      minimumLaunchValidators=4, minimumSigners=active["minSigners"], electionHeight=first,
                      electionHash=election["hash"], electedStakeGrains=expected, finalMiningHeight=terminal,
                      firstStakingHeight=terminal + 1, firstStakingHash=staked, agreeingNodes=len(nodes))
        print(f"Fresh v{expected_version} genesis {genesis}. Four elected validators and the observer finalized block {terminal + 1}.",
              flush=True)
        owner = json.loads(subprocess.check_output([sys.executable, ROOT / "substrate/clients/siltcli",
                            "--json", "--home", home / "wallets", "--wallet-bin", wallet, "wallet", "create", "--unencrypted"],
                           text=True))
        miner = operators[0]
        transfer = {"Transfer": {"to": list(bytes.fromhex(owner["account"])), "amount": 2_000_000_000}}
        height, block = chain.head()
        account = list(bytes.fromhex(miner.account))
        nonce = chain.query({"Account": {"account": account}}, block)["nonce"]
        signed = miner.sign(transfer, nonce)
        chain.submit(signed)
        funded = chain.wait(signed, height, parent=block)
        require(funded["receipt"] and funded["receipt"]["error"] is None,
                "could not fund the independent subnet owner from mined SILT")

        indices = itertools.count(len(nodes))

        def start_archive_observer(peer_image=None):
            peer = Node(next(indices), run, peer_image or image, stack, networks, subnets, raw, label)
            peer.genesis, peer.anchor, peer.peers = genesis, observer.anchor, nodes
            return peer.start()

        yield chain, owner, dict(image=image, genesisImage=genesis_image, launch=launch,
                                 validators=operators, observer=observer, startArchiveObserver=start_archive_observer)
