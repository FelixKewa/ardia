import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { mkdtempSync, rmSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createIdentity, refusal, runTool } from './gpui-keychain-proof.mjs';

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
