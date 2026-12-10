#!/usr/bin/env python3
"""check.py URL: offences, pending slashes and One's stake (no double-sign must ever show)."""
import sys
from substrateinterface import Keypair, SubstrateInterface
s = SubstrateInterface(url=sys.argv[1])
one = Keypair.create_from_uri("//One").ss58_address
reports = list(s.query_map("Offences", "Reports"))
slashes = [(k.value, v.value) for k, v in s.query_map("Staking", "UnappliedSlashes") if v.value]
ledger = s.query("Staking", "Ledger", [one]).value
print(f"offence reports: {len(reports)}; unapplied slashes: {slashes}; One active: {ledger['active']}")
print("validators:", s.query("Session", "Validators").value, "era:", s.query("Staking", "ActiveEra").value)
sys.exit(1 if reports or slashes else 0)
