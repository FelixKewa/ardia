import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, utimesSync, writeFileSync } from 'node:fs';
import { request } from 'node:http';
import { createConnection } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { fixtureServer, installTimeoutShim, olderBuildSession, pythonTiming, readBody, sessionVersion, webkitCookiesOnDisk } from './gpui-smoke-lib.mjs';
import { READ_UBO, READY_UBO, UBO_WANT, WRITE_UBO, describeMade, makeUbo, uboWhenReady } from '../../.claude/skills/release/scripts/lib/ubo-made.mjs';

const here = fileURLToPath(new URL('.', import.meta.url));
const scratch = () => mkdtempSync(join(tmpdir(), 'ardia-smoke-lib-'));
const get = (port, path) => new Promise((done, fail) => {
  request({ host: '127.0.0.1', port, path }, response => {
    let body = '';
    response.setEncoding('utf8').on('data', chunk => { body += chunk; }).on('end', () => done({ status: response.statusCode, body }));
  }).on('error', fail).end();
});
const alive = pid => { try { process.kill(pid, 0); return true; } catch { return false; } };

test('a client that hangs up mid-request is a finished request, and any other handler error is an answered 500 the smoke can report', async () => {
  const server = fixtureServer(async (incoming, response) => {
    if (incoming.url === '/explode') throw new Error('the handler broke');
    const body = await readBody(incoming);
    response.end(`got ${body.length}`);
  });
  const port = await server.listen();
  try {
    await new Promise(done => {
      const link = createConnection({ host: '127.0.0.1', port }, () => {
        link.write('POST /cut HTTP/1.1\r\nHost: x\r\nContent-Length: 100\r\n\r\n0123456789');
        setTimeout(() => { link.destroy(); done(); }, 100);
      });
    });
    for (let waited = 0; waited < 30; waited++) await new Promise(done => setTimeout(done, 10));
    assert.deepEqual(server.failures, []);
    assert.deepEqual(await get(port, '/ok').then(({ status }) => status), 200);
    const exploded = await get(port, '/explode');
    assert.equal(exploded.status, 500);
    assert.match(exploded.body, /the handler broke/);
    assert.deepEqual(server.failures.map(String), ['Error: the handler broke']);
  } finally { await server.close(); }
});

test('the timeout shim passes a status through, exits 124 when the limit hits and takes the whole process group with it', () => {
  const directory = installTimeoutShim(join(scratch(), 'shim'));
  const run = (...args) => spawnSync(join(directory, 'timeout'), args, { encoding: 'utf8', timeout: 30000 });
  try {
    assert.equal(run('5', 'true').status, 0);
    assert.equal(run('5', 'sh', '-c', 'exit 7').status, 7);
    assert.equal(run('5', 'sh', '-c', 'echo hello').stdout, 'hello\n');
    assert.equal(run('5', '/nonexistent/program').status, 127);
    assert.equal(run('x').status, 125);
    const marker = join(directory, 'grandchild.pid');
    const started = Date.now();
    const expired = run('1', 'sh', '-c', `sleep 60 & echo $! > '${marker}'; wait`);
    assert.equal(expired.status, 124);
    assert.ok(Date.now() - started < 15000, 'the limit must end the run');
    const grandchild = Number(readFileSync(marker, 'utf8'));
    for (let waited = 0; alive(grandchild) && waited < 40; waited++) spawnSync('sleep', ['0.1']);
    assert.equal(alive(grandchild), false, 'the grandchild must be gone');
  } finally { rmSync(join(directory, '..'), { recursive: true, force: true }); }
});

test('no proof opens an IndexedDB transaction before it awaits what it stores', () => {
  const offenders = readdirSync(here).filter(name => /\.mjs$/.test(name) && !name.endsWith('.test.mjs'))
    .filter(name => /\b(?:keys|store|objectStore\([^)]*\))\(?\)?\.(?:put|add)\([^;\n]*\bawait\b/.test(readFileSync(join(here, name), 'utf8')));
  assert.deepEqual(offenders, []);
});

test('every smoke that serves a fixture checks that the server answered every request', () => {
  const smokes = readdirSync(here).filter(name => /^gpui-.*-smoke\.mjs$/.test(name) && /fixtureServer\(/.test(readFileSync(join(here, name), 'utf8')));
  assert.ok(smokes.length >= 4, smokes.join(', '));
  for (const name of smokes) assert.match(readFileSync(join(here, name), 'utf8'), /fixture\.failures/, name);
  assert.ok(existsSync(join(here, 'gpui-smoke-lib.mjs')));
});

test('the handoff fixture server prints its port at once, logs each path it is asked for and answers 200', async () => {
  const directory = scratch();
  const log = join(directory, 'requests.log');
  const child = spawn(process.execPath, [join(here, 'handoff-race-server.mjs'), log], { stdio: ['ignore', 'pipe', 'pipe'] });
  try {
    const port = await new Promise((done, fail) => {
      let text = '';
      child.stdout.on('data', chunk => { text += chunk; if (/^\d+\n/.test(text)) done(Number(text)); });
      child.once('exit', code => fail(new Error(`the server exited ${code} before printing its port`)));
      setTimeout(() => fail(new Error('no port within 10 s')), 10000).unref();
    });
    assert.ok(port > 0 && port < 65536);
    for (const path of ['/server-probe', '/late-session-tab']) assert.deepEqual(await get(port, path), { status: 200, body: '<!doctype html><title>late</title>late' });
    await new Promise(done => {
      const link = createConnection({ host: '127.0.0.1', port }, () => {
        link.write('GET /half HTTP/1.1\r\nHost: x\r\n');
        setTimeout(() => { link.destroy(); done(); }, 50);
      });
    });
    assert.equal((await get(port, '/after-abort')).status, 200);
    assert.equal(readFileSync(log, 'utf8'), '/server-probe\n/late-session-tab\n/after-abort\n');
  } finally {
    child.kill();
    rmSync(directory, { recursive: true, force: true });
  }
  const usage = spawnSync(process.execPath, [join(here, 'handoff-race-server.mjs')], { encoding: 'utf8' });
  assert.equal(usage.status, 64);
});

test('handoff-race.sh starts its node fixture server before any app, checks it, and builds no URL without a port', () => {
  const script = readFileSync(join(here, 'handoff-race.sh'), 'utf8');
  assert.equal(spawnSync('bash', ['-n', join(here, 'handoff-race.sh')], { encoding: 'utf8' }).status, 0);
  assert.doesNotMatch(script, /python3 -I -u|http\.server/);
  const at = text => script.indexOf(text);
  const server = at('handoff-race-server.mjs" "$work/requests.log"');
  assert.ok(server > 0);
  assert.ok(server < at('copy "$react_native"') && server < at('legacy-ac.mjs" launch') && server < at('"$gpui_exe" >'), 'the server starts before any app is copied or launched');
  assert.ok(at('check "the fixture server is listening') > server);
  assert.match(script, /deadline=\$\(\(SECONDS \+ 60\)\)\nuntil grep -qE '\^\[0-9\]\+\$' "\$work\/server\.port"/);
  assert.match(script, /late_url="about:blank"\n\[ -n "\$server_port" \] && late_url="http:\/\/127\.0\.0\.1:\$\{server_port\}\/late-session-tab"/);
  assert.match(script, /late_detail="skipped: no fixture server"/);
  assert.match(script, /port_now="\$\(sed -n '1\{\/\^\[0-9\]\[0-9\]\*\$\/p;\}' "\$work\/server\.port"/);
  assert.equal(script.split('late-session-tab"').filter(part => /late_url="http/.test(part.slice(-80))).length, 1, 'the late tab URL is built in one place only');
  assert.ok(!JSON.parse(readFileSync(join(here, 'controller-files.json'), 'utf8')).some(path => /handoff-race/.test(path)), 'a source-branch script, not a controller file');
});

const harness = join(here, '../../.claude/skills/release/scripts/lib/harness.sh');
const serveDir = join(here, '../../.claude/skills/release/scripts/lib/serve-dir.mjs');
const fetchRaw = (port, path, { method = 'GET', headers = {} } = {}) => new Promise((done, fail) => {
  request({ host: '127.0.0.1', port, path, method, headers }, response => {
    const chunks = [];
    response.on('data', chunk => chunks.push(chunk)).on('end', () => done({ status: response.statusCode, headers: response.headers, body: Buffer.concat(chunks) }));
  }).on('error', fail).end();
});
const startServeDir = async directory => {
  const child = spawn(process.execPath, [serveDir, directory], { stdio: ['ignore', 'pipe', 'pipe'] });
  const port = await new Promise((done, fail) => {
    let text = '';
    child.stdout.on('data', chunk => { text += chunk; if (/^\d+\n/.test(text)) done(Number(text)); });
    child.once('exit', code => fail(new Error(`serve-dir exited ${code}`)));
    setTimeout(() => fail(new Error('no port within 10 s')), 10000).unref();
  });
  return { port, stop: () => child.kill() };
};

test('serve-dir serves files with types, lengths, ranges and conditional answers, and nothing outside its folder', async () => {
  const directory = scratch();
  const pages = join(directory, 'pages');
  mkdirSync(join(pages, 'feed'), { recursive: true });
  mkdirSync(join(pages, 'sub'));
  const bytes = Buffer.from(Array.from({ length: 256 }, (_, index) => index));
  writeFileSync(join(pages, 'page.html'), '<h1>page</h1>');
  writeFileSync(join(pages, 'feed/appcast.xml'), '<rss/>');
  writeFileSync(join(pages, 'a.zip'), bytes);
  writeFileSync(join(pages, 'blob.unknown'), 'x');
  writeFileSync(join(pages, 'sub/index.html'), 'index');
  writeFileSync(join(directory, 'outside.txt'), 'secret');
  utimesSync(join(pages, 'a.zip'), new Date('2026-01-02T03:04:05Z'), new Date('2026-01-02T03:04:05Z'));
  const { port, stop } = await startServeDir(pages);
  try {
    const page = await fetchRaw(port, '/page.html');
    assert.deepEqual([page.status, page.headers['content-type'], page.headers['content-length'], page.body.toString()], [200, 'text/html', '13', '<h1>page</h1>']);
    assert.equal((await fetchRaw(port, '/feed/appcast.xml')).headers['content-type'], 'application/xml');
    assert.equal((await fetchRaw(port, '/blob.unknown')).headers['content-type'], 'application/octet-stream');
    const zip = await fetchRaw(port, '/a.zip');
    assert.deepEqual([zip.headers['content-type'], zip.headers['content-length'], zip.headers['accept-ranges'], zip.headers['last-modified']], ['application/zip', '256', 'bytes', 'Fri, 02 Jan 2026 03:04:05 GMT']);
    assert.ok(zip.body.equals(bytes));
    const head = await fetchRaw(port, '/a.zip', { method: 'HEAD' });
    assert.deepEqual([head.status, head.headers['content-length'], head.body.length], [200, '256', 0]);
    const part = await fetchRaw(port, '/a.zip', { headers: { Range: 'bytes=10-19' } });
    assert.deepEqual([part.status, part.headers['content-range'], part.headers['content-length']], [206, 'bytes 10-19/256', '10']);
    assert.ok(part.body.equals(bytes.subarray(10, 20)));
    assert.ok((await fetchRaw(port, '/a.zip', { headers: { Range: 'bytes=250-' } })).body.equals(bytes.subarray(250)));
    assert.ok((await fetchRaw(port, '/a.zip', { headers: { Range: 'bytes=-6' } })).body.equals(bytes.subarray(250)));
    assert.equal((await fetchRaw(port, '/a.zip', { headers: { Range: 'bytes=300-' } })).status, 416);
    assert.equal((await fetchRaw(port, '/a.zip', { headers: { Range: 'bytes=0-1,5-6' } })).status, 200);
    assert.equal((await fetchRaw(port, '/a.zip', { headers: { 'If-Modified-Since': zip.headers['last-modified'] } })).status, 304);
    assert.equal((await fetchRaw(port, '/a.zip', { headers: { 'If-Modified-Since': 'Thu, 01 Jan 2026 00:00:00 GMT' } })).status, 200);
    assert.equal((await fetchRaw(port, '/sub/')).body.toString(), 'index');
    for (const path of ['/missing', '/feed/', '/../outside.txt', '/%2e%2e/outside.txt', '/feed/../../outside.txt', '/%00', '/%zz']) {
      const answer = await fetchRaw(port, path);
      assert.ok([400, 404].includes(answer.status), `${path} answered ${answer.status}`);
      assert.doesNotMatch(answer.body.toString(), /secret/);
    }
    assert.equal((await fetchRaw(port, '/page.html', { method: 'POST' })).status, 501);
    await new Promise(done => {
      const link = createConnection({ host: '127.0.0.1', port }, () => {
        link.write('GET /a.zip HTTP/1.1\r\nHost: x\r\n\r\n');
        link.once('data', () => { link.destroy(); done(); });
      });
    });
    assert.equal((await fetchRaw(port, '/page.html')).status, 200);
  } finally {
    stop();
    rmSync(directory, { recursive: true, force: true });
  }
  assert.equal(spawnSync(process.execPath, [serveDir], { encoding: 'utf8' }).status, 64);
});

test('harness.sh serves a folder from node, answers for the port it found and says why when it cannot', () => {
  const directory = scratch();
  try {
    mkdirSync(join(directory, 'pages'));
    writeFileSync(join(directory, 'pages/hello.txt'), 'hello\n');
    const bash = (script, env = {}) => spawnSync('bash', ['-c', `set -euo pipefail; . '${harness}'; ${script}`], { encoding: 'utf8', timeout: 60000, env: { ...process.env, ...env } });
    const served = bash(`serve_dir '${directory}/pages'; body="$(curl -s -m 10 "http://127.0.0.1:$served_port/hello.txt")"; kill "$server"; wait "$server" 2>/dev/null || true; echo "body=$body"`);
    assert.equal(served.status, 0, served.stderr);
    assert.match(served.stdout, /^body=hello$/m);
    const port = bash('free_port; free_port');
    assert.equal(port.status, 0, port.stderr);
    const ports = port.stdout.trim().split('\n').map(Number);
    assert.ok(ports.length === 2 && ports.every(value => value > 0 && value < 65536));
    const shims = join(directory, 'shims');
    mkdirSync(shims);
    writeFileSync(join(shims, 'node'), '#!/bin/sh\necho "boom: listen EADDRINUSE" >&2\nexit 1\n', { mode: 0o755 });
    const dead = bash(`serve_dir '${directory}/pages'`, { PATH: `${shims}:${process.env.PATH}` });
    assert.notEqual(dead.status, 0);
    assert.match(dead.stderr, /error: couldn't serve .*pages: no port after \d+ s; node: .*shims\/node; server alive: no; stderr: boom: listen EADDRINUSE/);
    writeFileSync(join(shims, 'node'), '#!/bin/sh\nsleep 30\n', { mode: 0o755 });
    const started = Date.now();
    const slow = bash(`serve_dir '${directory}/pages'`, { PATH: `${shims}:${process.env.PATH}`, SERVE_DIR_SECONDS: '2' });
    assert.notEqual(slow.status, 0);
    assert.match(slow.stderr, /no port after [23] s; node: .*; server alive: yes/);
    assert.ok(Date.now() - started < 20000);
    for (const line of spawnSync('pgrep', ['-f', `${shims}/node`], { encoding: 'utf8' }).stdout.split('\n').filter(Boolean)) { try { process.kill(Number(line)); } catch {} }
  } finally { rmSync(directory, { recursive: true, force: true }); }
});

test('no script the proof job runs starts a python server or waits on python for a port', () => {
  const folder = join(here, '../../.claude/skills/release/scripts');
  const proofScripts = [join(folder, 'lib/harness.sh'), join(folder, 'carryover.sh'), join(folder, 'gpui-carryover.mjs'), join(here, 'handoff-race.sh'), ...readdirSync(here).filter(name => /^gpui-.*\.mjs$/.test(name) && name !== 'gpui-smoke-lib.mjs' && !name.endsWith('.test.mjs')).map(name => join(here, name))];
  for (const file of proofScripts) assert.doesNotMatch(readFileSync(file, 'utf8'), /http\.server|socket\.socket|SimpleHTTPRequestHandler|serve_forever/, file);
  assert.match(readFileSync(join(folder, 'lib/harness.sh'), 'utf8'), /serve-dir\.mjs/);
});

test('the carryover smoke reports how long python takes to start before anything else', () => {
  assert.match(pythonTiming(), /^INFO python3 is \S+; import http\.server took \d+\.\d\d s \((exit \d+|[A-Z]+)\)$/);
  const smoke = readFileSync(join(here, 'gpui-carryover-smoke.mjs'), 'utf8');
  assert.ok(smoke.indexOf('console.log(pythonTiming());') > 0 && smoke.indexOf('console.log(pythonTiming());') < smoke.indexOf('const report = checks();'));
});

const fakeClock = () => {
  let at = 0;
  return { now: () => at, sleep: async ms => { at += ms + 5; } };
};
const fakeUbo = ({ readyAfter = 0, lostWrites = 0, answers = {} } = {}) => {
  const calls = [];
  let readyAsked = 0;
  let writes = 0;
  let stored = { filters: '', filtersOn: true, advancedUser: false, trusted: [] };
  const inUbo = async body => {
    calls.push(body === READY_UBO ? 'ready' : body === WRITE_UBO ? 'write' : body === READ_UBO ? 'read' : 'other');
    if (body === READY_UBO) return ++readyAsked > readyAfter ? true : answers.notReady ?? false;
    if (body === WRITE_UBO) { if (++writes > lostWrites) stored = { ...UBO_WANT }; return 1; }
    if (body === READ_UBO) return stored;
    throw new Error('unexpected script');
  };
  return { inUbo, calls };
};

test('the uBO make waits until uBO says it is ready to filter, writes, reads back and writes again when the read-back is not what it wrote', async () => {
  const clock = fakeClock();
  const slow = fakeUbo({ readyAfter: 3, lostWrites: 2 });
  const made = await makeUbo(slow.inUbo, { ...clock });
  assert.deepEqual(slow.calls, ['ready', 'ready', 'ready', 'ready', 'write', 'read', 'write', 'read', 'write', 'read']);
  assert.deepEqual([made.ready.tries, made.attempts, made.matches], [4, 3, true]);
  assert.match(describeMade(made), /^uBO made: ready after 4 tries in [\d.]+ s; written 3 times in [\d.]+ s; read back as made$/);
  const quick = await makeUbo(fakeUbo().inUbo, { ...fakeClock() });
  assert.deepEqual([quick.ready.tries, quick.attempts, quick.matches], [1, 1, true]);
  assert.match(describeMade(quick), /ready after 1 try in .*; written 1 time in/);
});

test('the uBO make gives up inside its deadline and reports the exact read-back, or that uBO never answered true', async () => {
  const clock = fakeClock();
  const lost = fakeUbo({ lostWrites: 1e9 });
  const made = await makeUbo(lost.inUbo, { limitMs: 20_000, ...clock });
  assert.equal(made.matches, false);
  assert.ok(made.attempts >= 2 && made.attempts < 12, `attempts ${made.attempts}`);
  assert.deepEqual(made.readBack, { filters: '', filtersOn: true, advancedUser: false, trusted: [] });
  assert.match(describeMade(made), /read back \{"filters":"","filtersOn":true,"advancedUser":false,"trusted":\[\]\}$/);
  const never = await uboWhenReady(fakeUbo({ readyAfter: 1e9, answers: { notReady: "(uBO's dashboard didn't answer)" } }).inUbo, { limitMs: 10_000, ...fakeClock() });
  assert.equal(never.notReady, JSON.stringify("(uBO's dashboard didn't answer)"));
  assert.ok(never.tries >= 2 && never.tries <= 6);
  const stuck = await makeUbo(fakeUbo({ readyAfter: 1e9 }).inUbo, { limitMs: 6_000, ...fakeClock() });
  assert.equal(stuck.matches, false);
  assert.match(describeMade(stuck), /never answered true: false/);
});

test('the uBO scripts are idempotent, ask the dashboard for readyToFilter and carryover.mjs reads uBO only once it is ready', () => {
  assert.match(READY_UBO, /what: "readyToFilter"/);
  assert.match(WRITE_UBO, /filter\(\(h\) => h !== "carryover\.example"\)\.concat\("carryover\.example"\)/);
  assert.match(WRITE_UBO, /"\|\|carryover-ads\.example\^\\n##\.carryover-banner"/);
  const source = readFileSync(join(here, '../../.claude/skills/release/scripts/carryover.mjs'), 'utf8');
  assert.match(source, /report\.madeUbo = await makeUbo\(inUbo\)/);
  assert.match(source, /async function readUbo\(\) \{\n  const ready = await uboWhenReady\(inUbo\);\n  const value = await inUbo\(READ_UBO\);/);
  assert.equal(source.match(/inUbo\(READ_UBO\)/g).length, 1);
  assert.equal(source.match(/await readUbo\(\)/g).length, 1);
  assert.match(source, /JSON\.stringify\(UBO_WANT\)/);
  assert.match(source, /\(made: \$\{JSON\.stringify\(report\.madeUbo\)\}\)/);
  const inPage = source.slice(source.indexOf('async function inPage'), source.indexOf('const window ='));
  assert.match(inPage, /Date\.now\(\) \+ 90_000/);
});

test('a smoke holds the Mac awake while it runs, so a sleeping laptop cannot turn a deadline into a failure', { skip: process.platform !== 'darwin' }, async () => {
  const library = fileURLToPath(new URL('./gpui-smoke-lib.mjs', import.meta.url));
  const child = spawn(process.execPath, ['--input-type=module', '-e', `await import(${JSON.stringify(library)}); setTimeout(() => {}, 30000);`], { stdio: 'ignore' });
  const holders = () => spawnSync('pgrep', ['-P', String(child.pid), 'caffeinate'], { encoding: 'utf8' }).stdout.split('\n').filter(Boolean);
  const until = async (done, seconds) => {
    for (let waited = 0; waited < seconds * 10 && !done(); waited++) await new Promise(resolve => setTimeout(resolve, 100));
    return done();
  };
  try {
    assert.ok(await until(() => holders().length === 1, 10), 'the smoke library starts one caffeinate');
    const [holder] = holders();
    const command = spawnSync('ps', ['-o', 'command=', '-p', holder], { encoding: 'utf8' }).stdout.trim();
    assert.match(command, new RegExp(`caffeinate -i -s -w ${child.pid}$`));
    child.kill('SIGKILL');
    assert.ok(await until(() => spawnSync('kill', ['-0', holder], { stdio: 'ignore' }).status !== 0, 10), 'caffeinate ends with the smoke that started it');
  } finally {
    child.kill('SIGKILL');
  }
});

test('a session written by a newer format is what makes going back expect the older build\'s own session', () => {
  const work = mkdtempSync(join(tmpdir(), 'ardia-session-format-fixture-'));
  try {
    const write = (name, text) => { writeFileSync(join(work, name), text); return join(work, name); };
    assert.equal(sessionVersion(write('v12.json', JSON.stringify({ version: 12, tabs: [] }))), 12);
    assert.equal(sessionVersion(write('text.json', JSON.stringify({ version: '11' }))), 11);
    for (const text of ['{', '[]', JSON.stringify({}), JSON.stringify({ version: 'x' }), JSON.stringify({ version: 1.5 })]) assert.equal(sessionVersion(write('bad.json', text)), 0, text);
    assert.equal(sessionVersion(join(work, 'absent.json')), 0);
    assert.equal(olderBuildSession('gpui', 11, 12), 'session-older-build-v11.json');
    assert.equal(olderBuildSession('gpui', 12, 12), null);
    assert.equal(olderBuildSession('gpui', 12, 11), null);
    assert.equal(olderBuildSession('gpui', 0, 12), null, 'an unreadable previous session is never taken for an older format');
    assert.equal(olderBuildSession('react-native', 11, 12), null);
  } finally { rmSync(work, { recursive: true, force: true }); }
});

test('the carryover smoke asks the previous gpui build for the session it wrote, the data the candidate wrote and an untouched candidate session when the format changed', () => {
  const smoke = readFileSync(new URL('./gpui-carryover-smoke.mjs', import.meta.url), 'utf8');
  assert.match(smoke, /previousVersion = sessionVersion\(join\(data, "session\.json"\)\)/);
  assert.match(smoke, /candidateVersion = sessionVersion\(join\(data, "session\.json"\)\)/);
  assert.match(smoke, /going back across the session format change \(v\$\{candidateVersion\} to v\$\{previousVersion\}\)/);
  assert.match(smoke, /readAll\("back", Object\.fromEntries\(pages\.map\(page => \[page\.tab, page\.path\]\)\), \{ pc: \["pfresh"\], pk: \["kfresh"\] \}\)/);
  assert.match(smoke, /the previous app changed the candidate's session\.json/);
  assert.match(smoke, /the previous app kept no \$\{older\} beside the candidate's session/);
  assert.match(smoke, /going back, the previous \$\{previousKind\} build restores every window and reads everything, the candidate's writes included/);
  assert.match(smoke, /pages that reported while \$\{phase\} was served/);
  assert.match(smoke, /INFO Chromium in the previous app/);
});

test('the carryover waits for a WebKit cookie to be on disk and says so when it never lands', async () => {
  const home = mkdtempSync(join(tmpdir(), 'ardia-cookie-home-'));
  const saved = process.env.HOME;
  process.env.HOME = home;
  try {
    const bundleId = 'dev.ardia.smoke.cookie.test';
    const folder = join(home, 'Library', 'WebKit', bundleId, 'Cookies');
    await assert.rejects(webkitCookiesOnDisk(bundleId, ['kfresh_persist'], 400), /Timed out waiting for the WebKit cookies kfresh_persist to reach disk/);
    mkdirSync(folder, { recursive: true });
    writeFileSync(join(folder, 'Cookies.binarycookies'), 'pk_persist=1');
    await assert.rejects(webkitCookiesOnDisk(bundleId, ['pk_persist', 'kfresh_persist'], 400), /kfresh_persist to reach disk/);
    const landing = new Promise(done => setTimeout(done, 300)).then(() => writeFileSync(join(folder, 'Cookies.binarycookies'), 'pk_persist=1 kfresh_persist=2'));
    await Promise.all([webkitCookiesOnDisk(bundleId, ['pk_persist', 'kfresh_persist'], 5000), landing]);
  } finally {
    if (saved === undefined) delete process.env.HOME; else process.env.HOME = saved;
    rmSync(home, { recursive: true, force: true });
  }
});
