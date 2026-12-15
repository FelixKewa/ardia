import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { request } from 'node:http';
import { createConnection } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { fixtureServer, olderBuildSession, readBody, sessionVersion, webkitCookiesOnDisk } from './gpui-smoke-lib.mjs';

const here = fileURLToPath(new URL('.', import.meta.url));
const get = (port, path) => new Promise((done, fail) => {
  request({ host: '127.0.0.1', port, path }, response => {
    let body = '';
    response.setEncoding('utf8').on('data', chunk => { body += chunk; }).on('end', () => done({ status: response.statusCode, body }));
  }).on('error', fail).end();
});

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

test('no script the proof job runs starts a python server or waits on python for a port', () => {
  const proofScripts = readdirSync(here).filter(name => /^gpui-.*\.mjs$/.test(name) && !name.endsWith('.test.mjs')).map(name => join(here, name));
  assert.ok(proofScripts.length >= 4, proofScripts.join(', '));
  for (const file of proofScripts) assert.doesNotMatch(readFileSync(file, 'utf8'), /http\.server|socket\.socket|SimpleHTTPRequestHandler|serve_forever/, file);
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
