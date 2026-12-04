"""A stationary partition must preserve the same eight configured root queues."""
from copy import deepcopy
from pathlib import Path
import sys
import unittest

LOCALNET = Path(__file__).resolve().parents[1] / 'substrate' / 'localnet'
sys.path[:0] = [str(LOCALNET / 'cadence_rehearsal'), str(LOCALNET), str(LOCALNET.parent / 'clients')]
from partition_links import queue_continuity


class QueueContinuityTests(unittest.TestCase):
    settings = dict(delayMs=70, jitterMs=25, randomPacketLossPercent=2)

    def setUp(self):
        self.initial = {
            str(node): [dict(
                device=f'eth{dev}', interfaceIndex=node * 2 + dev,
                ipv4=[f'10.0.{dev}.{node + 2}'], root=True, qdiscHandle='beef:',
                qdiscOptions={'seed': str(9007199254740997 + node * 2 + dev),
                              'delay': {'delay': 0.070, 'jitter': 0.025},
                              'loss-random': {'loss': 0.02}},
                packets=31, drops=2,
            ) for dev in range(2)] for node in range(4)
        }
        self.released = deepcopy(self.initial)

    def check(self):
        return queue_continuity([('split', self.initial), ('release', self.released)], self.settings)

    def test_all_devices_stable_and_each_counter_can_stay_equal_or_increase(self):
        self.released['2'][1].update(packets=60, drops=3)
        self.released['1'].reverse()
        result = self.check()
        self.assertEqual(result['interfaces'], 8)
        self.assertEqual(result['checkpoints'], ['split', 'release'])
        self.assertTrue(result['stableQdiscConfiguration'] and result['nondecreasingPacketsAndDrops'])

    def test_one_queue_cannot_reset_even_if_others_compensate(self):
        for counter in ('packets', 'drops'):
            with self.subTest(counter=counter):
                self.released = deepcopy(self.initial)
                self.released['0'][0][counter] += 100
                self.released['3'][1][counter] -= 1
                with self.assertRaisesRegex(RuntimeError, 'counters decreased'):
                    self.check()

    def test_same_handle_and_interface_with_new_random_seed_is_rejected(self):
        self.released['0'][1]['qdiscOptions']['seed'] = '9007199254740995'
        with self.assertRaisesRegex(RuntimeError, 'queue was replaced'):
            self.check()

    def test_changed_interface_or_missing_interface_is_rejected(self):
        self.released['1'][0]['interfaceIndex'] = 56
        with self.assertRaisesRegex(RuntimeError, 'interfaces changed'):
            self.check()
        self.released['1'].pop()
        with self.assertRaisesRegex(RuntimeError, 'eight validator queues'):
            self.check()

    def test_loss_setting_must_match_requested_profile_at_every_snapshot(self):
        self.initial['2'][0]['qdiscOptions']['loss-random']['loss'] = 0
        with self.assertRaisesRegex(RuntimeError, 'delay or packet loss changed'):
            self.check()

    def test_single_snapshot_cannot_prove_continuity(self):
        with self.assertRaisesRegex(RuntimeError, 'two checkpoints'):
            queue_continuity([('split', self.initial)], self.settings)


if __name__ == '__main__':
    unittest.main()
