import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { refusal } from './gpui-keychain-proof.mjs';

const hosted = { platform: 'darwin', environment: { GITHUB_ACTIONS: 'true', RUNNER_ENVIRONMENT: 'github-hosted' }, home: '/Users/runner', exists: () => false, running: false };

test('the keychain proof refuses every machine but a clean hosted macOS runner', () => {
  assert.equal(refusal(hosted), null);
  for (const patch of [{ platform: 'linux' }, { environment: {} }, { environment: { GITHUB_ACTIONS: 'true' } }, { environment: { GITHUB_ACTIONS: 'true', RUNNER_ENVIRONMENT: 'self-hosted' } }, { environment: { RUNNER_ENVIRONMENT: 'github-hosted' } }]) {
    assert.match(refusal({ ...hosted, ...patch }), /only on a hosted GitHub macOS runner/);
  }
  for (const name of ['com.ardia.browser', 'com.ardia.browser.preview-import.lock', 'Ardia']) {
    assert.equal(refusal({ ...hosted, exists: path => path === `/Users/runner/Library/Application Support/${name}` }), `browser data already exists (${name})`);
  }
  assert.match(refusal({ ...hosted, running: true }), /already running/);
});

test('the keychain proof stops outside a hosted runner before it runs any tool', () => {
  const result = spawnSync(process.execPath, [fileURLToPath(new URL('./gpui-keychain-proof.mjs', import.meta.url)), '/nonexistent/previous.app', '/nonexistent/candidate.app'], { encoding: 'utf8', timeout: 30000, env: { PATH: '', HOME: '/nonexistent' } });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /^FAIL The keychain proof stopped before changing anything/);
  assert.equal(result.stdout, '');
});
