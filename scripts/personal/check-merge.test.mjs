import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const script = fileURLToPath(new URL('./check-merge.sh', import.meta.url));
const gate = fileURLToPath(new URL('./check-candidate.sh', import.meta.url));

const checkout = gateText => {
  const work = mkdtempSync(join(tmpdir(), 'ardia-personal-merge-check-'));
  mkdirSync(join(work, 'scripts/personal'), { recursive: true });
  mkdirSync(join(work, 'bin'));
  if (gateText === undefined) copyFileSync(gate, join(work, 'scripts/personal/check-candidate.sh'));
  else writeFileSync(join(work, 'scripts/personal/check-candidate.sh'), gateText);
  return work;
};
const run = (work, cargoExit = 0) => {
  writeFileSync(join(work, 'bin/cargo'), `#!/bin/sh\nprintf '%s\\n' "$*" >> "${join(work, 'cargo.log')}"\nexit ${cargoExit}\n`, { mode: 0o700 });
  return spawnSync('bash', [script, work], { encoding: 'utf8', timeout: 60000, env: { ...process.env, PATH: `${join(work, 'bin')}:${process.env.PATH}` } });
};
const calls = work => { try { return readFileSync(join(work, 'cargo.log'), 'utf8').trim().split('\n'); } catch { return []; } };

test('the merge check type-checks each gate test target once, in the gate order, without running a test', { skip: process.platform === 'win32' }, () => {
  const work = checkout();
  try {
    const result = run(work);
    assert.equal(result.status, 0, result.stdout + result.stderr);
    assert.deepEqual(calls(work), [
      'check --locked --profile test -p ardia-state --tests',
      'check --locked --profile test -p ardia-app --lib',
      'check --locked --profile test -p ardia-webkit --lib',
      'check --locked --profile test -p ardia-ui --lib',
      'check --locked --profile test -p ardia-app --test webkit_extensions',
    ]);
    assert.match(result.stdout, /every gate test target type-checks/);
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
});

test('the merge check stops at the first target that does not compile', { skip: process.platform === 'win32' }, () => {
  const work = checkout();
  try {
    const result = run(work, 101);
    assert.equal(result.status, 101);
    assert.equal(calls(work).length, 1);
    assert.doesNotMatch(result.stdout, /every gate test target type-checks/);
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
});

test('the merge check refuses a gate it cannot read a target from', { skip: process.platform === 'win32' }, () => {
  for (const [text, status] of [['#!/bin/bash\n', 65], ['expect_tests --lib personal\n', 65]]) {
    const work = checkout(text);
    try {
      const result = run(work);
      assert.equal(result.status, status, result.stderr);
      assert.deepEqual(calls(work), []);
    } finally {
      rmSync(work, { recursive: true, force: true });
    }
  }
});
