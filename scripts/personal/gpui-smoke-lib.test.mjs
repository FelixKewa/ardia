import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { readdirSync, readFileSync, existsSync, mkdtempSync, rmSync } from 'node:fs';
import { request } from 'node:http';
import { createConnection } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { fixtureServer, installTimeoutShim, readBody } from './gpui-smoke-lib.mjs';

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
    await new Promise(done => setTimeout(done, 300));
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
