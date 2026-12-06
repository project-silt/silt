// Create an account in a disposable MV3 browser profile.
import assert from 'node:assert/strict';
import { randomBytes, createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { join } from 'node:path';

export async function publicWalletPage(context, extension, endpoint, legacy = false) {
  const bytes = await readFile(join(extension, 'manifest.json'));
  const manifest = JSON.parse(bytes);
  const policy = manifest.content_security_policy.extension_pages.split(';').map(s => s.trim());
  const connect = policy.find(s => s.startsWith('connect-src ')).split(/\s+/).slice(1).sort();
  if (legacy) {
    const extra = legacy !== 'private' && endpoint.protocol === 'https:' ? [endpoint.origin] : [];
    assert.deepEqual([...manifest.host_permissions].sort(),
      ['http://127.0.0.1/*', 'http://localhost/*', ...extra.map(o => o + '/*')].sort());
    assert.deepEqual(connect, ["'self'", 'data:', 'blob:', 'http://127.0.0.1:*', 'http://localhost:*',
      'ws://127.0.0.1:*', 'ws://localhost:*', ...extra].sort());
  } else {
    assert.equal(endpoint.protocol, 'https:');
    assert.deepEqual(manifest.host_permissions, []);
    assert.deepEqual(connect, ["'self'", 'wss://' + endpoint.host].sort(), 'unexpected wallet network policy');
  }
  const worker = context.serviceWorkers()[0] || await context.waitForEvent('serviceworker', { timeout: 20000 });
  const origin = worker.url().split('/').slice(0, 3).join('/');
  const welcome = context.pages().find(p => p.url().startsWith(origin + '/onboarding.html')) ||
    await context.waitForEvent('page', { predicate: p => p.waitForURL(origin + '/onboarding.html**').then(() => true) });
  const password = randomBytes(24).toString('base64url');
  await welcome.getByTestId('onboarding-get-started-button').click();
  await welcome.locator('input[name="password"]').fill(password);
  await welcome.locator('input[name="passwordConfirm"]').fill(password);
  await welcome.getByTestId('onboarding-password-confirm-button').click();
  await welcome.getByTestId('silt-create-account').click();
  const backup = welcome.getByTestId('silt-recovery-words');
  await backup.locator('button').first().click();
  const words = await backup.locator('span.notranslate').allTextContents();
  assert.equal(words.length, 24);
  await welcome.getByTestId('silt-verify-backup').click();
  const index = Number(await welcome.getByTestId('silt-verify-index').innerText()) - 1;
  await welcome.getByTestId('silt-verify-word').fill(words[index]);
  await welcome.getByTestId('silt-save-account').click();
  await welcome.getByTestId('onboarding-enter-talisman-button').click();
  const dashboard = await context.newPage();
  await dashboard.goto(origin + '/dashboard.html#/portfolio');
  return { dashboard, password, manifestSha256: createHash('sha256').update(bytes).digest('hex') };
}

export async function connectPreset(dashboard, endpoint, genesis) {
  await dashboard.locator('#silt-network').click();
  const preset = dashboard.locator('#silt-network-preset');
  await preset.selectOption({ value: endpoint.href });
  const profile = await preset.locator('option:checked').textContent();
  assert.ok(['Silt mainnet', 'Silt mainnet (PQ connector)', 'Public testnet'].includes(profile), 'expected a pinned public network');
  assert.equal(await dashboard.locator('#silt-genesis').inputValue(), genesis);
  assert.equal(await dashboard.locator('#silt-genesis').getAttribute('readonly'), '');
  await dashboard.locator('#silt-connect').click();
  await dashboard.locator('#silt-connect').waitFor({ state: 'hidden' });
  const active = await dashboard.evaluate(async () => (await chrome.storage.local.get('silt:network'))['silt:network']);
  assert.deepEqual(active, { endpoint: endpoint.href, genesis });
  return { ...active, profile };
}
