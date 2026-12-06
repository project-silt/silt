// Verify the browser's WSS handshake and subscription with the explorer's Origin.
// The page fixture stays inside Playwright. All socket traffic goes to the real gateway.
export async function checkExplorerRpc(context, endpoint, expectedGenesis) {
  const ws = new URL('/ws', endpoint);
  ws.protocol = 'wss:';
  const page = await context.newPage();
  const fixture = 'https://polkadot.js.org/.well-known/silt-explorer-check';
  await page.route(fixture, route => route.fulfill({ contentType: 'text/html', body: '<title>Silt explorer check</title>' }));
  try {
    await page.goto(fixture);
    return await page.evaluate(({ url, genesis }) => new Promise((resolve, reject) => {
      const socket = new WebSocket(url);
      const timer = setTimeout(() => done(new Error('Timed out waiting for the initial head')), 15000);
      let observedGenesis, subscription, head;
      function done(error) {
        clearTimeout(timer);
        socket.close();
        if (error) reject(error);
        else resolve({ genesis: observedGenesis, head: head.result.number, subscription: 'chain_subscribeNewHeads' });
      }
      socket.onerror = () => done(new Error('Explorer WebSocket handshake failed'));
      socket.onopen = () => {
        for (const [id, method, params] of [[1, 'chain_getBlockHash', [0]], [2, 'chain_subscribeNewHeads', []]])
          socket.send(JSON.stringify({ jsonrpc: '2.0', id, method, params }));
      };
      socket.onmessage = ({ data }) => {
        try {
          const message = JSON.parse(data);
          if (message.error) throw new Error(message.error.message);
          if (message.id === 1) {
            if (message.result !== genesis) throw new Error('Explorer genesis mismatch');
            observedGenesis = message.result;
          } else if (message.id === 2) subscription = message.result;
          else if (message.method === 'chain_newHead') head = message.params;
          if (observedGenesis && subscription !== undefined && head?.subscription === subscription &&
              /^0x[0-9a-f]+$/i.test(head.result?.number)) done();
        } catch (error) { done(error); }
      };
    }), { url: ws.href, genesis: expectedGenesis });
  } finally { await page.close(); }
}
