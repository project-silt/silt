"""Verify two Silt SDK versions reconnect and import one another's mined blocks in Docker."""

import argparse
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import secrets
import tempfile

from sdk_docker import ROOT, Node, boot_network, common_hash, docker, parallel, wait


def raw_spec(image, params):
    return (
        docker(
            "run",
            "--rm",
            "--network",
            "none",
            "--mount",
            f"type=bind,source={params},target=/parameters.json,readonly",
            image,
            "silt-sdk-node",
            "build-spec",
            "--parameters",
            "/parameters.json",
            "--runtime-wasm",
            "/usr/local/share/silt/runtime.wasm",
        )
        + "\n"
    )


def verify(original, candidate, params, temporary):
    if original == candidate:
        raise ValueError("Select two different SDK image IDs.")
    first = raw_spec(original, params)
    if first != raw_spec(candidate, params):
        raise ValueError("The images generated different genesis specs. Choose compatible images.")
    raw = temporary / "raw.json"
    raw.write_text(first)
    name = "silt-interop-" + secrets.token_hex(5)
    label = "org.silt.localnet.run=" + name
    with ExitStack() as stack:
        networks, subnets = boot_network(stack, name, label)
        old = Node(0, name, original, stack, networks, subnets, raw, label)
        new = Node(2, name, candidate, stack, networks, subnets, raw, label)
        peers = [old, new]
        parallel(peers, lambda node: node.start())
        genesis = common_hash(peers, 0)
        if not genesis:
            raise ValueError("The two peers started on different genesis blocks.")
        for node, other in ((old, new), (new, old)):
            node.peers = [other]
            node.genesis = genesis
        parallel(peers, lambda node: node.restart())

        def connected():
            reports = parallel(peers, lambda node: node.rpc("system_peers"))
            return all(
                any(peer["peerId"] == other.id for peer in report)
                for report, other in zip(reports, (new, old))
            )

        wait("both peer identities visible", connected, 120)
        old.restart(1)
        wait("original reconnected to candidate", connected, 120)
        one = wait("candidate imported original's mined block", lambda: common_hash(peers, 1), 240)
        new.restart(2)
        wait("candidate reconnected to original", connected, 120)
        two = wait("original imported candidate's mined block", lambda: common_hash(peers, 2), 240)
        if one == two or old.id == new.id:
            raise ValueError("Expected distinct peer identities and successive blocks.")
        return {
            "genesis": genesis,
            "rawSpecSha256": hashlib.sha256(raw.read_bytes()).hexdigest(),
            "baselineImage": original,
            "candidateImage": candidate,
            "baselinePeerId": old.id,
            "candidatePeerId": new.id,
            "bothPeersReportedCounterpart": True,
            "bothIndividuallyRestartedAndReconnected": True,
            "originalMinedCandidateImported1": one,
            "candidateMinedOriginalImported2": two,
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--original", required=True)
    parser.add_argument("--candidate", required=True)
    parser.add_argument(
        "--parameters", type=Path, default=ROOT / "packages/silt-testnet/sdk-testnet-spec.json"
    )
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.output.exists():
        parser.error("Select a new output filename.")
    baseline, candidate = [
        docker("image", "inspect", "--format", "{{.Id}}", name) for name in [args.original, args.candidate]
    ]
    with tempfile.TemporaryDirectory(prefix="silt-mixed-peers-") as tmp:
        report = verify(baseline, candidate, args.parameters.resolve(), Path(tmp))
    with args.output.open("x") as out:
        json.dump(report, out, indent=2)
        out.write("\n")
    print("Both peers reconnected and imported one another's block.", flush=True)


if __name__ == "__main__":
    main()
