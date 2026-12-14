import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { createHash, generateKeyPairSync, randomBytes, sign } from 'node:crypto';
import { copyFileSync, createReadStream, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { api, deployKeyGit, githubKnownHosts, uploadAsset } from './pipeline.mjs';
import { maxAttempts, nightlyPath, retryDropped } from './retry-dropped.mjs';
import { assertPublishable, buildFloor, entitlementsKept, hasPublishedEngine, installedKind, nextBuild, runsExactEngine, upstreamLimit, validatePlan, validateRelease, verifySignedFeed } from './release-policy.mjs';

if (process.platform === 'darwin') spawn('caffeinate', ['-i', '-s', '-w', String(process.pid)], { stdio: 'ignore' }).on('error', () => {}).unref();
const config = JSON.parse(readFileSync(new URL('./release-config.json', import.meta.url)));
const hash = letter => letter.repeat(40);
const plan = { schema: 1, repository: config.repository, controller: hash('a'), personal: hash('b'), upstream: hash('c'), candidate: hash('d'), feedHead: hash('e'), build: 1002, previous: { build: '1001' }, bundleSHA256: 'f'.repeat(64) };
const release = { schema: 1, tag: 'personal-1002', build: '1002', version: '0.3.0-nightly.1002', archive: 'Ardia-Personal-1002-arm64.zip', sha256: '1'.repeat(64), bytes: 123, source: plan.candidate, macApp: 'gpui', ...Object.fromEntries(['bundleIdentifier', 'certificateSHA256', 'updatePublicKey', 'feedURL'].map(key => [key, config[key]])) };
const proof = { schema: 1, archiveSHA256: release.sha256, source: release.source, previousBuild: '1001', installedBuild: '1002', installed: true, rejectedBadFeed: true, rejectedBadArchive: true, sameSigner: true, sentinelRetained: true, previousKind: 'react-native', installedKind: 'gpui', entitlementsKept: true, engineExact: true };
const current = { personal: plan.personal, feedHead: plan.feedHead };

test('a refused GitHub request reports the reason GitHub gave, on one line', async () => {
  const realFetch = globalThis.fetch;
  try {
    globalThis.fetch = async () => new Response(JSON.stringify({ message: 'Resource not accessible by integration\nsecond line', errors: [{ code: 'custom', message: 'workflows permission' }], documentation_url: 'https://docs.github.com/rest/releases/releases#create-a-release' }), { status: 403 });
    await assert.rejects(api('releases', 'POST', { tag_name: 'personal-1002' }), { message: 'GitHub POST releases failed (403): Resource not accessible by integration second line | workflows permission | https://docs.github.com/rest/releases/releases#create-a-release.', status: 403 });
    globalThis.fetch = async () => new Response('upstream gateway text', { status: 502 });
    await assert.rejects(api('releases'), { message: 'GitHub GET releases failed (502): upstream gateway text.' });
    globalThis.fetch = async () => new Response('', { status: 404 });
    await assert.rejects(api('releases/9'), { message: 'GitHub GET releases/9 failed (404).' });
  } finally {
    globalThis.fetch = realFetch;
  }
});

test('release numbers are monotonic and malformed provenance is refused', () => {
  assert.equal(nextBuild(['v0.3.0', 'personal-1000', 'personal-1008', 'personal-1009^{}']), 1009);
  assert.equal(validateRelease(release, config), release);
  assert.equal(validatePlan(plan), plan);
  for (const patch of [{ archive: '../app.zip' }, { tag: 'v1002' }, { bytes: -1 }, { source: '../HEAD' }, { feedURL: 'https://ardia.dev/appcast.xml' }, { certificateSHA256: '0'.repeat(64) }]) assert.throws(() => validateRelease({ ...release, ...patch }, config));
  assert.throws(() => validatePlan({ ...plan, repository: 'ardia-browser/ardia' }));
  assert.throws(() => validatePlan({ ...plan, build: 1000 }));
  const { macApp, ...earlier } = release;
  assert.equal(validateRelease(earlier, config), earlier);
  assert.throws(() => validateRelease({ ...release, macApp: 'react-native' }, config));
  assert.deepEqual([buildFloor(undefined), buildFloor(''), buildFloor('1050')], [0, 0, 1050]);
  for (const value of ['999', '1050 ', '-1050', '1e4', '99999999999999999999']) assert.throws(() => buildFloor(value), /PERSONAL_MIN_BUILD/);
  assert.deepEqual([undefined, '', 'none', hash('a')].map(upstreamLimit), [null, null, 'none', hash('a')]);
  for (const value of ['abc', hash('a').toUpperCase(), 'None', `${hash('a')}\n`, 'main']) assert.throws(() => upstreamLimit(value), /PERSONAL_UPSTREAM/);
  const row = `${hash('1')}\tengine-111111111111\t${'a'.repeat(64)}\n`;
  assert.equal(hasPublishedEngine(row, hash('1')), true);
  for (const [table, key] of [[row, hash('2')], [`${hash('1')}\tengine-1\tpending\n`, hash('1')], ['', hash('1')], [`${hash('1')}\n`, hash('1')]]) assert.equal(hasPublishedEngine(table, key), false, table);
});

test('the update proof recognises the GPUI app, its entitlements and its exact engine', () => {
  assert.equal(installedKind({ CFBundleExecutable: 'Ardia' }), 'react-native');
  assert.equal(installedKind({ ArdiaMacApp: 'gpui', CFBundleExecutable: 'Ardia' }), 'gpui');
  assert.equal(installedKind({ ArdiaMacApp: 'gpui', CFBundleExecutable: 'ardia' }), 'unknown');
  const grants = { 'com.apple.security.device.camera': true, 'com.apple.security.cs.allow-jit': true };
  assert.equal(entitlementsKept(grants, { ...grants, 'com.apple.security.device.usb': true }), true);
  assert.equal(entitlementsKept(grants, { 'com.apple.security.cs.allow-jit': true }), false);
  assert.equal(entitlementsKept(grants, { ...grants, 'com.apple.security.device.camera': false }), false);
  const app = { ArdiaEngineMatch: 'exact', ArdiaEngineKey: hash('9') };
  const built = { engine: `match=exact key=${hash('9')} release=engine-999999999999` };
  assert.equal(runsExactEngine(app, built), true);
  assert.equal(runsExactEngine({ ...app, ArdiaEngineMatch: 'local' }, built), false);
  assert.equal(runsExactEngine({ ...app, ArdiaEngineKey: hash('8') }, built), false);
  assert.equal(runsExactEngine(app, {}), false);
  assert.equal(runsExactEngine({ ArdiaEngineMatch: 'exact' }, { engine: 'match=exact key=undefined' }), false);
});

test('publication requires the frozen heads and this exact successful update proof', () => {
  assert.doesNotThrow(() => assertPublishable(plan, release, proof, current));
  for (const key of ['personal', 'feedHead']) assert.throws(() => assertPublishable(plan, release, proof, { ...current, [key]: hash('f') }), /branch moved/);
  for (const key of ['installed', 'rejectedBadFeed', 'rejectedBadArchive', 'sameSigner', 'sentinelRetained', 'entitlementsKept', 'engineExact']) assert.throws(() => assertPublishable(plan, release, { ...proof, [key]: false }, current), /proof/);
  assert.throws(() => assertPublishable(plan, release, { ...proof, installedKind: 'react-native' }, current), /proof/);
  assert.throws(() => assertPublishable(plan, { ...release, macApp: undefined }, proof, current), /proof/);
  for (const patch of [{ source: hash('a') }, { archiveSHA256: '0'.repeat(64) }, { installedBuild: '1001' }, { previousBuild: '1000' }]) assert.throws(() => assertPublishable(plan, release, { ...proof, ...patch }, current), /proof/);
});

test('signed feeds verify exact UTF-8 bytes and reject wrong keys, tampering and unsigned data', () => {
  const keys = generateKeyPairSync('ed25519');
  const key = Buffer.from(keys.publicKey.export({ format: 'jwk' }).x, 'base64url').toString('base64');
  const bytes = Buffer.from('<rss><channel><title>한국어 Personal</title></channel></rss>\n');
  const signature = sign(null, bytes, keys.privateKey).toString('base64');
  const feed = Buffer.concat([bytes, Buffer.from(`<!-- sparkle-signatures:\nedSignature: ${signature}\nlength: ${bytes.length}\n-->\n`)]);
  assert.match(verifySignedFeed(feed, key), /한국어/);
  const altered = Buffer.from(feed); altered[10] ^= 1;
  assert.throws(() => verifySignedFeed(altered, key), /invalid/);
  assert.throws(() => verifySignedFeed(feed, config.updatePublicKey), /invalid/);
  assert.throws(() => verifySignedFeed(bytes, key), /envelope/);
  assert.throws(() => verifySignedFeed(Buffer.from(feed.toString().replace(`length: ${bytes.length}`, 'length: 1')), key), /invalid/);
});

test('workflow keeps signing and publication on separate workers with immutable artifact selection', () => {
  const source = readFileSync(new URL('../../.github/workflows/personal-nightly.yml', import.meta.url), 'utf8');
  const jobs = Object.fromEntries([...source.matchAll(/^  (plan|build|gate|sign|proof|publish):\n([\s\S]*?)(?=^  [a-z]+:\n|$(?![\s\S]))/gm)].map(match => [match[1], match[2]]));
  assert.deepEqual(Object.keys(jobs), ['plan', 'build', 'gate', 'sign', 'proof', 'publish']);
  for (const action of source.matchAll(/uses: ([^\s]+)/g)) assert.match(action[1], /^actions\/[a-z-]+@[a-f0-9]{40}$/);
  assert.match(jobs.plan, /github.repository == 'FelixKewa\/ardia'.*github.ref == 'refs\/heads\/main'/);
  assert.match(jobs.plan, /PERSONAL_NIGHTLY_ENABLED/);
  assert.match(jobs.sign, /environment: personal-signing/);
  assert.equal((jobs.sign.match(/secrets\./g) ?? []).length, 3);
  for (const name of ['plan', 'build', 'gate', 'proof']) assert.doesNotMatch(jobs[name], /secrets\.|environment:/);
  assert.doesNotMatch(jobs.publish, /environment: personal-signing/);
  assert.match(jobs.publish, /^    environment: personal-publish$/m);
  assert.deepEqual(jobs.publish.match(/secrets\.[A-Z_]+/g), ['secrets.PERSONAL_PUBLISH_DEPLOY_KEY']);
  assert.match(jobs.publish, /^          PERSONAL_PUBLISH_DEPLOY_KEY: \$\{\{ secrets\.PERSONAL_PUBLISH_DEPLOY_KEY \}\}\n        run: node scripts\/personal\/pipeline\.mjs publish /m);
  assert.equal(source.split('PERSONAL_PUBLISH_DEPLOY_KEY').length - 1, 2, 'only the publish step sees the deploy key');
  assert.equal(source.split('personal-publish\n').length - 1, 1);
  for (const name of ['plan', 'build', 'gate', 'sign', 'proof']) assert.doesNotMatch(jobs[name], /contents: write/);
  assert.match(jobs.publish, /contents: write/);
  assert.doesNotMatch(jobs.sign + jobs.publish, /materialize|check-candidate|webkit-smoke|npm |pnpm |uses: \.\//);
  assert.match(jobs.sign, /EXPECTED_SHA256/);
  assert.match(jobs.proof, /update-proof\.mjs/);
  assert.doesNotMatch(source, /pull_request_target|pull_request:|\n  push:/);
  assert.deepEqual(Object.keys(jobs).filter(name => /actions\/cache/.test(jobs[name])), ['build']);
  assert.doesNotMatch(source, /~\/\.cargo\/bin\n|\.rustup\n/);
  for (const download of source.split(/- uses: actions\/download-artifact@/).slice(1)) assert.match(download.split(/\n      - /)[0], /artifact-ids:/);
});

test('the candidate tests run in their own macOS job that must pass before signing', () => {
  const source = readFileSync(new URL('../../.github/workflows/personal-nightly.yml', import.meta.url), 'utf8');
  const gate = readFileSync(new URL('./check-candidate.sh', import.meta.url), 'utf8');
  const jobs = Object.fromEntries([...source.split('\njobs:\n')[1].matchAll(/^  ([a-z]+):\n([\s\S]*?)(?=^  [a-z]+:\n|$(?![\s\S]))/gm)].map(match => [match[1], match[2]]));
  const condition = job => /^    if: (.*)$/m.exec(job)?.[1];
  assert.match(jobs.gate, /^    needs: plan$/m);
  assert.match(jobs.gate, /^    runs-on: macos-26$/m);
  assert.equal(condition(jobs.gate), condition(jobs.build));
  assert.match(jobs.gate, /run: bash scripts\/personal\/check-candidate\.sh "\$RUNNER_TEMP\/source"$/m);
  assert.doesNotMatch(jobs.gate, /continue-on-error|\|\| |set \+e/);
  assert.match(jobs.sign, /^    needs: \[plan, build, gate\]$/m);
  assert.doesNotMatch(condition(jobs.sign), /always|failure|cancelled/);
  assert.deepEqual(gate.split('\n').filter(line => line.startsWith('expect_tests ')), [
    'expect_tests -p ardia-state webkit_extensions',
    'expect_tests -p ardia-app --lib webkit::extensions',
    'expect_tests -p ardia-app --lib personal',
    'expect_tests -p ardia-app --lib webkit::page::tests',
    'expect_tests -p ardia-webkit --lib page::tests',
    'expect_tests -p ardia-app --lib updater',
    'expect_tests -p ardia-ui --lib settings_webkit_extensions',
    'expect_tests -p ardia-ui --lib full_screen_sidebar',
    'expect_tests -p ardia-app --test webkit_extensions',
  ]);
});

test('each candidate test line needs a test that ran and none ignored', { skip: process.platform === 'win32' }, () => {
  const work = mkdtempSync(join(tmpdir(), 'ardia-personal-gate-fixture-'));
  try {
    mkdirSync(join(work, 'bin'));
    const result = (passed, ignored, status = 0) => {
      writeFileSync(join(work, 'bin/cargo'), `#!/bin/sh\necho 'test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out'\necho 'test result: ok. ${passed} passed; 0 failed; ${ignored} ignored; 0 measured; 9 filtered out'\nexit ${status}\n`, { mode: 0o700 });
      return spawnSync('bash', [fileURLToPath(new URL('./check-candidate.sh', import.meta.url)), work], { encoding: 'utf8', timeout: 60000, env: { PATH: `${join(work, 'bin')}:${process.env.PATH}` } });
    };
    const passed = result(3, 0);
    assert.equal(passed.status, 0, passed.stdout + passed.stderr);
    assert.equal(passed.stdout.match(/^check-candidate: cargo test/gm).length, 9);
    for (const [lines, status] of [[['ok the extension loads', '12 passed, 0 failed'], 0], [['skipped: WebKit extensions need macOS 15.4'], 1], [['0 passed, 0 failed'], 1], [['restore: 2 passed, 0 failed'], 1]]) {
      writeFileSync(join(work, 'bin/cargo'), `#!/bin/sh\nprintf '%s\\n' ${lines.map(line => `'${line}'`).join(' ')} >&2\n`, { mode: 0o700 });
      assert.equal(spawnSync('bash', [fileURLToPath(new URL('./check-candidate.sh', import.meta.url)), work], { timeout: 60000, env: { PATH: `${join(work, 'bin')}:${process.env.PATH}` } }).status, status, lines.join(' | '));
    }
    for (const [args, message] of [[[0, 0], /run at least one test/], [[3, 1], /ignore none/]]) {
      const refused = result(...args);
      assert.equal(refused.status, 1);
      assert.match(refused.stderr, message);
    }
    assert.equal(result(3, 0, 101).status, 101);
  } finally { rmSync(work, { recursive: true, force: true }); }
});

test('publication waits for the extension approval to survive the update from the previous release', () => {
  const source = readFileSync(new URL('../../.github/workflows/personal-nightly.yml', import.meta.url), 'utf8');
  const jobs = Object.fromEntries([...source.split('\njobs:\n')[1].matchAll(/^  ([a-z]+):\n([\s\S]*?)(?=^  [a-z]+:\n|$(?![\s\S]))/gm)].map(match => [match[1], match[2]]));
  const command = 'proof webkit-upgrade node "$RUNNER_TEMP/source/scripts/personal/gpui-webkit-upgrade-smoke.mjs" "$RUNNER_TEMP/previous/extracted/Ardia.app" "$RUNNER_TEMP/runtime/Ardia.app" --release';
  const steps = jobs.proof.split(/^      - /m).slice(1);
  const step = steps.findIndex(text => text.split('\n').includes(`          ${command}`));
  assert.ok(step >= 0, 'the proof job runs the upgrade check with exactly these apps');
  assert.match(steps[step], /^run: \|\n/);
  const fetched = steps.findIndex(text => text.includes('pipeline.mjs previous "$RUNNER_TEMP/previous" '));
  assert.ok(fetched >= 0 && fetched < step, 'the previous release is fetched before the upgrade check');
  const order = ['pipeline.mjs materialize "$RUNNER_TEMP/plan" "$RUNNER_TEMP/source"', 'artifact.py unzip "$RUNNER_TEMP"/signed/updates/Ardia-Personal-*-arm64.zip "$RUNNER_TEMP/runtime"', 'scripts/personal/gpui-webkit-smoke.mjs" ', command].map(text => steps[step].indexOf(text));
  assert.ok(order.every((position, index) => position > (order[index - 1] ?? -1)), 'the source and the signed app exist before the upgrade check');
  assert.equal(source.match(/webkit-upgrade-smoke\.mjs/g).length, 1);
  const proved = steps.findIndex(text => text.includes('name: verified-upgrade\n'));
  assert.ok(proved >= 0 && proved < step, 'the update proof is uploaded before any candidate script runs');
  assert.ok(steps.findIndex(text => text.includes('update-proof.mjs')) < proved);
  assert.doesNotMatch(jobs.proof, /secrets\.|environment:|GH_TOKEN|github\.token|: write|write-all|continue-on-error|^        if:|^    if:|\|\| |set \+e/m);
  assert.doesNotMatch(source.split('\njobs:\n')[0], /secrets\.|GH_TOKEN|: write|write-all/);
  assert.match(jobs.proof, /path: \$\{\{ runner\.temp \}\}\/proof\/\*\.log/);
  assert.match(jobs.publish, /^    needs: \[plan, sign, proof\]$/m);
  assert.deepEqual(jobs.publish.match(/^    if: .*$/gm), ['    if: inputs.dry_run != true']);
  assert.match(source.split('\njobs:\n')[0], /\n      dry_run:\n        description: [^\n]+\n        type: boolean\n        default: false\n/);
  assert.match(source.split('\njobs:\n')[0], /\n      upstream:\n        description: [^\n]+\n        type: string\n        default: ''\n/);
  assert.match(jobs.plan, /^          PERSONAL_UPSTREAM: \$\{\{ inputs\.upstream \}\}$/m);
});

test('publication waits for WebKit to ask the signed app for its WebCrypto key', () => {
  const source = readFileSync(new URL('../../.github/workflows/personal-nightly.yml', import.meta.url), 'utf8');
  const jobs = Object.fromEntries([...source.split('\njobs:\n')[1].matchAll(/^  ([a-z]+):\n([\s\S]*?)(?=^  [a-z]+:\n|$(?![\s\S]))/gm)].map(match => [match[1], match[2]]));
  const command = 'proof webcrypto node "$RUNNER_TEMP/source/scripts/personal/gpui-webcrypto-smoke.mjs" "$RUNNER_TEMP/runtime/Ardia.app" --release';
  const steps = jobs.proof.split(/^      - /m).slice(1);
  const step = steps.findIndex(text => text.split('\n').includes(`          ${command}`));
  assert.ok(step >= 0, 'the proof job runs the WebCrypto check against the signed app');
  assert.match(steps[step], /^run: \|\n/);
  const order = ['pipeline.mjs materialize "$RUNNER_TEMP/plan" "$RUNNER_TEMP/source"', 'artifact.py unzip "$RUNNER_TEMP"/signed/updates/Ardia-Personal-*-arm64.zip "$RUNNER_TEMP/runtime"', command].map(text => steps[step].indexOf(text));
  assert.ok(order.every((position, index) => position > (order[index - 1] ?? -1)), 'the source and the signed app exist before the WebCrypto check');
  assert.equal(source.match(/webcrypto-smoke\.mjs/g).length, 1);
  const lines = steps[step].split('\n');
  for (const proofCommand of [
    'proof carryover node "$RUNNER_TEMP/source/scripts/personal/gpui-carryover-smoke.mjs" "$RUNNER_TEMP/previous/extracted/Ardia.app" "$RUNNER_TEMP/runtime/Ardia.app" --release',
    'proof keychain node "$RUNNER_TEMP/source/scripts/personal/gpui-keychain-proof.mjs" "$RUNNER_TEMP/previous/extracted/Ardia.app" "$RUNNER_TEMP/runtime/Ardia.app"',
    'proof launch node "$RUNNER_TEMP/source/scripts/personal/gpui-launch-smoke.mjs" "$RUNNER_TEMP/runtime/Ardia.app" --release',
  ]) assert.ok(lines.includes(`          ${proofCommand}`), proofCommand);
  for (const name of ['gpui-webkit-smoke', 'gpui-carryover-smoke', 'gpui-keychain-proof', 'gpui-launch-smoke']) assert.equal(source.split(`${name}.mjs`).length, 2, name);
});

test('the proof step runs every proof, shows the tail of each failing log and then fails', { skip: process.platform === 'win32' }, () => {
  const source = readFileSync(new URL('../../.github/workflows/personal-nightly.yml', import.meta.url), 'utf8');
  const jobs = Object.fromEntries([...source.split('\njobs:\n')[1].matchAll(/^  ([a-z]+):\n([\s\S]*?)(?=^  [a-z]+:\n|$(?![\s\S]))/gm)].map(match => [match[1], match[2]]));
  const step = jobs.proof.split(/^      - /m).slice(1).find(text => text.includes('proof() {'));
  assert.ok(step, 'the proof job has the step with the proof function');
  const script = step.replace(/^run: \|\n/, '').split('\n').map(line => line.replace(/^ {10}/, '')).filter(line => !/^(node scripts|python3 -I scripts)/.test(line)).join('\n');
  const work = mkdtempSync(join(tmpdir(), 'ardia-proof-step-fixture-'));
  try {
    mkdirSync(join(work, 'bin'));
    mkdirSync(join(work, 'proof'));
    writeFileSync(join(work, 'bin/node'), '#!/bin/bash\nname="$(basename "$1" .mjs)"\nif [[ ",$FAILING," == *",$name,"* ]]; then\n  for n in $(seq 1 120); do echo "$name line $n"; done\n  exit 1\nfi\necho "PASS $name"\n', { mode: 0o700 });
    const run = failing => spawnSync('bash', ['-e', '-c', script], { encoding: 'utf8', timeout: 60000, env: { PATH: `${join(work, 'bin')}:${process.env.PATH}`, RUNNER_TEMP: work, FAILING: failing } });
    const passing = run('');
    assert.equal(passing.status, 0, passing.stdout + passing.stderr);
    assert.doesNotMatch(passing.stdout, /::error/);
    assert.equal(readdirSync(join(work, 'proof')).filter(name => name.endsWith('.log')).length, 6);
    for (const name of ['keychain', 'launch', 'webkit', 'webkit-upgrade', 'webcrypto', 'carryover']) assert.match(passing.stdout, new RegExp(`The ${name} proof passed\\.`));
    const failed = run('gpui-keychain-proof,gpui-carryover-smoke');
    assert.equal(failed.status, 1);
    assert.equal((failed.stdout.match(/::error title=The (keychain|carryover) proof failed::/g) ?? []).length, 2);
    assert.match(failed.stdout, /gpui-keychain-proof line 120/);
    assert.match(failed.stdout, /gpui-keychain-proof line 41\n/);
    assert.doesNotMatch(failed.stdout, /gpui-keychain-proof line 40\n/);
    assert.match(failed.stdout, /The webkit proof passed\./, 'a failure does not stop the other proofs');
    assert.match(failed.stdout, /The webcrypto proof passed\./);
  } finally { rmSync(work, { recursive: true, force: true }); }
});

test('the proof-only workflow runs the proof job again on a finished run, with no secrets and nothing published', () => {
  const read = name => readFileSync(new URL(`../../.github/workflows/${name}`, import.meta.url), 'utf8');
  const nightly = read('personal-nightly.yml');
  const only = read('personal-proof.yml');
  const jobs = Object.fromEntries([...nightly.split('\njobs:\n')[1].matchAll(/^  ([a-z]+):\n([\s\S]*?)(?=^  [a-z]+:\n|$(?![\s\S]))/gm)].map(match => [match[1], match[2]]));
  const stepsOf = text => text.split(/^      - /m).slice(1).map(step => step.trimEnd());
  const nightlySteps = stepsOf(jobs.proof);
  const onlySteps = stepsOf(only.split('\njobs:\n')[1]);
  const body = step => step.replace(/^run: \|\n/, '').split('\n').filter(line => !line.includes('pipeline.mjs materialize')).join('\n');
  const proofStep = steps => steps.find(step => step.includes('proof() {'));
  assert.ok(proofStep(nightlySteps) && proofStep(onlySteps));
  assert.equal(body(proofStep(onlySteps)), body(proofStep(nightlySteps)), 'the two workflows run the same proofs');
  const shared = /fetch-sparkle\.sh|update-proof\.mjs|name: verified-upgrade\n|name: update-proof-logs\n/;
  assert.equal(nightlySteps.filter(step => shared.test(step)).length, 4);
  for (const step of nightlySteps.filter(step => shared.test(step))) assert.ok(onlySteps.includes(step), step.split('\n')[0]);
  const head = only.split('\njobs:\n')[0];
  assert.match(head, /^on:\n  workflow_dispatch:\n    inputs:\n      run:\n        description: [^\n]+\n        type: string\n        required: true\n      source:\n        description: [^\n]+\n        type: string\n        required: true\n\npermissions:\n  contents: read\n/m);
  assert.deepEqual(head.match(/^on:\n(?:  [a-z_]+:\n)/m)[0], 'on:\n  workflow_dispatch:\n');
  assert.match(head, /\nconcurrency:\n  group: ardia-personal-proof\n  cancel-in-progress: false\n/);
  const job = only.split('\njobs:\n')[1];
  assert.match(job, /^    if: github\.repository == 'FelixKewa\/ardia' && github\.ref == 'refs\/heads\/main'$/m);
  assert.match(job, /^    runs-on: macos-26$/m);
  assert.match(job, /^    timeout-minutes: 60$/m);
  assert.match(job, /^    permissions:\n      contents: read\n      actions: read$/m);
  assert.doesNotMatch(only, /secrets\.|environment:|GH_TOKEN|: write|write-all|continue-on-error|schedule:|gh release|git push|\bpublish\b/);
  assert.deepEqual(only.match(/^ +github-token: .*$/gm), ['          github-token: ${{ github.token }}', '          github-token: ${{ github.token }}']);
  assert.equal(only.split('github.token').length - 1, 2);
  for (const name of ['frozen-plan', 'signed-candidate']) assert.match(job, new RegExp(`name: ${name}\\n          run-id: \\$\\{\\{ inputs\\.run \\}\\}\\n`));
  for (const step of onlySteps.filter(step => /^(env:\n[\s\S]*)?run: /m.test(step))) assert.doesNotMatch(step.split(/^ {8}run: /m).slice(1).join('\n'), /\$\{\{ inputs\./, 'inputs reach shell only through env');
  const pinned = text => [...text.matchAll(/uses: ([\w./-]+@[0-9a-f]{40})$/gm)].map(match => match[1]);
  assert.ok(pinned(only).length >= 6 && pinned(only).every(action => pinned(nightly).includes(action)), 'every action is pinned to a commit the nightly already uses');
  assert.equal(only.match(/uses: /g).length, pinned(only).length);
  assert.match(onlySteps.find(step => step.includes('PROOF_RUN')), /\[\[ "\$PROOF_RUN" =~ \^\[1-9\]\[0-9\]\{5,14\}\$ \]\]\n.*\[\[ "\$PROOF_SOURCE" =~ \^\[0-9a-f\]\{40\}\$ \]\]/);
  const before = onlySteps.findIndex(step => step.includes('PROOF_RUN'));
  assert.equal(before, 0, 'the inputs are checked before anything else runs');
  assert.ok(onlySteps.findIndex(step => step.includes('ref: ${{ inputs.source }}')) > before);
  assert.match(nightly, /node --test "\$RUNNER_TEMP\/source\/scripts\/personal\/gpui-keychain-proof\.test\.mjs" "\$RUNNER_TEMP\/source\/scripts\/personal\/gpui-smoke-lib\.test\.mjs"/);
  assert.match(only, /node --test "\$RUNNER_TEMP\/source\/scripts\/personal\/gpui-keychain-proof\.test\.mjs" "\$RUNNER_TEMP\/source\/scripts\/personal\/gpui-smoke-lib\.test\.mjs"/);
  const listed = JSON.parse(readFileSync(new URL('./controller-files.json', import.meta.url), 'utf8'));
  assert.ok(listed.includes('.github/workflows/personal-proof.yml'));
  assert.deepEqual(listed, [...listed].sort());
});

test('bundle metadata replaces upstream release notes and update settings with the exact personal release', { skip: process.platform !== 'darwin' }, () => {
  const work = mkdtempSync('/tmp/ardia-personal-bundle-fixture-');
  try {
    const app = join(work, 'Ardia.app');
    mkdirSync(join(app, 'Contents'), { recursive: true });
    const plist = join(app, 'Contents/Info.plist');
    const upstream = { CFBundleIdentifier: config.bundleIdentifier, CFBundleExecutable: 'Ardia', ArdiaMacApp: 'gpui', CFBundleVersion: '1001', CFBundleShortVersionString: '0.2.49-nightly.1001',
      ACReleaseNotesURL: 'https://ardia.dev/release-notes/', SUFeedURL: 'https://ardia.dev/appcast.xml', SUPublicEDKey: 'official/Key+fixture=' };
    const configure = value => {
      writeFileSync(plist, JSON.stringify(value));
      execFileSync('plutil', ['-convert', 'xml1', plist]);
      return spawnSync(process.execPath, [fileURLToPath(new URL('./configure-bundle.mjs', import.meta.url)), app, '1002'], { encoding: 'utf8', timeout: 60000 });
    };
    const done = configure(upstream);
    assert.equal(done.status, 0, done.stderr);
    const actual = JSON.parse(execFileSync('plutil', ['-convert', 'json', '-o', '-', plist], { encoding: 'utf8' }));
    assert.equal(actual.ACReleaseNotesURL, 'https://github.com/FelixKewa/ardia/releases/tag/personal-1002');
    assert.equal(actual.CFBundleVersion, '1002');
    assert.equal(actual.CFBundleShortVersionString, '0.2.49-nightly.1002');
    assert.deepEqual([actual.SUFeedURL, actual.SUPublicEDKey, actual.ACPersonalBuild, actual.ACPersonalSigningCertificateSHA256], [config.feedURL, config.updatePublicKey, true, config.certificateSHA256]);
    for (const patch of [{ ArdiaMacApp: undefined }, { CFBundleExecutable: 'ardia' }]) assert.match(configure({ ...upstream, ...patch }).stderr, /Only the GPUI app/);
    for (const value of [upstream.SUFeedURL, upstream.SUPublicEDKey]) assert.match(configure({ ...upstream, ACFallbackUpdate: value }).stderr, /official update feed or key survived/);
  } finally { rmSync(work, { recursive: true, force: true }); }
});

test('the engine step accepts only a published row committed in the candidate', { skip: process.platform === 'win32' }, () => {
  const work = mkdtempSync(join(tmpdir(), 'ardia-personal-engine-fixture-'));
  try {
    const key = hash('7');
    const environment = { PATH: process.env.PATH, HOME: work, GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: '/dev/null', GIT_AUTHOR_NAME: 'Fixture', GIT_AUTHOR_EMAIL: 'fixture@example.invalid', GIT_COMMITTER_NAME: 'Fixture', GIT_COMMITTER_EMAIL: 'fixture@example.invalid' };
    const git = (...args) => execFileSync('git', args, { cwd: work, env: environment, stdio: 'pipe' });
    mkdirSync(join(work, 'engine'));
    const engineTables = join(work, 'packages', 'ardiacore');
    mkdirSync(engineTables, { recursive: true });
    writeFileSync(join(work, 'engine/engine-key.sh'), `[ "$*" = '--platform macos HEAD' ] && echo ${key}\n`);
    git('init', '--quiet');
    const table = join(engineTables, 'prebuilt-engines.tsv');
    const run = (committed, uncommitted) => {
      writeFileSync(table, committed);
      git('add', '.');
      git('commit', '--quiet', '--allow-empty', '-m', 'candidate');
      if (uncommitted !== undefined) writeFileSync(table, uncommitted);
      const outputs = join(work, 'outputs');
      writeFileSync(outputs, '');
      const result = spawnSync(process.execPath, [fileURLToPath(new URL('./pipeline.mjs', import.meta.url)), 'engine', work], { encoding: 'utf8', timeout: 60000, env: { ...environment, GITHUB_OUTPUT: outputs } });
      assert.equal(result.status, 0, result.stderr);
      return [readFileSync(outputs, 'utf8'), result.stdout];
    };
    const row = `${key}\tengine-777777777777\t${'a'.repeat(64)}\n`;
    assert.equal(run(`${hash('1')}\tengine-111111111111\t${'b'.repeat(64)}\n${row}`)[0], 'ready=true\n');
    for (const [committed, uncommitted] of [['', row], [`${key}\tengine-777777777777\tpending\n`], [`${hash('1')}\tengine-111111111111\t${'b'.repeat(64)}\t${key}\n`]]) {
      const [outputs, printed] = run(committed, uncommitted);
      assert.equal(outputs, 'ready=false\n');
      assert.match(printed, /Waiting for the exact upstream engine/);
    }
  } finally { rmSync(work, { recursive: true, force: true }); }
});

test('only the planned GPUI app on its exact engine reaches signing', { skip: process.platform !== 'darwin' }, () => {
  const work = mkdtempSync(join(tmpdir(), 'ardia-personal-verify-fixture-'));
  try {
    const folder = join(work, 'candidate');
    mkdirSync(join(folder, 'Ardia.app/Contents'), { recursive: true });
    writeFileSync(join(work, 'plan.json'), JSON.stringify(plan));
    const info = { ArdiaMacApp: 'gpui', CFBundleExecutable: 'Ardia', ArdiaEngineMatch: 'exact', ArdiaEngineKey: hash('7'), CFBundleVersion: '1002', ACReleaseNotesURL: `https://github.com/${config.repository}/releases/tag/personal-1002` };
    const verify = (patch = {}, engine = `match=exact key=${hash('7')} release=engine-777777777777\n`, source = plan.candidate) => {
      writeFileSync(join(folder, 'Ardia.app/Contents/Info.plist'), JSON.stringify({ ...info, ...patch }));
      writeFileSync(join(folder, 'engine.json'), engine);
      writeFileSync(join(folder, 'source-commit.txt'), source);
      return spawnSync(process.execPath, [fileURLToPath(new URL('./pipeline.mjs', import.meta.url)), 'verify-build', folder, join(work, 'plan.json')], { encoding: 'utf8', timeout: 60000 });
    };
    const passed = verify();
    assert.equal(passed.status, 0, passed.stderr);
    for (const [args, message] of [
      [[{ ArdiaMacApp: undefined }], /Only the GPUI/], [[{ CFBundleExecutable: 'ardia' }], /Only the GPUI/],
      [[{ ArdiaEngineMatch: 'local' }], /exact published engine/], [[{ ArdiaEngineKey: hash('8') }], /exact published engine/],
      [[{}, `match=local key=${hash('7')}\n`], /exact published engine/], [[{}, `match=exact key=${hash('8')}\n`], /exact published engine/],
      [[{ CFBundleVersion: '1003' }], /Build number/], [[{}, undefined, hash('a')], /Build source/],
    ]) assert.match(verify(...args).stderr, message);
  } finally { rmSync(work, { recursive: true, force: true }); }
});

test('the personal build packages the candidate on its exact engine and passes signing intake', { skip: process.platform !== 'darwin' }, () => {
  const work = realpathSync(mkdtempSync(join(tmpdir(), 'ardia-personal-build-fixture-')));
  try {
    const key = hash('7'), candidate = join(work, 'source'), output = join(work, 'candidate');
    const environment = { PATH: process.env.PATH, HOME: work, GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: '/dev/null', GIT_AUTHOR_NAME: 'Fixture', GIT_AUTHOR_EMAIL: 'fixture@example.invalid', GIT_COMMITTER_NAME: 'Fixture', GIT_COMMITTER_EMAIL: 'fixture@example.invalid' };
    const git = (...args) => execFileSync('git', args, { cwd: candidate, env: environment, encoding: 'utf8', stdio: 'pipe' }).trim();
    const file = (name, text) => {
      mkdirSync(join(candidate, name, '..'), { recursive: true });
      writeFileSync(join(candidate, name), text, { mode: 0o755 });
    };
    file('engine/engine-key.sh', `#!/bin/sh\n[ "$3" = --paths ] && { echo engine; exit 0; }\necho ${key}\n`);
    file('scripts/build-gpui-macos.sh', `#!/bin/sh\n[ "$*" = '--release --print-framework' ] || exit 9\nmkdir -p "$ARDIA_ENGINE_CACHE/${key.slice(0, 12)}"\necho '${key} engine-777777777777' > "$ARDIA_ENGINE_CACHE/${key.slice(0, 12)}/.complete"\necho "$ARDIA_ENGINE_CACHE/${key.slice(0, 12)}/Chromium Framework.framework"\n`);
    file('scripts/release/gpui-archive.sh', `#!/bin/sh\nset -e\n[ "$4 $5 $6 $7" = '0.2.50-nightly.1002 1002 nightly 14.0' ] || exit 9\napp="$1/Ardia.xcarchive/Products/Applications/Ardia.app/Contents"\nmkdir -p "$app"\necho built > "$1/gpui-build.log"\nprintf '{"CFBundleIdentifier":"com.ardia.browser","CFBundleExecutable":"Ardia","ArdiaMacApp":"gpui","CFBundleVersion":"%s","CFBundleShortVersionString":"%s","SUFeedURL":"https://ardia.dev/appcast.xml","SUPublicEDKey":"official"}' "$5" "$4" > "$app/Info.plist"\n`);
    file('scripts/lib/releases.sh', readFileSync(new URL('../lib/releases.sh', import.meta.url), 'utf8'));
    file(join('apps', 'browser', 'macos', 'Ardia.xcodeproj', 'project.pbxproj'), '\t\t\t\tMARKETING_VERSION = 0.2.50-nightly.2;\n');
    file('version.env', 'ARDIA_VERSION=0.2.50-nightly.2\nARDIA_BUILD=144\nARDIA_MIN_MACOS=14.0\n');
    file('LICENSE', 'license');
    file('NOTICE', 'notice');
    git('init', '--quiet');
    git('add', '.');
    git('commit', '--quiet', '-m', 'candidate');
    const build = folder => spawnSync('bash', [fileURLToPath(new URL('./build-personal.sh', import.meta.url)), folder, '1002'], { encoding: 'utf8', timeout: 120000, env: { ...environment, ARDIA_PERSONAL_SOURCE: candidate } });
    const built = build(output);
    assert.equal(built.status, 0, built.stdout + built.stderr);
    const info = JSON.parse(execFileSync('plutil', ['-convert', 'json', '-o', '-', join(output, 'Ardia.app/Contents/Info.plist')], { encoding: 'utf8' }));
    assert.deepEqual([info.ArdiaEngineMatch, info.ArdiaEngineKey, info.ACPersonalBuild, info.SUFeedURL, info.CFBundleShortVersionString], ['exact', key, true, config.feedURL, '0.2.50-nightly.1002']);
    assert.equal(readFileSync(join(output, 'engine.json'), 'utf8'), `match=exact key=${key} release=engine-777777777777\n`);
    assert.equal(readFileSync(join(output, 'Ardia.app/Contents/Resources/Licenses/NOTICE'), 'utf8'), 'notice');
    writeFileSync(join(work, 'plan.json'), JSON.stringify({ ...plan, candidate: git('rev-parse', 'HEAD') }));
    const verified = spawnSync(process.execPath, [fileURLToPath(new URL('./pipeline.mjs', import.meta.url)), 'verify-build', output, join(work, 'plan.json')], { encoding: 'utf8', timeout: 60000 });
    assert.equal(verified.status, 0, verified.stderr);
    writeFileSync(join(candidate, 'engine/patched'), 'changed engine input');
    const refused = build(join(work, 'dirty'));
    assert.equal(refused.status, 1);
    assert.match(refused.stderr, /Engine inputs differ/);
  } finally { rmSync(work, { recursive: true, force: true }); }
});

test('the plan job reads the signing environment with a read-only workflow token', () => {
  const source = readFileSync(new URL('../../.github/workflows/personal-nightly.yml', import.meta.url), 'utf8');
  const jobs = Object.fromEntries([...source.split('\njobs:\n')[1].matchAll(/^  ([a-z]+):\n([\s\S]*?)(?=^  [a-z]+:\n|$(?![\s\S]))/gm)].map(match => [match[1], match[2]]));
  assert.match(jobs.plan, /^    permissions:\n      contents: read\n      actions: read\n    [a-z]/m);
  const step = jobs.plan.split(/^      - /m).find(text => text.startsWith('id: plan\n'));
  assert.match(step, /^          GH_TOKEN: \$\{\{ github\.token \}\}$/m);
  assert.match(step, /run: node scripts\/personal\/pipeline\.mjs prepare /);
  assert.equal(jobs.plan.match(/GH_TOKEN|github\.token/g).length, 2);
  assert.doesNotMatch(jobs.plan, /secrets\.|environment:|: write|write-all/);
  assert.deepEqual(Object.keys(jobs).filter(name => /GH_TOKEN|github\.token/.test(jobs[name])), ['plan', 'publish']);
});

test('release assets upload with the declared length GitHub requires and a wrong digest is refused', async () => {
  const work = mkdtempSync(join(tmpdir(), 'ardia-personal-upload-fixture-'));
  const accepted = [];
  let reportedDigest;
  const server = createServer((request, response) => {
    const chunks = [];
    request.on('data', chunk => chunks.push(chunk));
    request.on('end', () => {
      if (request.headers['content-length'] === undefined) return response.writeHead(400).end('{}');
      const body = Buffer.concat(chunks);
      accepted.push({ method: request.method, url: request.url, length: Number(request.headers['content-length']), type: request.headers['content-type'], authorization: request.headers.authorization, body });
      response.writeHead(201).end(JSON.stringify({ digest: reportedDigest ?? `sha256:${createHash('sha256').update(body).digest('hex')}` }));
    });
  });
  try {
    await new Promise(done => server.listen(0, '127.0.0.1', done));
    const assets = `http://127.0.0.1:${server.address().port}/releases/1/assets`;
    const path = join(work, 'archive.zip');
    const bytes = randomBytes(3 * 1024 * 1024);
    writeFileSync(path, bytes);
    await uploadAsset(`${assets}{?name,label}`, 'Ardia Personal.zip', path, 'fixture-token');
    assert.equal(accepted.length, 1);
    const { body, ...received } = accepted[0];
    assert.deepEqual(received, { method: 'POST', url: '/releases/1/assets?name=Ardia%20Personal.zip', length: bytes.length, type: 'application/octet-stream', authorization: 'Bearer fixture-token' });
    assert.ok(body.equals(bytes));
    const streamed = await fetch(`${assets}?name=streamed`, { method: 'POST', body: createReadStream(path), duplex: 'half', signal: AbortSignal.timeout(30000) });
    assert.equal(streamed.status, 400);
    assert.equal(accepted.length, 1);
    reportedDigest = `sha256:${'0'.repeat(64)}`;
    await assert.rejects(uploadAsset(`${assets}{?name,label}`, 'archive.zip', path, 'fixture-token'), /digest mismatch/);
    await assert.rejects(uploadAsset(`http://127.0.0.1:${server.address().port}/missing`, 'archive.zip', join(work, 'absent'), 'fixture-token'), { code: 'ENOENT' });
  } finally {
    server.closeAllConnections();
    server.close();
    rmSync(work, { recursive: true, force: true });
  }
});

test('the pipeline still runs its command when started directly or through a link', () => {
  const work = mkdtempSync(join(tmpdir(), 'ardia-personal-entry-fixture-'));
  try {
    symlinkSync(fileURLToPath(new URL('.', import.meta.url)), join(work, 'linked'));
    for (const script of [fileURLToPath(new URL('./pipeline.mjs', import.meta.url)), join(work, 'linked/pipeline.mjs')]) {
      assert.throws(() => execFileSync(process.execPath, [script], { stdio: 'pipe', timeout: 30000 }), /Usage: pipeline\.mjs/);
    }
  } finally { rmSync(work, { recursive: true, force: true }); }
});

async function githubFixture() {
  const work = mkdtempSync(join(tmpdir(), 'ardia-personal-github-fixture-'));
  const token = 'fixture-token';
  const credential = Buffer.from(`x-access-token:${token}`).toString('base64');
  const realGit = execFileSync('sh', ['-c', 'command -v git'], { encoding: 'utf8' }).trim();
  const isolated = { PATH: process.env.PATH, HOME: work, GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: '/dev/null', GIT_TERMINAL_PROMPT: '0', GIT_AUTHOR_NAME: 'Fixture', GIT_AUTHOR_EMAIL: 'fixture@example.invalid', GIT_COMMITTER_NAME: 'Fixture', GIT_COMMITTER_EMAIL: 'fixture@example.invalid' };
  const seed = join(work, 'seed');
  const git = (...args) => execFileSync(realGit, args, { cwd: seed, env: isolated, encoding: 'utf8', stdio: 'pipe' }).trim();
  const commit = (name, value) => {
    writeFileSync(join(seed, name), typeof value === 'string' || Buffer.isBuffer(value) ? value : JSON.stringify(value));
    git('add', '.');
    git('commit', '--quiet', '-m', name);
    return git('rev-parse', 'HEAD');
  };
  const requests = [];
  const releaseBodies = [];
  const releases = [];
  let lastReleaseId = 0;
  const apiCalls = [];
  const hooks = {};
  let base;
  const server = createServer((request, response) => {
    const url = new URL(request.url, base);
    const chunks = [];
    const reply = (status, value) => (status === 204 ? response.writeHead(204).end() : response.writeHead(status).end(JSON.stringify(value)));
    if (url.pathname.startsWith('/git/')) {
      requests.push({ path: url.pathname, authorization: request.headers.authorization });
      if (request.headers.authorization !== `basic ${credential}`) return response.writeHead(403).end();
      const backend = spawn(realGit, ['http-backend'], { env: { ...isolated, GIT_PROJECT_ROOT: join(work, 'repositories'), GIT_HTTP_EXPORT_ALL: '1', REMOTE_USER: 'x-access-token', PATH_INFO: url.pathname.slice('/git'.length), QUERY_STRING: url.search.slice(1), REQUEST_METHOD: request.method, CONTENT_TYPE: request.headers['content-type'] ?? '', GIT_PROTOCOL: request.headers['git-protocol'] ?? '', HTTP_CONTENT_ENCODING: request.headers['content-encoding'] ?? '' } });
      request.pipe(backend.stdin);
      backend.stdout.on('data', chunk => chunks.push(chunk));
      return backend.on('close', () => {
        const output = Buffer.concat(chunks);
        const end = output.indexOf('\r\n\r\n');
        const headers = Object.fromEntries(output.subarray(0, end).toString().split('\r\n').map(line => line.split(': ')));
        const status = Number.parseInt(headers.Status ?? '200', 10);
        delete headers.Status;
        response.writeHead(status, headers).end(output.subarray(end + 4));
      });
    }
    request.on('data', chunk => chunks.push(chunk));
    request.on('end', () => {
      const route = url.pathname.replace(/^\/repos\/[^/]+\/[^/]+\//, '').replace(/^\//, '');
      const key = `${request.method} ${route.replace(/\/\d+$/, '/:id')}`;
      const body = Buffer.concat(chunks);
      const id = Number(/\/(\d+)$/.exec(route)?.[1]);
      apiCalls.push(key);
      const hooked = hooks[key]?.(request, body);
      if (hooked) return reply(...hooked);
      if (url.pathname.endsWith('/environments/personal-signing')) return reply(200, { deployment_branch_policy: { protected_branches: false, custom_branch_policies: true } });
      if (url.pathname.endsWith('/deployment-branch-policies')) return reply(200, { branch_policies: [{ name: 'main', type: 'branch' }] });
      if (key === 'POST releases') {
        const parsed = JSON.parse(body.toString() || '{}');
        releaseBodies.push(parsed);
        releases.push({ id: ++lastReleaseId, tag_name: parsed.tag_name, draft: parsed.draft === true });
        return reply(201, { id: releases.at(-1).id, upload_url: `${base}/uploads{?name,label}` });
      }
      if (key === 'GET releases') return reply(200, releases);
      if (url.pathname === '/uploads') return reply(201, { digest: `sha256:${createHash('sha256').update(body).digest('hex')}` });
      if (key === 'PATCH releases/:id') {
        const target = releases.find(item => item.id === id);
        if (!target) return reply(404, {});
        target.draft = JSON.parse(body.toString() || '{}').draft === true;
        return reply(200, {});
      }
      if (key === 'DELETE releases/:id') {
        const at = releases.findIndex(item => item.id === id);
        if (at < 0) return reply(404, {});
        releases.splice(at, 1);
        return reply(204);
      }
      return reply(404, {});
    });
  });
  await new Promise(done => server.listen(0, '127.0.0.1', done));
  base = `http://127.0.0.1:${server.address().port}`;
  const close = () => {
    server.closeAllConnections();
    server.close();
    rmSync(work, { recursive: true, force: true });
  };
  try {
    const keys = generateKeyPairSync('ed25519');
    const fixtureConfig = { ...config, updatePublicKey: Buffer.from(keys.publicKey.export({ format: 'jwk' }).x, 'base64url').toString('base64') };
    const feed = build => {
      const bytes = Buffer.from(`<rss><channel><title>${build}</title></channel></rss>\n`);
      return Buffer.concat([bytes, Buffer.from(`<!-- sparkle-signatures:\nedSignature: ${sign(null, bytes, keys.privateKey).toString('base64')}\nlength: ${bytes.length}\n-->\n`)]);
    };
    const described = (build, source, bytes) => ({ ...release, tag: `personal-${build}`, build, archive: `Ardia-Personal-${build}-arm64.zip`, sha256: createHash('sha256').update(bytes).digest('hex'), bytes: bytes.length, source, updatePublicKey: fixtureConfig.updatePublicKey });
    const personalRepository = join(work, 'repositories', `${config.repository}.git`);
    const upstreamRepository = join(work, 'repositories', `${config.upstream}.git`);
    mkdirSync(seed);
    for (const folder of [personalRepository, upstreamRepository]) execFileSync(realGit, ['init', '--quiet', '--bare', '--initial-branch=main', folder], { env: isolated });
    const engineKeys = [hash('1'), hash('2'), hash('3'), hash('4')];
    const engineFiles = (key, listed) => {
      mkdirSync(join(seed, 'engine'), { recursive: true });
      mkdirSync(join(seed, 'packages', 'ardiacore'), { recursive: true });
      writeFileSync(join(seed, 'engine/engine-key.sh'), '#!/bin/sh\n[ "$1 $2" = "--platform macos" ] || exit 2\ngit show "$3:engine-key.txt"\n');
      writeFileSync(join(seed, 'engine-key.txt'), key);
      writeFileSync(join(seed, 'packages', 'ardiacore', 'prebuilt-engines.tsv'), listed.map(row => `${row}\tengine-${row.slice(0, 12)}\t${'a'.repeat(64)}\n`).join(''));
    };
    const engineCommit = (name, key, listed) => {
      engineFiles(key, listed);
      return commit(name, name);
    };
    git('init', '--quiet', '--initial-branch=main');
    engineFiles(engineKeys[0], [engineKeys[0]]);
    commit('base', 'base');
    git('checkout', '--quiet', '-b', 'upstream');
    engineCommit('upstream-same-engine', engineKeys[0], [engineKeys[0]]);
    const newestPublished = engineCommit('upstream-published', engineKeys[1], [engineKeys[0], engineKeys[1]]);
    const unpublished = engineCommit('upstream-unpublished', engineKeys[2], [engineKeys[0], engineKeys[1]]);
    git('push', '--quiet', upstreamRepository, 'upstream:main');
    git('checkout', '--quiet', '-b', config.branch, 'main');
    const personal = commit('personal', 'personal');
    git('tag', 'personal-1001');
    git('push', '--quiet', personalRepository, 'main', config.branch, 'personal-1001');
    git('checkout', '--quiet', '--orphan', 'personal-updates');
    git('rm', '--quiet', '-rf', '.');
    commit('appcast.xml', feed('1001'));
    const feedHead = commit('release.json', described('1001', personal, Buffer.from('previous')));
    git('push', '--quiet', personalRepository, 'personal-updates');
    const controller = join(work, 'controller');
    mkdirSync(join(controller, 'scripts/personal'), { recursive: true });
    for (const name of ['pipeline.mjs', 'release-policy.mjs']) copyFileSync(new URL(`./${name}`, import.meta.url), join(controller, 'scripts/personal', name));
    writeFileSync(join(controller, 'scripts/personal/release-config.json'), JSON.stringify(fixtureConfig));
    for (const args of [['init', '--quiet', '--initial-branch=main'], ['add', '.'], ['commit', '--quiet', '-m', 'controller']]) execFileSync(realGit, args, { cwd: controller, env: isolated });
    const controllerCommit = execFileSync(realGit, ['rev-parse', 'HEAD'], { cwd: controller, env: isolated, encoding: 'utf8' }).trim();
    const calls = join(work, 'git-calls.jsonl');
    mkdirSync(join(work, 'bin'));
    writeFileSync(join(work, 'git-to-fixture.mjs'), `import { spawnSync } from 'node:child_process';
import { appendFileSync } from 'node:fs';
const args = process.argv.slice(2);
const config = Object.fromEntries(Object.entries(process.env).filter(([name]) => name.startsWith('GIT_CONFIG_') || name === 'GIT_ASKPASS'));
appendFileSync(${JSON.stringify(calls)}, JSON.stringify({ args, config }) + '\\n');
const local = value => value.replaceAll('https://github.com/', ${JSON.stringify(`${base}/git/`)});
const env = Object.fromEntries(Object.entries(process.env).map(([name, value]) => [name, name.startsWith('GIT_CONFIG_KEY_') ? local(value) : value]));
process.exit(spawnSync(${JSON.stringify(realGit)}, args.map(local), { env, stdio: 'inherit' }).status ?? 1);
`);
    writeFileSync(join(work, 'bin/git'), `#!/bin/sh\nexec "${process.execPath}" "${join(work, 'git-to-fixture.mjs')}" "$@"\n`, { mode: 0o700 });
    writeFileSync(join(work, 'local-github-api.mjs'), `const real = globalThis.fetch;
globalThis.fetch = (input, options) => {
  const url = String(input).replace('https://api.github.com', ${JSON.stringify(base)});
  if (!url.startsWith(${JSON.stringify(`${base}/`)})) throw new Error('The fixture refuses a request outside itself.');
  return real(url, options);
};
`);
    let printed = '';
    const execute = (extra, args) => new Promise(done => {
      const started = Date.now();
      const child = spawn(process.execPath, ['--import', join(work, 'local-github-api.mjs'), join(controller, 'scripts/personal/pipeline.mjs'), ...args], {
        cwd: controller, timeout: 60000, stdio: ['ignore', 'pipe', 'pipe'],
        env: { PATH: `${join(work, 'bin')}:${process.env.PATH}`, HOME: work, GIT_ALLOW_PROTOCOL: 'file:http', GITHUB_REPOSITORY: config.repository, GITHUB_REF: 'refs/heads/main', GITHUB_EVENT_NAME: 'schedule', GITHUB_SHA: controllerCommit, GH_TOKEN: token, ...extra },
      });
      let output = '';
      for (const stream of [child.stdout, child.stderr]) stream.on('data', chunk => { output += chunk; });
      child.on('close', (status, signal) => {
        printed += output;
        done({ status, signal, output, seconds: Math.round((Date.now() - started) / 1000) });
      });
    });
    const runPipeline = extra => Object.assign(async (...args) => {
      const { status, signal, output, seconds } = await execute(extra, args);
      assert.equal(status, 0, `${output}\n[${args[0]} ended with status ${status}, signal ${signal}, after ${seconds} s of wall time]`);
      return output;
    }, {
      fails: async (...args) => {
        const { status, signal, output, seconds } = await execute(extra, args);
        assert.ok(typeof status === 'number' && status !== 0, `${output}\n[${args[0]} should have failed but ended with status ${status}, signal ${signal}, after ${seconds} s of wall time]`);
        return output;
      },
    });
    const pipeline = Object.assign(runPipeline({}), { with: runPipeline });
    const bare = (...args) => spawnSync(realGit, args, { cwd: personalRepository, env: isolated, encoding: 'utf8' });
    const revision = name => { const result = bare('rev-parse', '--verify', '--quiet', name); return result.status === 0 ? result.stdout.trim() : null; };
    const signedFor = (frozen, name) => {
      const folder = join(work, name);
      mkdirSync(join(folder, 'updates'), { recursive: true });
      const archive = Buffer.from('signed archive');
      const candidate = described(String(frozen.build), frozen.candidate, archive);
      writeFileSync(join(folder, 'updates', candidate.archive), archive);
      writeFileSync(join(folder, 'updates/appcast.xml'), feed(String(frozen.build)));
      writeFileSync(join(folder, 'release.json'), JSON.stringify(candidate));
      const proofFile = join(work, `${name}-update-proof.json`);
      writeFileSync(proofFile, JSON.stringify({ ...proof, previousBuild: String(frozen.previous.build), installedBuild: String(frozen.build), archiveSHA256: candidate.sha256, source: frozen.candidate }));
      return { folder, proofFile };
    };
    const planned = async (name, extra) => {
      const folder = join(work, name);
      await pipeline.with({ PERSONAL_FORCE: 'true', ...extra })('prepare', folder);
      return { folder, frozen: JSON.parse(readFileSync(join(folder, 'plan.json'))) };
    };
    return {
      commit, engineFiles, work, token, credential, realGit, isolated, git, engineCommit, engineKeys, personal, feedHead, newestPublished, unpublished, personalRepository, upstreamRepository,
      requests, releaseBodies, releases, apiCalls, hooks, calls, pipeline, printed: () => printed, bare, revision, signedFor, planned, described, feed, controller, close,
    };
  } catch (error) {
    close();
    throw error;
  }
}

test('prepare and publish authenticate every GitHub git call, as a throttled hosted runner requires', async () => {
  const fixture = await githubFixture();
  const { work, token, credential, realGit, isolated, git, engineCommit, engineKeys, personal, feedHead, newestPublished, unpublished, personalRepository, upstreamRepository, requests, releaseBodies, calls, pipeline, controller } = fixture;
  try {
    const planFolder = join(work, 'plan');
    await pipeline('prepare', planFolder);
    const frozen = JSON.parse(readFileSync(join(planFolder, 'plan.json')));
    assert.deepEqual([frozen.build, frozen.personal, frozen.feedHead, frozen.upstream], [1002, personal, feedHead, newestPublished]);
    const { folder: signed, proofFile } = fixture.signedFor(frozen, 'signed');
    await pipeline('publish', signed, planFolder, proofFile);
    const published = name => execFileSync(realGit, ['rev-parse', name], { cwd: personalRepository, env: isolated, encoding: 'utf8' }).trim();
    assert.equal(published('refs/tags/personal-1002'), frozen.candidate);
    assert.deepEqual(releaseBodies.map(body => [body.tag_name, 'target_commitish' in body, body.draft, body.prerelease]), [['personal-1002', false, true, true]], 'the release names the tag pushed with the source, so GitHub never has to create a ref');
    assert.equal(published(`refs/heads/${config.branch}`), frozen.candidate);
    assert.equal(published('refs/heads/personal-updates^'), feedHead);
    const hasFile = name => spawnSync(realGit, ['cat-file', '-e', `${frozen.candidate}:${name}`], { cwd: personalRepository, env: isolated }).status === 0;
    assert.deepEqual([hasFile('upstream-same-engine'), hasFile('upstream-published'), hasFile('upstream-unpublished')], [true, true, false], 'the merge stops at the newest upstream commit whose engine is published');
    const logged = readFileSync(calls, 'utf8').trim().split('\n').map(line => JSON.parse(line));
    const online = logged.filter(call => call.args.some(value => value.startsWith('https://')));
    assert.deepEqual(online.map(call => call.args[4]), ['clone', 'fetch', 'fetch', 'ls-remote', 'ls-remote', 'push', 'fetch', 'push']);
    for (const call of online) assert.deepEqual(call.config, { GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_COUNT: '1', GIT_CONFIG_KEY_0: 'http.https://github.com/.extraheader', GIT_CONFIG_VALUE_0: `AUTHORIZATION: basic ${credential}` }, call.args.join(' '));
    for (const call of logged.filter(value => !online.includes(value))) assert.doesNotMatch(JSON.stringify(call.config), /extraheader|AUTHORIZATION/, call.args.join(' '));
    assert.ok(requests.length >= online.length);
    for (const request of requests) assert.equal(request.authorization, `basic ${credential}`, request.path);
    const secret = new RegExp(`${token}|${credential}`);
    assert.doesNotMatch(fixture.printed() + JSON.stringify(logged.map(call => call.args)), secret);
    const written = folder => readdirSync(folder, { recursive: true, withFileTypes: true }).filter(entry => entry.isFile()).map(entry => join(entry.parentPath, entry.name));
    for (const path of [planFolder, signed, join(controller, '.git')].flatMap(written)) assert.doesNotMatch(readFileSync(path, 'latin1'), secret, path);
    const floored = join(work, 'floored');
    await pipeline.with({ PERSONAL_FORCE: 'true', PERSONAL_MIN_BUILD: '1050' })('prepare', floored);
    const refrozen = JSON.parse(readFileSync(join(floored, 'plan.json')));
    assert.equal(refrozen.build, 1050);
    assert.deepEqual([refrozen.candidate, refrozen.upstream], [refrozen.personal, newestPublished], 'the source already contains the newest upstream commit with an engine: nothing is merged');
    git('checkout', '--quiet', 'upstream');
    const fourth = engineCommit('upstream-fourth', engineKeys[3], [engineKeys[0], engineKeys[1], engineKeys[3]]);
    git('push', '--quiet', upstreamRepository, 'upstream:main');
    const planned = async (name, extra) => (await fixture.planned(name, extra)).frozen;
    const stepped = await planned('newer', {});
    assert.equal(stepped.upstream, fourth);
    assert.notEqual(stepped.candidate, stepped.personal);
    const held = await planned('held', { PERSONAL_UPSTREAM: 'none' });
    assert.deepEqual([held.candidate === held.personal, held.upstream], [true, newestPublished]);
    const capped = await planned('capped', { PERSONAL_UPSTREAM: unpublished });
    assert.deepEqual([capped.candidate === capped.personal, capped.upstream], [true, newestPublished]);
    const reached = await planned('reached', { PERSONAL_UPSTREAM: fourth });
    assert.equal(reached.upstream, fourth);
  } finally {
    fixture.close();
  }
});

test('an upstream merge that conflicts fails the plan in red, names the files and changes nothing', async () => {
  const fixture = await githubFixture();
  const { commit, engineFiles, engineKeys, git, personal, feedHead, upstreamRepository, revision } = fixture;
  try {
    git('checkout', '--quiet', 'upstream');
    engineFiles(engineKeys[3], [engineKeys[0], engineKeys[1], engineKeys[3]]);
    const clash = commit('personal', 'upstream rewrote this file');
    git('push', '--quiet', upstreamRepository, 'upstream:main');
    const output = await fixture.pipeline.fails('prepare', join(fixture.work, 'clash'));
    const named = `Upstream ${clash.slice(0, 12)} conflicts with ${config.branch} in 1 file(s): personal. Merge it into ${config.branch} by hand and push; no source branch, release or feed changed.`;
    assert.ok(output.includes(`::error title=Upstream merge needs a hand merge::${named}`), output);
    assert.equal(revision(`refs/heads/${config.branch}`), personal);
    assert.equal(revision('refs/heads/personal-updates'), feedHead);
    assert.equal(revision('refs/tags/personal-1002'), null);
  } finally {
    fixture.close();
  }
});

test('a publish that fails before the feed moves takes its tag and draft release back, and never a published release', async () => {
  const fixture = await githubFixture();
  const { releases, hooks, apiCalls, pipeline, revision, bare, feedHead } = fixture;
  const refused = () => [403, { message: 'Resource not accessible by integration', errors: [{ message: 'workflows permission' }], documentation_url: 'https://docs.github.com/rest/releases/releases#create-a-release' }];
  const tag = build => `refs/tags/personal-${build}`;
  const feedAt = () => revision('refs/heads/personal-updates');
  const dropDrafts = () => releases.splice(0, releases.length, ...releases.filter(item => !item.draft));
  try {
    const first = await fixture.planned('first', { PERSONAL_UPSTREAM: 'none' });
    assert.equal(first.frozen.candidate, first.frozen.personal);
    const build = first.frozen.build;
    const { folder, proofFile } = fixture.signedFor(first.frozen, 'first-signed');
    const publish = () => pipeline('publish', folder, first.folder, proofFile);
    const publishFails = () => pipeline.fails('publish', folder, first.folder, proofFile);

    hooks['POST releases'] = refused;
    const refusedOutput = await publishFails();
    assert.match(refusedOutput, /GitHub POST releases failed \(403\): Resource not accessible by integration \| workflows permission \| https:\/\/docs\.github\.com/);
    assert.match(refusedOutput, new RegExp(`Rolled back: deleted personal-${build}\\.`));
    assert.equal(revision(tag(build)), null, 'the refused release leaves no tag that would make the next run skip this build number');
    assert.equal(revision(`refs/heads/${config.branch}`), first.frozen.candidate, 'the source branch stays at the candidate it was fast-forwarded to');
    assert.equal(feedAt(), feedHead);
    assert.deepEqual(releases, []);
    delete hooks['POST releases'];

    hooks['POST uploads'] = () => [500, {}];
    const uploadOutput = await publishFails();
    assert.match(uploadOutput, /Release asset upload failed \(500\)/);
    assert.match(uploadOutput, new RegExp(`Rolled back: deleted the draft release 1; deleted personal-${build}\\.`));
    assert.equal(revision(tag(build)), null);
    assert.deepEqual(releases, []);

    hooks['DELETE releases/:id'] = () => [500, { message: 'a draft that will not go' }];
    const stuckOutput = await publishFails();
    assert.match(stuckOutput, /The rollback is incomplete: deleted personal-\d+; could not delete the draft release 2 \(.*a draft that will not go/);
    assert.match(stuckOutput, new RegExp(`Check personal-${build} and its release by hand`));
    assert.equal(revision(tag(build)), null, 'a draft that will not go does not keep the tag, which is what blocks the next run');
    assert.equal(releases.filter(item => item.draft).length, 1);
    delete hooks['DELETE releases/:id'];
    dropDrafts();

    const elsewhere = revision('refs/heads/main');
    assert.notEqual(elsewhere, first.frozen.candidate);
    hooks['POST uploads'] = () => { bare('update-ref', tag(build), elsewhere); return [500, {}]; };
    const movedOutput = await publishFails();
    assert.match(movedOutput, new RegExp(`The rollback is incomplete: deleted the draft release \\d+; could not delete personal-${build} \\(.*stale info`));
    assert.equal(revision(tag(build)), elsewhere, 'a tag somebody else moved is never deleted');
    bare('update-ref', '-d', tag(build));
    delete hooks['POST uploads'];
    dropDrafts();

    await publish();
    assert.equal(revision(tag(build)), first.frozen.candidate, 'the same plan publishes once the cause is gone');
    assert.deepEqual(releases.map(item => [item.tag_name, item.draft]), [[`personal-${build}`, false]]);
    assert.equal(revision('refs/heads/personal-updates^'), feedHead);

    const second = await fixture.planned('second', { PERSONAL_UPSTREAM: 'none' });
    const secondBuild = second.frozen.build;
    assert.equal(secondBuild, build + 1);
    const secondSigned = fixture.signedFor(second.frozen, 'second-signed');
    const secondFeed = feedAt();
    hooks['PATCH releases/:id'] = () => { releases.at(-1).draft = false; return [500, { message: 'the answer was lost' }]; };
    const deletesBefore = apiCalls.filter(call => call.startsWith('DELETE')).length;
    const publishedOutput = await pipeline.fails('publish', secondSigned.folder, second.folder, secondSigned.proofFile);
    assert.match(publishedOutput, /GitHub PATCH releases\/\d+ failed \(500\)/);
    assert.match(publishedOutput, new RegExp(`kept personal-${secondBuild} because release ${releases.at(-1).id} is published`));
    assert.doesNotMatch(publishedOutput, /Rolled back: deleted/);
    assert.equal(revision(tag(secondBuild)), second.frozen.candidate, 'a tag with a published release stays');
    assert.equal(apiCalls.filter(call => call.startsWith('DELETE')).length, deletesBefore, 'a published release is never deleted');
    assert.equal(feedAt(), secondFeed);
    delete hooks['PATCH releases/:id'];

    const third = await fixture.planned('third', { PERSONAL_UPSTREAM: 'none' });
    const thirdBuild = third.frozen.build;
    assert.equal(thirdBuild, secondBuild + 1);
    const thirdSigned = fixture.signedFor(third.frozen, 'third-signed');
    hooks['PATCH releases/:id'] = () => {
      const moved = bare('commit-tree', `${feedAt()}^{tree}`, '-p', feedAt(), '-m', 'somebody else published').stdout.trim();
      bare('update-ref', 'refs/heads/personal-updates', moved);
    };
    const feedOutput = await pipeline.fails('publish', thirdSigned.folder, third.folder, thirdSigned.proofFile);
    assert.match(feedOutput, new RegExp(`personal-${thirdBuild} is published and stays, but the feed was not advanced`));
    assert.equal(revision(tag(thirdBuild)), third.frozen.candidate);
    assert.equal(releases.at(-1).draft, false);
    assert.equal(apiCalls.filter(call => call.startsWith('DELETE')).length, deletesBefore);
  } finally {
    fixture.close();
  }
});

test('a nightly whose Mac jobs GitHub dropped for lack of runners is re-run, and nothing else is', async () => {
  const dropped = [{ message: 'The job was not acquired by Runner of type hosted even after multiple attempts' }];
  const fake = ({ status = 'completed', conclusion = 'failure', attempt = 3, path = nightlyPath, branch = 'main', jobs, notes, lateNotes = 0, running = 0 }) => {
    const calls = [];
    let polls = 0;
    const noteCalls = {};
    const call = async (path_, method = 'GET') => {
      calls.push(`${method} ${path_}`);
      if (path_ === 'actions/runs/48825242729') { polls += 1; return { status: polls <= running ? 'in_progress' : status, conclusion, run_attempt: attempt, path, head_branch: branch }; }
      if (path_ === `actions/runs/48825242729/attempts/${attempt}/jobs?per_page=100`) return { jobs };
      const note = /^check-runs\/(\d+)\/annotations$/.exec(path_);
      if (note) { noteCalls[note[1]] = (noteCalls[note[1]] ?? 0) + 1; return noteCalls[note[1]] <= lateNotes ? [] : notes[note[1]] ?? []; }
      if (path_ === 'actions/runs/48825242729/rerun-failed-jobs' && method === 'POST') return {};
      throw new Error(`unexpected ${method} ${path_}`);
    };
    const lines = [];
    return { calls, lines, options: { call, wait: async () => {}, log: line => lines.push(line) } };
  };
  const reran = calls => calls.includes('POST actions/runs/48825242729/rerun-failed-jobs');
  const jobs = [{ id: 1, name: 'plan', conclusion: 'success' }, { id: 2, name: 'build', conclusion: 'cancelled' }, { id: 3, name: 'gate', conclusion: 'success' }, { id: 4, name: 'sign', conclusion: 'skipped' }];

  const drop = fake({ jobs, notes: { 2: dropped } });
  assert.equal(await retryDropped('48825242729', drop.options), 'retried');
  assert.ok(reran(drop.calls));
  assert.match(drop.lines.join('\n'), /dropped build in run 48825242729 attempt 3 .*attempt 4 is queued/);

  const late = fake({ jobs, notes: { 2: dropped }, lateNotes: 2, running: 3 });
  assert.equal(await retryDropped('48825242729', late.options), 'retried', 'waits for the run to finish and for GitHub to post its note');
  assert.ok(reran(late.calls));

  const real = fake({ jobs: [...jobs, { id: 5, name: 'proof', conclusion: 'failure' }], notes: { 2: dropped, 5: [{ message: 'Process completed with exit code 1.' }] } });
  assert.equal(await retryDropped('48825242729', real.options), 'real');
  assert.ok(!reran(real.calls), 'a real failure is never re-run');

  const cancelledByHand = fake({ jobs, notes: { 2: [{ message: 'The operation was canceled.' }] } });
  assert.equal(await retryDropped('48825242729', cancelledByHand.options), 'real');
  assert.ok(!reran(cancelledByHand.calls));

  for (const conclusion of ['success', 'cancelled', 'skipped']) {
    const done = fake({ conclusion, jobs, notes: { 2: dropped } });
    assert.equal(await retryDropped('48825242729', done.options), 'nothing', conclusion);
    assert.ok(!reran(done.calls));
  }

  const spent = fake({ attempt: maxAttempts, jobs, notes: { 2: dropped } });
  assert.equal(await retryDropped('48825242729', spent.options), 'exhausted');
  assert.ok(!reran(spent.calls));

  const stuck = fake({ status: 'in_progress', jobs, notes: { 2: dropped } });
  assert.equal(await retryDropped('48825242729', stuck.options), 'unsettled');
  assert.ok(!reran(stuck.calls));

  await assert.rejects(retryDropped('48825242729', fake({ path: '.github/workflows/personal-proof.yml', jobs, notes: {} }).options), /not the personal nightly on main/);
  await assert.rejects(retryDropped('48825242729', fake({ branch: 'codex/gpui-kimchi', jobs, notes: {} }).options), /not the personal nightly on main/);
  for (const bad of ['', '12', '0123456', '48825242729; rm -rf /', '4882524272900000']) await assert.rejects(retryDropped(bad, fake({ jobs, notes: {} }).options), /is not a workflow run id/, bad);

  const alreadyRetried = fake({ attempt: 4, jobs, notes: { 2: dropped } });
  assert.equal(await retryDropped('48825242729', { ...alreadyRetried.options, attempt: '3' }), 'nothing', 'an attempt that was already retried is left alone');
  assert.ok(!reran(alreadyRetried.calls));
  const latest = fake({ jobs, notes: { 2: dropped } });
  assert.equal(await retryDropped('48825242729', { ...latest.options, attempt: '3' }), 'retried');
  assert.ok(reran(latest.calls));
  for (const bad of ['0', '-1', '3; rm -rf /', '12345', '']) await assert.rejects(retryDropped('48825242729', { ...fake({ jobs, notes: {} }).options, attempt: bad }), /is not a run attempt/, bad);
});

test('a finished nightly with runner drops goes to the retry workflow, which can re-run nothing but the nightly', () => {
  const read = name => readFileSync(new URL(`../../.github/workflows/${name}`, import.meta.url), 'utf8');
  const nightly = read('personal-nightly.yml');
  const retry = read('personal-retry.yml');
  const jobs = Object.fromEntries([...nightly.split('\njobs:\n')[1].matchAll(/^  ([a-z]+):\n([\s\S]*?)(?=^  [a-z]+:\n|$(?![\s\S]))/gm)].map(match => [match[1], match[2]]));
  assert.deepEqual(Object.keys(jobs), ['plan', 'build', 'gate', 'sign', 'proof', 'publish']);
  for (const name of Object.keys(jobs)) assert.doesNotMatch(jobs[name], /actions: write|personal-retry/, name);
  assert.match(nightly, /^name: Ardia Personal nightly\n/);
  assert.match(nightly.split('\njobs:\n')[0], /\n  schedule:\n    - cron: '17 17 \* \* \*'\n/);

  const head = retry.split('\njobs:\n')[0];
  assert.match(head, /^on:\n  workflow_run:\n    workflows: \[Ardia Personal nightly\]\n    types: \[completed\]\n  workflow_dispatch:\n    inputs:\n      run:\n        description: [^\n]+\n        type: string\n        required: true\n\npermissions:\n  contents: read\n/m);
  const job = retry.split('\njobs:\n')[1];
  assert.match(job, /^    if: github\.repository == 'FelixKewa\/ardia' && github\.ref == 'refs\/heads\/main' && \(github\.event_name == 'workflow_dispatch' \|\| github\.event\.workflow_run\.conclusion == 'failure'\)$/m);
  assert.match(job, /^    runs-on: ubuntu-latest$/m);
  assert.match(job, /^    permissions:\n      contents: read\n      actions: write$/m);
  assert.doesNotMatch(retry, /secrets\.|environment:|contents: write|write-all|continue-on-error|schedule:|pull_request|gh release|git push/);
  const steps = job.split(/^      - /m).slice(1).map(step => step.trimEnd());
  const eventEnv = /^ {10}RETRY_RUN: \$\{\{ inputs\.run \|\| github\.event\.workflow_run\.id \}\}\n {10}RETRY_ATTEMPT: \$\{\{ github\.event\.workflow_run\.run_attempt \}\}\n {8}run: /m;
  assert.match(steps[0], eventEnv);
  assert.match(steps[0], /run: '\[\[ "\$RETRY_RUN" =~ \^\[1-9\]\[0-9\]\{5,14\}\$ && \( -z "\$RETRY_ATTEMPT" \|\| "\$RETRY_ATTEMPT" =~ \^\[1-9\]\[0-9\]\{0,3\}\$ \) \]\]'$/);
  assert.match(steps.at(-1), eventEnv);
  assert.match(steps.at(-1), /run: node scripts\/personal\/retry-dropped\.mjs "\$RETRY_RUN" \$\{RETRY_ATTEMPT:\+"\$RETRY_ATTEMPT"\}$/);
  for (const step of steps) assert.doesNotMatch(step.split(/^ {8}run: /m).slice(1).join('\n'), /\$\{\{/, 'event values reach the shell only through env');
  const pinned = text => [...text.matchAll(/uses: ([\w./-]+@[0-9a-f]{40})$/gm)].map(match => match[1]);
  assert.ok(pinned(retry).every(action => pinned(nightly).includes(action)) && retry.match(/uses: /g).length === pinned(retry).length);
  const listed = JSON.parse(readFileSync(new URL('./controller-files.json', import.meta.url), 'utf8'));
  for (const file of ['.github/workflows/personal-retry.yml', 'scripts/personal/retry-dropped.mjs']) assert.ok(listed.includes(file), file);
});

test('the publish push goes through the deploy key over SSH and checks GitHub against its published host keys', () => {
  const pushed = deployKeyGit(['push', '--atomic', 'https://github.com/FelixKewa/ardia.git', 'abc:refs/tags/personal-1008'], "/tmp/key dir/it's/id", '/tmp/hosts');
  assert.deepEqual(pushed.args, ['push', '--atomic', 'git@github.com:FelixKewa/ardia.git', 'abc:refs/tags/personal-1008']);
  assert.equal(pushed.env.GIT_SSH_COMMAND, "ssh -i '/tmp/key dir/it'\\''s/id' -o IdentitiesOnly=yes -o IdentityAgent=none -o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile='/tmp/hosts' -o GlobalKnownHostsFile=/dev/null");
  const quoted = spawnSync('sh', ['-c', `printf '%s\\n' ${pushed.env.GIT_SSH_COMMAND.slice(4)}`], { encoding: 'utf8' }).stdout.split('\n');
  assert.equal(quoted[1], "/tmp/key dir/it's/id", 'the shell reads the key path back unchanged');
  const ed25519 = 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl';
  assert.equal(githubKnownHosts({ ssh_keys: [ed25519, 'ssh-ed25519 AAAA\ngithub.com ssh-rsa EVIL', 'evil.example ssh-ed25519 AAAA'] }), `github.com ${ed25519}\n`);
  for (const meta of [{}, { ssh_keys: [] }, { ssh_keys: ['not a key'] }, null]) assert.throws(() => githubKnownHosts(meta), /published no SSH host keys/);
});
