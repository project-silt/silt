import asyncio
import sys
import threading
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "substrate/clients"))
from silt_async_subtensor import AsyncSiltSubtensor


class AsyncTransportTests(unittest.IsolatedAsyncioTestCase):
    async def test_context_graph_refresh_and_read_after_close(self):
        fake = Mock()
        fake.metagraph.side_effect = [
            Mock(netuid=1, lite=True, block=8),
            Mock(netuid=1, lite=False, block=10),
        ]
        fake.get_current_block.return_value = 10
        fake.get_mechanism_emission_split.return_value = [70, 30]
        with patch("silt_async_subtensor.SiltSubtensor", return_value=fake) as constructor:
            async with AsyncSiltSubtensor("rpc", "genesis") as connection:
                graph = await connection.metagraph(1, block=8)
                self.assertEqual(graph.block, 8)
                self.assertEqual(await connection.get_mechanism_emission_split(1, block=8), [70,30])
                fake.get_mechanism_emission_split.assert_called_once_with(1, block=8)
                self.assertIs(await graph.sync(block=10, lite=False), graph)
                self.assertEqual((graph.block, graph.lite), (10, False))
                self.assertTrue(await connection.wait_for_block(10))
                constructor.assert_called_once()
            with self.assertRaisesRegex(RuntimeError, "closed"):
                await connection.get_current_block()

    async def test_cancelling_submitted_write_preserves_order_and_reads_can_run(self):
        fake = Mock()
        entered, release = threading.Event(), threading.Event()
        calls = []

        def grade(label):
            calls.append(label)
            if label == "first":
                entered.set()
                if not release.wait(4):
                    raise RuntimeError("test timed out waiting for release")
            return label

        fake.set_weights.side_effect = grade
        fake.get_current_block.return_value = 4
        with patch("silt_async_subtensor.SiltSubtensor", return_value=fake):
            async with AsyncSiltSubtensor("rpc", "genesis") as connection:
                one = asyncio.create_task(connection.set_weights("first"))
                try:
                    self.assertTrue(await asyncio.to_thread(entered.wait, 2))
                    one.cancel()
                    with self.assertRaises(asyncio.CancelledError):
                        await one
                    two = asyncio.create_task(connection.set_weights("second"))
                    self.assertEqual(await connection.get_current_block(), 4)
                    self.assertEqual(calls, ["first"])
                finally:
                    release.set()
                self.assertEqual(await two, "second")
                self.assertEqual(calls, ["first", "second"])
