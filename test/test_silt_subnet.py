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

    def test_empty_subnet_page_reports_finalized_height(self):
        self.chain.call.return_value["specVersion"] = 16
        self.chain.query.return_value = {"ids": [], "next_after": None}
        args = self.args("list")
        result = silt_subnet.run(args, self.chain)
        self.assertEqual(silt_subnet.format_result(args, result), "No subnets on this page at finalized block 20.")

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
