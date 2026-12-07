"""Async Silt chain transport for Bittensor workers with an asyncio event loop."""

import asyncio
from concurrent.futures import ThreadPoolExecutor
from functools import partial, wraps

from silt_subtensor import SiltSubtensor


def _method(method, *, signed=False):
    @wraps(method)
    async def call(self, *args, **kwargs):
        await self.initialize()
        fn = partial(getattr(self._client, method.__name__), *args, **kwargs)
        if signed:
            # A running submission finishes before the next call starts, including
            # when the original waiter cancels. Default writes await finality.
            return await asyncio.get_running_loop().run_in_executor(self._writes, fn)
        return await asyncio.to_thread(fn)
    return call


class AsyncMetagraph:
    """An awaitable refresh replaces the whole graph at a single finalized head."""

    def __init__(self, subtensor, graph):
        self.subtensor = subtensor
        self._graph = graph

    def __getattr__(self, name):
        return getattr(self._graph, name)

    async def sync(self, block=None, lite=None, subtensor=None):
        connection = self.subtensor if subtensor is None else subtensor
        graph = await connection.metagraph(self.netuid, lite=self.lite if lite is None else lite, block=block, mechid=self.mechid)
        self._graph, self.subtensor = graph._graph, connection
        return self


class AsyncSiltSubtensor:
    """Open with `async with`, or await initialize() and close() explicitly."""

    def __init__(self, endpoint, genesis, wallet_bin="silt-wallet", timeout=180, *, allow_legacy_plaintext_axons=False):
        self.chain_endpoint, self.network = endpoint, "silt"
        self._allow_legacy_axons = allow_legacy_plaintext_axons
        self._params = (endpoint, genesis, wallet_bin, timeout)
        self._client = None
        self._lock = asyncio.Lock()
        self._closed = False
        self._writes = ThreadPoolExecutor(max_workers=1, thread_name_prefix="silt-signer")

    async def initialize(self):
        async with self._lock:
            if self._closed:
                raise RuntimeError("the Silt connection has been closed")
            if self._client is None:
                self._client = await asyncio.to_thread(SiltSubtensor, *self._params,
                                                      allow_legacy_plaintext_axons=self._allow_legacy_axons)
        return self

    __aenter__ = initialize

    async def close(self):
        async with self._lock:
            self._closed = True
        await asyncio.to_thread(self._writes.shutdown, wait=True)

    async def __aexit__(self, exc_type, exc, traceback):
        await self.close()

    get_children = _method(SiltSubtensor.get_children)
    get_children_pending = _method(SiltSubtensor.get_children_pending)
    get_mechanism_count = _method(SiltSubtensor.get_mechanism_count)
    get_mechanism_emission_split = _method(SiltSubtensor.get_mechanism_emission_split)
    set_children = _method(SiltSubtensor.set_children, signed=True)
    roster_policy = _method(SiltSubtensor.roster_policy)
    uid_limits = _method(SiltSubtensor.uid_limits)
    get_current_block = _method(SiltSubtensor.get_current_block)
    get_uid_for_hotkey_on_subnet = _method(SiltSubtensor.get_uid_for_hotkey_on_subnet)
    get_all_subnets_netuid = _method(SiltSubtensor.get_all_subnets_netuid)
    get_subnets = get_all_subnets_netuid
    get_total_subnets = _method(SiltSubtensor.get_total_subnets)
    subnetwork_n = _method(SiltSubtensor.subnetwork_n)
    weights = _method(SiltSubtensor.weights)
    bonds = _method(SiltSubtensor.bonds)
    get_stake = _method(SiltSubtensor.get_stake)
    is_hotkey_registered = _method(SiltSubtensor.is_hotkey_registered)
    is_hotkey_registered_on_subnet = _method(SiltSubtensor.is_hotkey_registered_on_subnet)
    register = _method(SiltSubtensor.register, signed=True)
    resolve_axon = _method(SiltSubtensor.resolve_axon)
    axon_client_config = _method(SiltSubtensor.axon_client_config)
    work_channel = _method(SiltSubtensor.work_channel)
    serve_axon = _method(SiltSubtensor.serve_axon, signed=True)
    set_weights = _method(SiltSubtensor.set_weights, signed=True)
    get_mech_weight_delegate = _method(SiltSubtensor.get_mech_weight_delegate)
    set_mech_weight_delegate = _method(SiltSubtensor.set_mech_weight_delegate, signed=True)
    commit_weights = _method(SiltSubtensor.commit_weights, signed=True)
    commit_reveal_enabled = _method(SiltSubtensor.commit_reveal_enabled)
    grade_policy = _method(SiltSubtensor.grade_policy)
    min_allowed_weights = _method(SiltSubtensor.min_allowed_weights)
    max_weight_limit = _method(SiltSubtensor.max_weight_limit)
    weights_rate_limit = _method(SiltSubtensor.weights_rate_limit)
    commit_timelocked_weights = _method(SiltSubtensor.commit_timelocked_weights, signed=True)
    reveal_weights = _method(SiltSubtensor.reveal_weights, signed=True)
    stake_alpha = _method(SiltSubtensor.stake_alpha, signed=True)
    unstake_alpha = _method(SiltSubtensor.unstake_alpha, signed=True)

    async def metagraph(self, netuid, *args, lite=None, block=None, mechid=None):
        await self.initialize()
        graph = await asyncio.to_thread(self._client.metagraph, netuid, *args, lite=lite, block=block, mechid=mechid)
        return AsyncMetagraph(self, graph)

    async def wait_for_block(self, block=None):
        if block is not None and (type(block) is not int or block < 0):
            raise ValueError("expected a nonnegative target block")
        height = await self.get_current_block()
        target = height + 1 if block is None else block
        async def wait():
            current = height
            while current < target:
                await asyncio.sleep(0.5)
                current = await self.get_current_block()
        try:
            await asyncio.wait_for(wait(), timeout=self._params[3])
        except asyncio.TimeoutError:
            return False
        return True
