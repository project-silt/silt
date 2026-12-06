"""Exercise the public subnet CLI parser and the wallet's pre-signing boundary."""
import contextlib
import io
import sys
import unittest
from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path
from unittest.mock import Mock, patch

CLIENTS = Path(__file__).resolve().parents[1] / "substrate/clients"
sys.path.insert(0, str(CLIENTS))
import sdk_wallet
import silt_subnet

loader = SourceFileLoader("subnet_test_cli", str(CLIENTS / "siltcli"))
cli = module_from_spec(spec_from_loader(loader.name, loader))
loader.exec_module(cli)


class SubnetCliTests(unittest.TestCase):
    def setUp(self):
        self.chain = Mock()
        self.chain.head.return_value = (20, "finalized")
        self.chain.call.return_value = {"specName": "silt-sdk", "specVersion": 11, "transactionVersion": 1}
        self.chain.account.return_value = [7] * 32
        self.chain.query.return_value = {"max_take": 11796}

    def args(self, text):
        with patch.object(sys, "argv", ["siltcli", "subnet", *text.split()]):
            return cli.parse_args()

    def command(self, text):
        silt_subnet.run(self.args(text), self.chain, own="holder", key="wallet.key")
        return self.chain.send.call_args.args[1]["Paid"]

    def test_same_subnet_move_preserves_full_redemption_and_protects_partial_share_rounding(self):
        self.chain.call.return_value = {"specName": "silt-pq", "specVersion": 36}
        keys = {"A": [1] * 32, "B": [2] * 32}
        self.chain.account.side_effect = keys.__getitem__
        def query(req, block):
            if req == "Supply":
                return {"fee": 1}
            if "Neurons" in req:
                return [{"account": k, "hotkey": k} for k in keys.values()]
            if "SubnetPosition" in req:
                return {"stake": 10, "max_partial": 8}
            if "Account" in req:
                return {"free": 1}
            self.fail(str(req))
        self.chain.query.side_effect = query
        flags = ["stake", "move", "--origin-netuid", "1", "--dest-netuid", "1", "--origin-hotkey", "A",
                 "--dest-hotkey", "B", "--amount-alpha"]
        def action(value):
            args = cli.parse_args([*flags, value])
            with patch("silt_subtensor.resolve", return_value=(list(b"VEC"), 1)):
                result = silt_subnet.run(args, self.chain, own="03" * 32, review=lambda call, snapshot: call)
                return result["Paid"]["call"]["Delegation"]["Switch"]
        self.assertEqual(action("0.000000008")["amount"], 8)
        with self.assertRaisesRegex(ValueError, "partial move"):
            action("0.000000009")
        self.assertEqual(action("0.000000010")["amount"], 10)
        self.assertIsNone(action("all")["amount"])

    def test_empty_subnet_page_reports_finalized_height(self):
        self.chain.call.return_value["specVersion"] = 16
        self.chain.query.return_value = {"ids": [], "next_after": None}
        args = self.args("list")
        result = silt_subnet.run(args, self.chain)
        self.assertEqual(silt_subnet.format_result(args, result), "No subnets on this page at finalized block 20.")

    def test_owner_minimum_grading_coverage_preserves_other_limits_and_checks_bounds(self):
        owner = [3] * 32
        active = {"min_allowed_weights": 2, "max_weights_limit": 43000, "weights_rate_limit": 8}
        state = {"SubnetSymbol": list(b"SCI"), "Subnet": {"subnet": {"owner": owner, "fixed": False, "version": 4}},
                 "GradePolicy": {"active": active, "pending": None}}
        self.chain.call.return_value = {"specName": "silt-pq", "specVersion": 36}
        self.chain.query.side_effect = lambda q, at: state[next(iter(q))]
        name = "min_allowed_weights"
        args = cli.parse_args(["sudo", "set", "--netuid", "1", "--name", name, "--value", "3"])
        def run():
            return silt_subnet.run(args, self.chain, own=bytes(owner).hex(), review=lambda action, at: action)
        self.assertEqual(run()["Paid"]["call"]["Epoch"]["ScheduleGradePolicy"]["limits"], {**active, name: 3})
        for args.value, error in ((65536, "must be between"), (active[name], "already has that value")):
            with self.assertRaisesRegex(ValueError, error):
                run()

    def test_v42_owner_epoch_setters_preserve_configuration_and_pending_edits(self):
        owner = [3] * 32
        config = dict(mode="Yuma", tempo=10, permits=3, kappa=32768, activity_cutoff=90,
                      bonds_moving_average=810000, bonds_penalty=62000)
        epoch = dict(config=config, pending=None)
        state = {"SubnetSymbol": list(b"SCI"), "Subnet": {"subnet": dict(owner=owner, fixed=False, version=5)},
                 "SubnetEpoch": epoch}
        runtime = {"specName": "silt-scp-lab", "specVersion": 42}
        self.chain.call.return_value = runtime
        self.chain.query.side_effect = lambda q, at: state[next(iter(q))]
        def edit(name, value):
            args = cli.parse_args(["sudo","set","--netuid","1","--name",name,"--value",str(value)])
            action = silt_subnet.run(args, self.chain, own=bytes(owner).hex(), review=lambda action, at: action)
            return action["Paid"]["call"]["Epoch"]["ScheduleConfig"]
        for name, field, good, bad in (("kappa", "kappa", 1, 0), ("activity_cutoff", "activity_cutoff", 10, 9),
                                       ("bonds_moving_avg", "bonds_moving_average", 999999, 1000000),
                                       ("bonds_penalty", "bonds_penalty", 65535, 65536)):
            with self.subTest(name=name):
                write = edit(name, good)
                self.assertEqual(write["version"], 5)
                self.assertEqual(write["config"], {**config, field: good})
                with self.assertRaisesRegex(ValueError, "must be between"):
                    edit(name, bad)
        epoch["pending"] = {"config": {**config, "tempo": 20}}
        with self.assertRaisesRegex(ValueError, "pending epoch"):
            edit("kappa", 4)
        epoch["pending"] = None
        runtime["specVersion"] = 41
        with self.assertRaisesRegex(ValueError, "v42"):
            edit("kappa", 4)
        self.chain.send.assert_not_called()

    def test_canonical_weight_limits_reject_owner_edits_before_selecting_a_wallet(self):
        for family in ("sudo", "hparams"):
            for name in ("max_weights_limit", "weights_rate_limit"):
                args = cli.parse_args([family, "get", "--netuid", "1", "--name", name])
                self.assertEqual(args.name, name)
                output = io.StringIO()
                with self.assertRaises(SystemExit) as caught, contextlib.redirect_stderr(output):
                    cli.parse_args([family, "set", "--netuid", "1", "--name", name, "--value", "7"])
                self.assertEqual(caught.exception.code, 2)
                self.assertIn(f"owner-unsettable hyperparameter {name!r}", output.getvalue())
        self.chain.assert_not_called()

    def test_v35_default_and_named_registration_use_the_selected_public_hotkey(self):
        self.chain.call.return_value = {"specName": "silt-pq", "specVersion": 35}
        self.chain.query.return_value = {"next_registration": 1_000_000_000}
        for words,variant in ((["subnets","create"],"RegisterNetwork"),
                              (["tx","register-subnet","SCI","--tempo","8"],"RegisterNamedNetwork")):
            with self.subTest(words=words), patch.object(silt_subnet, "uid_limits", return_value={"yuma":{"permits":64}}):
                args = cli.parse_args(words)
                args.owner_hotkey_address = "public-only"
                action, snapshot = silt_subnet.run(args,self.chain, review=lambda action, at: (action, at))
                fields = action["Paid"]["call"]["Subnet"][variant]
                self.assertEqual((fields["hotkey"], fields["max_burn"], snapshot), ([7]*32, 10**9, (20,"finalized")))
                if variant == "RegisterNamedNetwork":
                    self.assertEqual((bytes(fields["id"]), fields["rules"]["policy"]["Epoch"]["config"]["tempo"]), (b"SCI",8))
        self.chain.send.assert_not_called()

    def test_identity_byte_limits_and_preserved_fields(self):
        args = cli.parse_args(["sudo","set-identity","--netuid","1","--description","", "--name","é"*128])
        previous = {"subnet_url":list(b"https://example.org"), "description":list(b"old"), "additional":[255]}
        fields = silt_subnet.identity_payload(args, previous)
        self.assertEqual((len(fields["subnet_name"]),fields["description"],fields["additional"]),(256,[],[255]))
        self.assertEqual(fields["subnet_url"],previous["subnet_url"])
        args.subnet_name += "é"
        with self.assertRaisesRegex(ValueError, "256-byte"):
            silt_subnet.identity_payload(args, previous)

    def test_raw_schedule_uses_storage_defaults_only_for_the_public_query(self):
        self.chain.call.return_value = {"specName": "silt-pq", "specVersion": 36}
        self.chain.query.return_value = None
        for verb in ("subnet-start-schedule", "subnet_start_schedule"):
            args = cli.parse_args(["query", verb, "--netuid", "65000"])
            result = silt_subnet.run(args, self.chain)
            self.assertEqual(result, {"netuid": 65000, "registered_at": 0, "earliest_start_block": 0,
                                      "start_call_delay": 0, "current_block": 20})
            self.assertIn("No subnet registration", silt_subnet.format_result(args, result))
        with self.assertRaisesRegex(ValueError, "unknown subnet"):
            silt_subnet.run(cli.parse_args(["sudo", "check-start", "--netuid", "65000"]), self.chain)

    def test_token_symbol_query_reads_every_page_and_keeps_native_u64_netuids(self):
        self.chain.call.return_value = {"specName": "silt-pq", "specVersion": 36}
        def pages(call, block, store, prefix):
            self.assertEqual((block, store), ("finalized", "SiltSubnets.Symbols"))
            for uid, symbol in ((66001, b"SN-66001"), (1, b"SCI")):
                yield [(prefix + "ab" * 8 + uid.to_bytes(8, "little").hex(),
                        "0x" + (bytes([4 * len(symbol)]) + symbol).hex())]
        with patch("silt_subtensor.iter_storage_pages", side_effect=pages):
            args = cli.parse_args(["query", "token_symbols"])
            result = silt_subnet.run(args, self.chain)
            self.assertEqual(list(result.items()), [(0, "SILT"), (1, "SCI"), (66001, "SN-66001")])
            self.assertIn("66001  SN-66001", silt_subnet.format_result(args, result))

    def test_activation_preflight_rejects_wrong_signer_legacy_and_duplicate(self):
        self.chain.call.return_value = {"specName":"silt-pq","specVersion":35,"transactionVersion":1}
        action = {"Paid":{"fee":"Native","call":{"Subnet":{"StartCall":{"netuid":1}}}}}
        actor = [1]*32
        schedule = dict(owner=actor,legacy=False,first_emission_block=None,earliest_start_block=21)
        def prepare(**changes):
            self.chain.query.side_effect = lambda query,block: (
                {"fee":1} if query == "Supply" else {"free":5,"nonce":2} if "Account" in query else {**schedule,**changes})
            return sdk_wallet.Chain.prepare(self.chain,None,action,identity={"account":bytes(actor).hex()})
        self.assertEqual(prepare()["start_schedule"],schedule)
        for change,message in ((dict(owner=[2]*32),"only the subnet owner"),(dict(legacy=True),"legacy"),
                               (dict(first_emission_block=20),"already started"),(dict(earliest_start_block=22),"block 22")):
            with self.subTest(change=change), self.assertRaisesRegex(ValueError,message):
                prepare(**change)

    def test_tls_and_metrics_commands_bind_work_endpoint_fields(self):
        self.chain.call.return_value = {"specName":"silt-pq","specVersion":36}
        self.chain.query.return_value = list(b"SCI")
        for verb, name, extra in (("serve-axon-tls","ServeAxonTls",["--certificate","0x010203"]),
                                  ("serve-prometheus","ServePrometheus",[])):
            args = cli.parse_args(["tx",verb,"--netuid","1","--ip","192.0.2.10","--port","8091",*extra])
            action = silt_subnet.run(args,self.chain,review=lambda action, _:action)
            fields=action["Paid"]["call"]["Epoch"][name]
            ep=fields["endpoint"] if name == "ServeAxonTls" else fields
            self.assertEqual((ep["ip"][-4:],ep["version"],ep["port"]),([192,0,2,10],1,8091))
            if extra:
                self.assertEqual(fields["certificate"],[1,2,3])
                args.certificate = "0x123"
                with self.assertRaisesRegex(ValueError, "algorithm byte"):
                    silt_subnet.run(args,self.chain,review=lambda *_: self.fail("invalid certificate sent"))

    def test_policy_reads_do_not_report_defaults_for_an_unknown_ticker(self):
        self.chain.call.return_value["specVersion"] = 18
        self.chain.query.return_value = None
        with self.assertRaisesRegex(ValueError, "unknown subnet TYPO"):
            silt_subnet.run(self.args("weights-version TYPO"), self.chain)
        self.chain.query.assert_called_once_with({"Netuid": {"asset": list(b"TYPO")}}, "finalized")

    def test_child_assignments_accept_ticker_or_netuid_and_can_be_cleared(self):
        self.chain.call.return_value["specVersion"] = 18
        self.chain.query.return_value = list(b"SCI")
        self.chain.account.side_effect = {"parent": [1] * 32, "child": [2] * 32}.__getitem__
        expected = {"asset": list(b"SCI"), "operator": [1] * 32,
                    "children": [[(2**64 - 1) // 4, [2] * 32]]}
        for assignment in ("SCI parent child=25", "--netuid 1 parent child=25", "parent child=25 --netuid 1"):
            with self.subTest(assignment=assignment):
                call = self.command("set-children " + assignment)["call"]
                self.assertEqual(call, {"Epoch": {"SetChildren": expected}})
        cleared = self.command("set-children --netuid 1 parent")["call"]
        self.assertEqual(cleared["Epoch"]["SetChildren"]["children"], [])
        self.chain.send.reset_mock()
        with self.assertRaisesRegex(ValueError, "percentage"):
            self.command("set-children SCI parent child=abc")
        self.chain.send.assert_not_called()

    def test_free_alpha_balance_uses_the_finalized_block_and_never_signs(self):
        for option, expected in (("", "own"), (" --address public", "public")):
            with self.subTest(option=option):
                self.chain.query.return_value = {"balance": 7, "registered_miner": True}
                args = self.args("balance SCI" + option)
                result = silt_subnet.run(args, self.chain, own="own")
                self.chain.account.assert_called_with(expected)
                self.chain.query.assert_called_with({"Holding": {"asset": list(b"SCI"), "account": [7] * 32}}, "finalized")
                self.assertEqual(result, {"height": 20, "block": "finalized", "balance": 7})
                self.assertIn("0.000000007 SCI", silt_subnet.format_result(args, result))
                self.chain.send.assert_not_called()

    def test_custody_handover_commands_keep_stable_operator_and_distinct_consent(self):
        self.chain.call.return_value["specVersion"] = 30
        with self.assertRaisesRegex(ValueError, "v31"):
            self.command("accept-custody SCI --from old")
        self.chain.call.return_value["specVersion"] = 31
        self.chain.account.side_effect = lambda value: {"old": [1]*32, "new": [2]*32, "uid": [3]*32}[value]
        base = dict(asset=list(b"SCI"), role={"Operator": [3]*32})
        offer = self.command("offer-custody SCI --to new --operator uid")
        self.assertEqual(offer["call"], {"Custody": {"Offer": dict(base, successor=[2]*32)}})
        accept = self.command("accept-custody SCI --from old --operator uid")
        self.assertEqual(accept["call"], {"Custody": {"Accept": dict(base, previous=[1]*32)}})
        self.assertEqual(self.command("cancel-custody SCI")["call"],
                         {"Custody": {"Cancel": dict(asset=list(b"SCI"), role="SubnetOwner")}})
        self.assertEqual(self.command("transfer-alpha SCI 0.000000001 --to new")["call"],
                         {"Subnet": {"Transfer": dict(id=list(b"SCI"), amount=1, to=[2]*32)}})

    def test_roster_policy_and_atomic_claim_encode_explicit_price_and_permission(self):
        self.chain.call.return_value["specVersion"] = 17
        with self.assertRaisesRegex(ValueError, "v18"):
            self.command("claim-uid SCI")
        self.chain.call.return_value["specVersion"] = 18
        self.chain.query.return_value = {"subnet": {"version": 4}}
        call = self.command("claim-uid SCI --max-admission 0.01")["call"]["Subnet"]["RegisterUid"]
        self.assertEqual(call, {"id": list(b"SCI"), "version": 4, "proof_nonce": None,
                                "coldkey": None, "max_admission": 10_000_000})
        self.assertEqual(call, self.command("register SCI --max-admission 0.01")["call"]["Subnet"]["RegisterUid"])
        self.assertEqual(self.command("claim-uid SCI")["call"]["Subnet"]["RegisterUid"]["max_admission"], 0)
        policy = self.command("set-roster-policy SCI --capacity 16 --when-full replace "
                              "--immunity-blocks 14 --min-nonimmune 3 --protect-owner-uids 2")["call"]["Epoch"]["SetRosterPolicy"]
        self.assertEqual(policy["policy"], {"capacity": 16, "replacement":
                         {"owner_protected": 2, "immunity_blocks": 14, "min_nonimmune": 3}})
        with self.assertRaisesRegex(ValueError, "require --when-full replace"):
            self.command("set-roster-policy SCI --when-full wait --immunity-blocks 5")

    def test_burn_weights_and_return_to_grading(self):
        for version in (11, 14):
            self.chain.call.return_value["specVersion"] = version
            with self.assertRaisesRegex(ValueError, "runtime v15"):
                self.command("weights SCI burn=100")
            self.chain.send.assert_not_called()
        self.chain.call.return_value["specVersion"] = 15
        self.chain.query.return_value = {"subnet":{"issued":0, "rules":{"policy":{"Epoch":{"config":{"mode":"Yuma"}}}}}}
        with self.assertRaisesRegex(ValueError, "fair-launch bootstrap"):
            self.command("weights SCI burn=100")
        self.chain.send.assert_not_called()
        self.chain.query.return_value["subnet"]["issued"] = 42
        for text, expected in (("burn=100", [(65535,100)]), ("burn=1,2=3", [(2,3),(65535,1)]),
                               ("0=25,2=75", [(0,25),(2,75)])):
            call = self.command("weights SCI " + text)["call"]["Epoch"]["SetWeights"]
            self.assertEqual(call, {"asset": list(b"SCI"), "weights": expected})
        for invalid in ("burn=1,burn=2", "65535=100", "burn=65536", "burn=-1", "burn", "1=1,1=2"):
            with self.subTest(invalid=invalid), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                self.args("weights SCI " + invalid)

    def test_settlement_checks_the_next_block_before_signing(self):
        self.chain.query.return_value = {"through": 18, "config": {"tempo": 5}}
        with self.assertRaisesRegex(ValueError, "epoch is not due until block 23"):
            self.command("settle SCI")
        self.chain.query.assert_called_with({"SubnetEpoch": {"asset": list(b"SCI")}}, "finalized")
        self.chain.send.assert_not_called()
        self.chain.head.return_value = (22, "new-finalized")
        self.assertEqual(self.command("settle SCI")["call"], {"Epoch": {"Settle": {"asset": list(b"SCI")}}})

    def test_registration_preflight_accounts_for_each_fee_source_and_historical_quotes(self):
        actor = [1] * 32
        grant_hash = "ab" * 32
        book = {"Book": {"asset": list(b"ALPHA"), "min_price": 2, "max_tokens": 4,
                         "valid_until": 50, "max_change": None}}
        grant = {"Grant": {"sponsor": [8] * 32}}
        def preview(free, fee, cap=10, supply=None):
            def query(request, block):
                self.assertEqual(block, "finalized")
                if request == "Supply":
                    return {"fee": 3, "next_registration": 10} if supply is None else supply
                return {"Account": {"nonce": 0, "free": free}, "Grant": [bytes.fromhex(grant_hash), 30],
                        "FeeQuote": {"tokens_sold": 2, "native_change": 4}, "Holding": {"balance": 2}}[next(iter(request))]
            self.chain.query.side_effect = query
            with patch("sdk_wallet.local", return_value=grant_hash):
                return sdk_wallet.Chain.prepare(self.chain, None, {"Paid": {"fee": fee, "call": {
                    "Subnet": {"Register": {"max_burn": cap}}}}}, identity={"account": bytes(actor).hex()})
        for fee, cash in (("Native", 13), (grant, 10), (book, 6)):
            with self.subTest(fee=fee):
                preview(cash, fee)
                with self.assertRaisesRegex(ValueError, "registration burn"):
                    preview(cash - 1, fee)
                with self.assertRaisesRegex(ValueError, "maximum burn"):
                    preview(cash, fee, cap=9)
        for historical in ({"fee": 3}, {"fee": 3, "next_registration": None}):
            preview(3, "Native", supply=historical)

    def test_epoch_displays_and_reconciles_burn_target(self):
        self.chain.call.return_value["specVersion"] = 15
        state = {"config": {"mode":"Yuma","tempo":8}, "through":40,
                 "members":[{"account":[7]*32, "permitted":True, "weights":[[65535,65535]]}]}
        burn = {"issued":2_000_000_000, "burned":820_000_000, "last_burn":820_000_000,
                "circulating":1_180_000_000}
        self.chain.query.side_effect = [{"subnet": {}}, state, burn]
        args = self.args("epoch SCI")
        result = silt_subnet.run(args, self.chain)
        self.assertEqual(result["burn"], burn)
        self.assertEqual(self.chain.query.call_args_list[-1].args, ({"SubnetBurn":{"asset":list(b"SCI")}}, "finalized"))
        with patch("silt_subnet.local", return_value={"address":"public"}):
            text = silt_subnet.format_result(args, result)
        for part in ("Weights burn=65535", "last epoch: 0.82 SCI", "Total burned: 0.82 SCI", "Circulating: 1.18 SCI"):
            self.assertIn(part, text)

    def burn_session(self, *, end, manual=None, null=False, stale_preview=False, as_burn=False,
                     linked=False, reveal_period=0):
        chain = Mock()
        actor = [8] * 32
        chain.account.return_value = actor
        operator = [9] * 32 if linked else actor
        chain.call.return_value = {"specName":"silt-sdk", "specVersion":16 if linked else 15}
        h, updated = 9, 7
        weights = [[65535,65535]] if as_burn else [[1,65535]]
        sends = []
        def head():
            nonlocal h, updated, weights
            h += 1
            if h == manual:
                updated, weights = h, [[1,65535]]
            return h, str(h)
        def query(_q, at):
            self.assertEqual(at, str(h))
            if "Subnet" in _q:
                return {"subnet":{"issued":100,"rules":{"policy":{"Epoch":{"config":{"mode":"Yuma"}}}}}}
            if "Neurons" in _q:
                return [{"hotkey":actor, "account":operator}]
            if "WeightsVersion" in _q:
                return {"minimum":0,"pending":None}
            if "WeightCommitments" in _q:
                self.assertEqual(_q["WeightCommitments"]["validator"], actor)
                return {"policy":{"period":reveal_period}, "commits":[]}
            return {"members":[{"account":operator, "updated":updated, "registered":3, "weights":weights, "permitted":True}],
                    "config":{"activity_cutoff":6,"mode":"Null" if null else "Yuma"}}
        def preview(_key, action):
            self.assertEqual(action["Paid"]["call"]["Epoch"]["SetWeights"]["weights"], [(65535,65535)])
            return {"account":actor, "block":str(h + int(stale_preview and h == 10)), "action":action}
        def send(_key, _action, quote):
            nonlocal updated, weights
            self.assertEqual(quote["block"], str(h))
            updated, weights = h+1, [[65535,65535]]
            sends.append(h+1)
            return {"block":f"b{updated}","height":updated,"tx_id":f"tx{updated}","receipt":{"fee":1_000_000}}
        chain.head.side_effect = head
        chain.query.side_effect = query
        chain.prepare.side_effect = preview
        chain.send_prepared.side_effect = send
        result = silt_subnet.run(self.args(f"burn SCI --until-block {end} --json"), chain, "public", "wallet.key")
        return result, sends

    def test_burn_renews_only_until_an_existing_row_covers_the_deadline(self):
        result, sends = self.burn_session(end=22)
        self.assertEqual(sends, [11,15,19])
        self.assertEqual(result["reason"], "until_block")
        self.assertEqual(result["fees_paid"], 3_000_000)
        self.assertEqual([tx["height"] for tx in result["transactions"]], sends)
        self.assertEqual(self.burn_session(end=17)[1], [11])
        self.assertEqual(self.burn_session(end=26, null=True, as_burn=True)[1], [])

    def test_linked_validator_runs_burn_only_on_public_weight_subnets(self):
        self.assertEqual(self.burn_session(end=17, linked=True)[1], [11])
        with self.assertRaisesRegex(ValueError, "use commit/reveal"):
            self.burn_session(end=17, linked=True, reveal_period=1)

    def test_burn_stops_for_grading_without_overwriting_it_with_a_newer_nonce(self):
        result, sends = self.burn_session(end=30, manual=15)
        self.assertEqual((result["reason"], sends), ("grading_resumed", [11,15]))
        # A newer grade at the block used by preflight must not be overwritten.
        result, sends = self.burn_session(end=30, manual=11, stale_preview=True)
        self.assertEqual((result["reason"], sends), ("grading_resumed", []))
        result, sends = self.burn_session(end=30, manual=12, null=True, as_burn=True)
        self.assertEqual((result["reason"], sends), ("grading_resumed", []))

    def test_create_and_malformed_config_before_signature(self):
        action = self.command("create SCI --tempo 18 --max-burn 1.1 --lot-grains 10 --fixed")
        reg = action["call"]["Subnet"]["Register"]
        self.assertEqual(reg["id"], list(b"SCI"))
        self.assertEqual(reg["max_burn"], 1_100_000_000)
        self.assertEqual(reg["rules"]["split"], {"miner": 4100, "owner": 1800, "reviewers": 4100})
        self.assertEqual(reg["rules"]["policy"]["Epoch"]["config"]["mode"], "Yuma")
        self.assertTrue(reg["fixed"])
        for bad in ("--permits 33", "--tempo 0", "--owner-percent 70", "--lot-grains 7",
                    "--alpha-low 5000", "--mode YumaLiquid --alpha-low 99 --alpha-high 10000 "
                    "--steepness 5 --consensus-source Auto"):
            with self.subTest(bad=bad):
                self.chain.send.reset_mock()
                with self.assertRaises(ValueError):
                    self.command("create SCI --tempo 18 --max-burn 1.1 --lot-grains 10 " + bad)
                self.chain.send.assert_not_called()

    def test_owner_review_caps_the_burn_at_its_finalized_quote(self):
        args = self.args("create SCI")
        def query(request, block):
            self.assertEqual(block, "finalized")
            self.assertEqual(request, "Supply")
            return {"next_registration": 1_234_000_000}
        self.chain.query.side_effect = query
        with patch.object(silt_subnet, "uid_limits", return_value={"yuma": {"permits": 32}}):
            reg, snapshot = silt_subnet.run(args, self.chain, key="public",
                review=lambda tx, at: (tx["Paid"]["call"]["Subnet"]["Register"], at))
        self.assertEqual(snapshot, (20, "finalized"))
        self.assertEqual((reg["max_burn"], reg["lot_size"]), (1_234_000_000, 1))
        self.assertEqual(reg["rules"]["policy"]["Epoch"]["config"]["tempo"], 360)
        with self.assertRaisesRegex(ValueError, "unattended registration"):
            silt_subnet.run(args, self.chain, key="unused")
        self.chain.send.assert_not_called()

    def test_subnet_nomination_uses_token_and_atomic_conversion_is_explicit(self):
        asset = list(b"SCI")
        grant = self.command("stake SCI operator 0.125 --fee-grant sponsor")
        self.assertEqual(grant, {"fee": {"Grant": {"sponsor": [7] * 32}},
                                "call": {"Delegation": {"Stake": {"asset": asset, "validator": [7] * 32,
                                                                    "amount": 125_000_000}}}})
        bought = self.command("buy-stake SCI operator 0.125 --max-price 4 --max-spend 0.2")
        self.assertEqual(bought["call"]["Delegation"]["BuyAndStake"], {
            "asset": asset, "validator": [7] * 32, "amount": 125_000_000, "max_price": 4, "max_spend": 200_000_000})
        self.assertIsNone(self.command("withdraw SCI operator all")["call"]["Delegation"]["Withdraw"]["amount"])
        sold = self.command("withdraw-sell SCI operator 0.00000002 --min-price 9")
        self.assertEqual(sold["call"]["Delegation"]["WithdrawAndSell"]["min_price"], 9)
        self.chain.send.reset_mock()
        with self.assertRaises(ValueError):
            self.command("commission SCI 19")
        self.chain.send.assert_not_called()

    def test_signed_book_limits_and_wallet_rejects_stale_or_unfunded_fee_quote(self):
        paid = self.command("set-buy-plan SCI 10 --max-price 7 --max-spend 0.05 "
                            "--fee-book SCI --min-fee-price 2 --max-fee-tokens 0.000000003")
        self.assertEqual(paid["fee"]["Book"], {"asset": list(b"SCI"), "min_price": 2, "max_tokens": 3,
                                               "max_change": None, "valid_until": 52})
        self.assertEqual(paid["call"]["RewardBuy"]["Configure"]["bps"], 1000)
        self.chain.wallet = "silt-wallet"
        def query(what, _block):
            if what == "Supply":
                return {"fee": 1_000_000}
            if "Account" in what:
                return {"nonce": 1, "free": 0}
            if "Holding" in what:
                return {"balance": 2}
            return {"tokens_sold": 3, "native_change": 0}
        self.chain.query.side_effect = query
        with patch("sdk_wallet.local", return_value={"account": "01" * 32}):
            with self.assertRaisesRegex(ValueError, "fee quote exceeds"):
                sdk_wallet.Chain.prepare(self.chain, "wallet.key", {"Paid": paid})
        with self.assertRaisesRegex(ValueError, "positive"):
            self.command("set-buy-plan SCI 0 --max-price 7 --max-spend 0.05")
        for price in ("-1", "0", str(2**64)):
            with self.subTest(price=price), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                self.args("buy-stake SCI operator 1 --max-price " + price + " --max-spend 4")

    def test_staked_fee_uses_only_the_signed_position_and_quotes_net_and_gross(self):
        actor, validator, asset = [1] * 32, [7] * 32, list(b"SCI")
        flags = " --fee-from-stake --min-fee-price 2 --max-fee-tokens 0.000000003"
        fee = {"validator": validator, "limits": {"asset": asset, "min_price": 2, "max_tokens": 3,
                                                  "max_change": None, "valid_until": 52}}
        self.chain.wallet = "silt-wallet"
        claim = 10
        def query(what, block):
            self.assertEqual(block, "finalized")
            if what == "Supply":
                return {"fee": 5}
            if what == {"Account": {"account": actor}}:
                return {"nonce": 1, "free": 0}
            if what == {"FeeQuote": {"asset": asset, "payer": actor, "min_price": 2}}:
                return {"tokens_sold": 3, "native_change": 1}
            self.assertEqual(what, {"SubnetPosition": {"asset": asset, "holder": actor, "validator": validator}})
            return {"stake": claim, "max_partial": max(claim - 2, 0)}
        self.chain.query.side_effect = query
        with patch("sdk_wallet.local", return_value={"account": bytes(actor).hex()}):
            for requested, gross, net in (("all", 10, 7), ("0.000000005", 8, 5), ("0.000000007", 10, 7)):
                with self.subTest(requested=requested):
                    paid = self.command(f"withdraw SCI operator {requested}" + flags)
                    self.assertEqual(paid["fee"], {"StakedBook": fee})
                    preview = sdk_wallet.Chain.prepare(self.chain, "wallet.key", {"Paid": paid})
                    self.assertEqual(preview["withdrawal_quote"], {"asset": asset, "validator": validator,
                                     "redeemable": 10, "gross_redeemed": gross, "fee_tokens": 3, "net_received": net})
            for requested, error in (("0.000000006", "exhaust shares"), ("0.000000008", "withdrawal and fee exceed")):
                paid = self.command(f"withdraw SCI operator {requested}" + flags)
                with self.assertRaisesRegex(ValueError, error):
                    sdk_wallet.Chain.prepare(self.chain, "wallet.key", {"Paid": paid})
            claim = 3
            paid = self.command("withdraw SCI operator all" + flags)
            preview = sdk_wallet.Chain.prepare(self.chain, "wallet.key", {"Paid": paid})
            self.assertEqual(preview["withdrawal_quote"]["net_received"], 0)
            claim = 2
            with self.assertRaisesRegex(ValueError, "fee quote exceeds"):
                sdk_wallet.Chain.prepare(self.chain, "wallet.key", {"Paid": paid})

    def test_staked_fee_failures_and_flag_scope(self):
        flags = " --fee-from-stake --min-fee-price 2 --max-fee-tokens 0.000000003"
        self.chain.wallet = "silt-wallet"
        paid = self.command("withdraw SCI operator all" + flags)
        with self.assertRaisesRegex(ValueError, "requires --max-fee-tokens"):
            self.command("withdraw SCI operator all --fee-from-stake --min-fee-price 2")
        for bad in ("withdraw-sell SCI operator 1 --min-price 2" + flags, "withdraw SCI operator all" + flags + " --fee-book SCI",
                    "withdraw SCI operator all" + flags + " --fee-grant other", "stake SCI operator 1" + flags):
            with self.subTest(bad=bad), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                self.args(bad)
        def prepare(action, responses):
            self.chain.query.side_effect = [{"nonce": 1, "free": 0}, {"fee": 5}, *responses]
            return sdk_wallet.Chain.prepare(self.chain, "key", {"Paid": action})
        with patch("sdk_wallet.local", return_value={"account": "01" * 32}):
            with self.assertRaisesRegex(ValueError, "insufficient funded bids"):
                prepare(paid, [ValueError("insufficient funded bids")])
            for q in ({"tokens_sold": 4, "native_change": 0}, {"tokens_sold": 9, "native_change": 3}):
                with self.assertRaisesRegex(ValueError, "fee quote exceeds"):
                    prepare(paid, [q, {"stake": 10, "max_partial": 9}])
            original = paid["call"]["Delegation"]["Withdraw"]
            for bad in ({"Stake": original}, {"Withdraw": dict(original, asset=list(b"ALT"))},
                        {"Withdraw": dict(original, validator=[8] * 32)}):
                with self.assertRaisesRegex(ValueError, "asset and validator"):
                    prepare(dict(paid, call={"Delegation": bad}), [])
            self.chain.call.return_value = {"specName": "silt-sdk", "specVersion": 10, "transactionVersion": 1}
            with self.assertRaisesRegex(ValueError, "v11 or later"):
                prepare(paid, [])
            self.chain.send.reset_mock()
            with self.assertRaisesRegex(ValueError, "v11 or later"):
                self.command("withdraw SCI operator all" + flags)
            self.chain.send.assert_not_called()

    def test_staked_fee_receipt_reports_actual_fill_and_change(self):
        text = ("withdraw SCI operator 0.000000004 --fee-from-stake --min-fee-price 3 "
                "--max-fee-tokens 0.000000003")
        paid = self.command(text)
        receipt = {"height": 21, "extrinsic_hash": "0x123", "preflight": {"action": {"Paid": paid}},
                   "receipt": {"fee": 5, "asset_sold": 2, "native_change": 1}}
        message = silt_subnet.format_result(self.args(text), receipt)
        self.assertIn("Sold 0.000000002 SCI from the staked position", message)
        self.assertIn("Change 0.000000001 SILT", message)
        self.assertIn("Withdrew 0.000000004 SCI to your liquid balance", message)
        paid["call"]["Delegation"]["Withdraw"]["amount"] = None
        self.assertIn("Closed the position", silt_subnet.format_result(self.args(text), receipt))

    def test_validator_view_joins_finalized_roster_with_actual_previous_dividends(self):
        accounts = [[v] * 32 for v in (1, 2, 3)]
        validators = {"entries": [[a, {"stake": 5000, "take": 6553}] for a in accounts],
                      "epoch_takes": [6553, 0, None], "next_after": None}
        members = [None, {"account": accounts[0], "permitted": True}, {"account": accounts[1], "permitted": False}]
        epoch = {"config": {"mode": "Null"}, "members": members,
                 "last": {"payouts": [[accounts[0], 900, 0], [accounts[1], 0, 20]]}}
        args = self.args("validators SCI")
        for state in (epoch, None):
            self.chain.query.reset_mock()
            self.chain.query.side_effect = [validators, state]
            result = silt_subnet.run(args, self.chain)
            self.assertEqual(self.chain.query.call_args_list[1].args, ({"SubnetEpoch": {"asset": list(b"SCI")}}, "finalized"))
            with patch("silt_subnet.local", return_value={"address": "SS58"}):
                message = silt_subnet.format_result(args, result)
            self.assertIn("published commission", message)
            if state is None:
                self.assertIn("no epoch policy", message)
            else:
                for phrase in ("UID 1   scoring permit", "UID 2   no scoring permit", "outside the epoch roster",
                               "last epoch gross dividend 0 SCI", "last epoch gross dividend 0.00000002 SCI"):
                    self.assertIn(phrase, message)

    def test_grant_must_match_exact_call_and_be_unexpired(self):
        paid = self.command("stake SCI validator 1 --fee-grant sponsor")
        self.chain.wallet = "silt-wallet"
        call_hash = [9] * 32
        def local(_wallet, command, *_args, **kwargs):
            if command == "address":
                return {"account": "01" * 32}
            self.assertEqual(kwargs["data"], paid["call"])
            return bytes(call_hash).hex()
        with patch("sdk_wallet.local", side_effect=local):
            for grant in (([1] * 32, 21), (call_hash, 20)):
                self.chain.query.side_effect = [{"nonce": 5, "free": 0}, {"fee": 1_000_000}, grant]
                with self.assertRaisesRegex(ValueError, "grant missing, expired, or bound"):
                    sdk_wallet.Chain.prepare(self.chain, "wallet.key", {"Paid": paid})
            self.chain.query.side_effect = [{"nonce": 5, "free": 0}, {"fee": 1_000_000}, (call_hash, 21)]
            preview = sdk_wallet.Chain.prepare(self.chain, "wallet.key", {"Paid": paid})
            self.assertEqual(preview["action"], {"Paid": paid})
        self.chain.submit.assert_not_called()


if __name__ == "__main__":
    unittest.main()
