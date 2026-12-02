import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { mkdtempSync, rmSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { candidateSession, createIdentity, previousSession, refusal, runTool } from './gpui-keychain-proof.mjs';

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

test('a failing tool reports its subcommand and what it said, never its arguments', () => {
  const failed = (() => {
    try { runTool('/bin/sh', ['-c', 'echo first line >&2; echo second line >&2; exit 3', 'hunter2-argument']); } catch (error) { return error.message; }
    return '';
  })();
  assert.match(failed, /^sh -c failed \(status 3\): first line \| second line$/);
  assert.doesNotMatch(failed, /hunter2/);
});

test('the throwaway identity is made without a passphrase on the key and its bundle opens with the password', { skip: process.platform !== 'darwin' }, () => {
  const directory = mkdtempSync(join(tmpdir(), 'ardia-identity-fixture-'));
  try {
    const password = 'fixture-password-' + 'x'.repeat(26);
    const { bundle, leaf, pin } = createIdentity({ directory, password });
    assert.match(leaf, /^[0-9a-f]{40}$/);
    assert.match(pin, /^[0-9a-f]{64}$/);
    assert.ok(statSync(bundle).size > 1000);
    assert.doesNotMatch(readFileSync(join(directory, 'identity.pem'), 'utf8'), /ENCRYPTED/);
    runTool('/usr/bin/openssl', ['pkcs12', '-in', bundle, '-passin', 'env:PROOF_PASSWORD', '-noout'], { env: { PATH: '/usr/bin:/bin', PROOF_PASSWORD: password } });
    assert.throws(() => runTool('/usr/bin/openssl', ['pkcs12', '-in', bundle, '-passin', 'env:PROOF_PASSWORD', '-noout'], { env: { PATH: '/usr/bin:/bin', PROOF_PASSWORD: 'wrong' } }), /pkcs12 failed/);
  } finally { rmSync(directory, { recursive: true, force: true }); }
});

test('the sessions that open the proof pages restore one page per window and route only localhost to WebKit', () => {
  const origin = 'http://localhost:4100';
  const cookie = 'http://127.0.0.1:4100/cookie';
  const crypto = `${origin}/crypto`;
  const engines = { [origin]: 'webkit' };

  const previous = previousSession(crypto, origin);
  assert.equal(previous.version, 2);
  assert.deepEqual(previous.windows.map(window => window.tabIds), [['t1']]);
  assert.deepEqual(previous.tabs.map(tab => [tab.id, tab.windowId, tab.url]), [['t1', 'w1', crypto]]);
  assert.deepEqual(previous.settings.websiteEngines, engines);
  assert.equal(previous.settings.restoreSession, true);

  const candidate = candidateSession(cookie, crypto, origin);
  assert.equal(candidate.version, 11);
  assert.deepEqual(candidate.windows.map(window => [window.id, window.tabIds, window.activeTabIds]), [['w1', ['cookie'], { default: 'cookie' }], ['w2', ['crypto'], { default: 'crypto' }]]);
  assert.deepEqual(candidate.tabs.map(tab => [tab.id, tab.windowId, tab.profileId, tab.url, tab.engine]), [['cookie', 'w1', 'default', cookie, 'chromium'], ['crypto', 'w2', 'default', crypto, 'webkit']]);
  assert.deepEqual(candidate.settings.websiteEngines, engines);
  assert.equal(candidate.settings.restoreSession, true);
  assert.equal(candidate.settings.cliControl, false);
  assert.equal(candidate.focusedWindowId, 'w1');
});
