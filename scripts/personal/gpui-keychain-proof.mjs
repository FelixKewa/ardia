#!/usr/bin/env node
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { homedir } from 'node:os';
import { basename, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { session } from '../lib/instance.mjs';
import { gpuiSession } from './gpui-smoke-lib.mjs';
import { collectCode, designatedRequirement, entitlementsFor } from './signing-policy.mjs';

const bundleIdentifier = 'com.ardia.browser';
const safeStorage = ['-s', 'Ardia Safe Storage', '-a', 'Ardia'];
const lsregister = '/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister';

const OPENSSL = '/usr/bin/openssl';

export function runTool(tool, args, options = {}) {
  try {
    return execFileSync(tool, args, { encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'], timeout: 300000, ...options });
  } catch (failure) {
    const said = String(failure.stderr ?? '').split('\n').map(line => line.trim()).filter(Boolean).slice(0, 6).join(' | ').slice(0, 700);
    throw new Error(`${basename(tool)} ${args[0]} failed (${failure.status !== null && failure.status !== undefined ? `status ${failure.status}` : failure.signal ?? failure.code ?? 'no status'})${said ? `: ${said}` : ''}`);
  }
}

export function createIdentity({ openssl = OPENSSL, directory, password }) {
  const key = join(directory, 'identity.pem');
  const certificate = join(directory, 'certificate.pem');
  const bundle = join(directory, 'identity.p12');
  const environment = { PATH: '/usr/bin:/bin', HOME: process.env.HOME ?? directory, PROOF_PASSWORD: password };
  runTool(openssl, ['req', '-new', '-x509', '-newkey', 'rsa:2048', '-nodes', '-sha256', '-days', '1', '-subj', '/CN=Ardia Keychain Proof/', '-addext', 'basicConstraints=critical,CA:FALSE',
    '-addext', 'keyUsage=critical,digitalSignature', '-addext', 'extendedKeyUsage=codeSigning', '-keyout', key, '-out', certificate], { env: environment });
  runTool(openssl, ['pkcs12', '-export', '-passout', 'env:PROOF_PASSWORD', '-inkey', key, '-in', certificate,
    '-keypbe', 'PBE-SHA1-3DES', '-certpbe', 'PBE-SHA1-3DES', '-macalg', 'sha1', '-out', bundle], { env: environment });
  const der = execFileSync(openssl, ['x509', '-in', certificate, '-outform', 'DER'], { env: environment });
  return { bundle, leaf: createHash('sha1').update(der).digest('hex'), pin: createHash('sha256').update(der).digest('hex') };
}

const quietSettings = { restoreSession: true, engineSwitchCarriesSiteData: false, warnBeforeQuitting: false, warnBeforeClosingWindow: false };

export function previousSession(page, webkitOrigin) {
  return session({ windows: [{ id: 'w1' }], tabs: [{ id: 't1', title: 't1', url: page }], settings: { ...quietSettings, websiteEngines: { [webkitOrigin]: 'webkit' } } });
}

export function candidateSession(cookiePage, cryptoPage, webkitOrigin) {
  return gpuiSession({
    windows: [{ id: 'w1', profileId: 'default' }, { id: 'w2', profileId: 'default' }],
    tabs: [{ id: 'cookie', windowId: 'w1', url: cookiePage, engine: 'chromium' }, { id: 'crypto', windowId: 'w2', url: cryptoPage, engine: 'webkit' }],
    settings: { ...quietSettings, cliControl: false, warnBeforeClosingLastTab: false, websiteEngines: { [webkitOrigin]: 'webkit' } },
  });
}

export function refusal({ platform, environment, home, exists, running }) {
  if (platform !== 'darwin' || environment.GITHUB_ACTIONS !== 'true' || environment.RUNNER_ENVIRONMENT !== 'github-hosted') {
    return 'it replaces the default keychain, so it runs only on a hosted GitHub macOS runner';
  }
  const support = join(home, 'Library/Application Support');
  const held = ['com.ardia.browser', 'com.ardia.browser.preview-import.lock', 'Ardia'].find(name => exists(join(support, name)));
  if (held) return `browser data already exists (${held})`;
  return running ? 'an Ardia process is already running' : null;
}

async function prove(previousArgument, candidateArgument) {
  const home = homedir();
  const reason = refusal({ platform: process.platform, environment: process.env, home, exists: existsSync, running: spawnSync('pgrep', ['-x', 'Ardia']).status !== 1 });
  if (reason) throw new Error(`The keychain proof stopped before changing anything: ${reason}.`);
  console.log('STEP the runner is clean: hosted, no browser data, no Ardia process');
  const data = join(home, 'Library/Application Support/com.ardia.browser');
  const run = runTool;
  const step = name => console.log(`STEP ${name}`);
  const quoted = text => text.split('\n').map(line => line.trim().replace(/^"|"$/g, '')).filter(Boolean);
  const info = app => JSON.parse(run('plutil', ['-convert', 'json', '-o', '-', join(app, 'Contents/Info.plist')]));
  const sleep = ms => new Promise(done => setTimeout(done, ms));
  const until = async (name, test, timeout = 120000) => {
    for (const end = Date.now() + timeout; Date.now() < end; await sleep(500)) {
      const answer = await test();
      if (answer) return answer;
    }
    throw new Error(`Timed out waiting for ${name}.`);
  };

  const work = realpathSync(mkdtempSync('/tmp/ardia-keychain-proof-'));
  const keychain = join(work, 'proof.keychain-db');
  const password = randomBytes(32).toString('base64url');
  const search = quoted(run('security', ['list-keychains', '-d', 'user']));
  const [original] = quoted(run('security', ['default-keychain', '-d', 'user']));
  const copies = [];
  const requests = [];
  let phase = 'before';
  let value;
  const server = createServer((request, response) => {
    const url = new URL(request.url, 'http://localhost');
    const chunks = [];
    request.on('data', chunk => chunks.push(chunk));
    request.on('end', () => {
      requests.push({ phase, path: url.pathname, cookie: request.headers.cookie ?? '', body: Buffer.concat(chunks).toString() });
      const headers = { 'Cache-Control': 'no-store', 'Content-Type': url.pathname.endsWith('.js') ? 'text/javascript' : 'text/html' };
      if (url.pathname === '/cookie' && phase === 'before') headers['Set-Cookie'] = `ardia_proof=${value}; Max-Age=3600; Path=/`;
      response.writeHead(200, headers);
      response.end(url.pathname === '/crypto.js' ? cryptoScript : url.pathname === '/crypto' ? '<!doctype html><title>Key proof</title><script src="/crypto.js"></script>' : '<!doctype html><title>Cookie proof</title>');
    });
  });
  const cryptoScript = `(async () => {
  const finished = request => new Promise((done, fail) => { request.onsuccess = () => done(request.result); request.onerror = () => fail(request.error); });
  const result = { webKit: !navigator.userAgent.includes('Chrome/') };
  try {
    const opening = indexedDB.open('keychain-proof', 1);
    opening.onupgradeneeded = () => opening.result.createObjectStore('keys');
    const database = await finished(opening);
    const keys = () => database.transaction('keys', 'readwrite').objectStore('keys');
    let saved = await finished(keys().get('key'));
    result.state = saved === undefined ? 'stored now' : 'stored earlier';
    if (saved === undefined) {
      const key = await crypto.subtle.generateKey({ name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
      const iv = crypto.getRandomValues(new Uint8Array(12));
      const box = await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, key, new TextEncoder().encode('proof'));
      await finished(keys().put({ key, iv, box }, 'key'));
      saved = await finished(keys().get('key'));
    }
    result.usable = new TextDecoder().decode(await crypto.subtle.decrypt({ name: 'AES-GCM', iv: saved.iv }, saved.key, saved.box)) === 'proof';
  } catch (error) { result.error = error.name + ': ' + String(error.message).slice(0, 160); }
  await fetch('/result', { method: 'POST', body: JSON.stringify(result) });
})();
`;

  const processes = app => run('ps', ['-axo', 'pid=,command=']).split('\n').flatMap(line => {
    const [pid, ...command] = line.trim().split(' ');
    return command.join(' ').startsWith(join(app, 'Contents')) ? [{ pid: Number(pid), main: command.join(' ').startsWith(join(app, 'Contents/MacOS/Ardia')) }] : [];
  });
  const signal = (app, name) => {
    for (const { pid, main } of processes(app)) if (main) try { process.kill(pid, name); } catch {}
  };
  const quit = async app => {
    signal(app, 'SIGTERM');
    for (const end = Date.now() + 30000; Date.now() < end && processes(app).length; await sleep(500));
    signal(app, 'SIGKILL');
    await until('the app to quit', () => processes(app).length === 0, 60000);
  };

  const diagnose = () => {
    try {
      for (const name of readdirSync(work).filter(entry => entry.endsWith('.log')).sort()) {
        console.log(`--- ${name}, last 20 lines`);
        console.log(readFileSync(join(work, name), 'utf8').split('\n').slice(-20).join('\n'));
      }
      console.log(`--- requests the fixture saw: ${requests.map(entry => `${entry.phase} ${entry.path}${entry.cookie ? ' (cookie)' : ''}`).join(', ') || 'none'}`);
    } catch {}
  };

  try {
    const { bundle, leaf, pin } = createIdentity({ directory: work, password });
    step(`the throwaway identity is made with ${run(OPENSSL, ['version']).trim()}`);
    run('security', ['create-keychain', '-p', password, keychain]);
    run('security', ['set-keychain-settings', '-lut', '3600', keychain]);
    run('security', ['unlock-keychain', '-p', password, keychain]);
    run('security', ['import', bundle, '-k', keychain, '-P', password, '-T', '/usr/bin/codesign']);
    run('security', ['set-key-partition-list', '-S', 'apple-tool:,apple:,codesign:', '-s', '-k', password, keychain]);
    run('security', ['list-keychains', '-d', 'user', '-s', keychain, ...search]);
    run('security', ['default-keychain', '-d', 'user', '-s', keychain]);
    step('the throwaway keychain holds the identity and is the default');

    const resign = (source, folder) => {
      const app = join(work, folder, 'Ardia.app');
      mkdirSync(join(work, folder));
      run('ditto', [realpathSync(source), app]);
      copies.push(app);
      const plist = join(app, 'Contents/Info.plist');
      assert.equal(info(app).ACPersonalBuild, true, `${folder} is a personal build`);
      for (const [key, kind, text] of [['ACPersonalSigningCertificateSHA256', '-string', pin], ['SUFeedURL', '-string', 'https://updates.invalid/appcast.xml'], ['SUEnableAutomaticChecks', '-bool', 'false'], ['SUAutomaticallyUpdate', '-bool', 'false']]) run('plutil', ['-replace', key, kind, text, plist]);
      const { binaries, bundles } = collectCode(app);
      const granted = new Map([...binaries, ...bundles].map(path => {
        const xml = run('codesign', ['-d', '--entitlements', '-', '--xml', path]);
        return [path, xml.trim() ? JSON.parse(run('plutil', ['-convert', 'json', '-o', '-', '-'], { input: xml })) : {}];
      }));
      for (const [index, path] of [...binaries, ...bundles].entries()) {
        const entitlements = join(work, `${folder}-${index}.plist`);
        writeFileSync(entitlements, run('plutil', ['-convert', 'xml1', '-o', '-', '-'], { input: JSON.stringify(entitlementsFor(app, path, granted.get(path))) }));
        const nested = join(path, 'Contents/Info.plist');
        const identifier = path === app ? bundleIdentifier : existsSync(nested) ? JSON.parse(run('plutil', ['-convert', 'json', '-o', '-', nested])).CFBundleIdentifier : `${bundleIdentifier}.code.${createHash('sha256').update(path.slice(app.length)).digest('hex').slice(0, 16)}`;
        run('codesign', ['--force', '--sign', leaf, '--keychain', keychain, '--timestamp=none', '--options', 'runtime', '--entitlements', entitlements, '--identifier', identifier, '--requirements', '=' + designatedRequirement(identifier, leaf), path]);
      }
      run('codesign', ['--verify', '--deep', '--strict', '-R', '=' + designatedRequirement(bundleIdentifier, leaf).replace('designated => ', ''), app]);
      const hash = /^CDHash=([a-f0-9]{40})$/m.exec(spawnSync('codesign', ['-dvvv', app], { encoding: 'utf8' }).stderr)?.[1];
      assert.ok(hash, `${folder} has a code directory hash`);
      return { app, hash };
    };
    const previous = resign(previousArgument, 'previous');
    step(`the previous app is re-signed (${previous.hash.slice(0, 12)})`);
    const candidate = resign(candidateArgument, 'candidate');
    step(`the candidate is re-signed (${candidate.hash.slice(0, 12)})`);
    assert.notEqual(previous.hash, candidate.hash, 'the update changes the code the keychain knows');
    assert.equal(info(candidate.app).ArdiaMacApp, 'gpui', 'the candidate is the GPUI app');

    await new Promise((done, fail) => { server.once('error', fail); server.listen(0, '127.0.0.1', done); });
    const port = server.address().port;
    const cookiePage = `http://127.0.0.1:${port}/cookie`;
    const cryptoPage = `http://localhost:${port}/crypto`;
    value = randomBytes(16).toString('hex');
    mkdirSync(data, { recursive: true, mode: 0o700 });
    const webkitOrigin = `http://localhost:${port}`;
    const seedPrevious = page => writeFileSync(join(data, 'session.json'), JSON.stringify(previousSession(page, webkitOrigin)));
    const seedCandidate = () => writeFileSync(join(data, 'session.json'), JSON.stringify(candidateSession(cookiePage, cryptoPage, webkitOrigin)));
    writeFileSync(join(data, 'onboarding.json'), JSON.stringify({ version: 1, completedAt: 1 }));
    writeFileSync(join(data, 'telemetry.json'), JSON.stringify({ sharing: false, installId: null, decidedAt: 1, askDoneAt: 1 }));
    const sealed = join(data, 'Chromium/WebCrypto Master Key');
    const sealedKey = () => {
      const bytes = readFileSync(sealed);
      assert.deepEqual([bytes.length, bytes.subarray(0, 9).toString('latin1')], [53, 'ArdiaWCK\x01'], 'the WebCrypto key file is sealed');
      return createHash('sha256').update(bytes).digest('hex');
    };
    const receipt = app => {
      let saved;
      try { saved = JSON.parse(readFileSync(join(data, 'personal-launch.json'), 'utf8')); }
      catch { return null; }
      return processes(app).some(({ pid, main }) => main && pid === saved.pid) ? saved : null;
    };
    const open = async (app, name) => {
      const log = join(work, `${name}.log`);
      run('open', ['-n', '--stdout', log, '--stderr', log, app]);
      await until(`${name} to start`, () => processes(app).some(({ main }) => main));
    };
    const requested = async (path, app, page) => {
      const seen = () => requests.find(entry => entry.phase === phase && entry.path === path);
      try { return await until(`the ${phase} ${path} request`, seen, 60000); }
      catch {
        step(`the ${phase} ${path} page was not restored from the seeded session, so it is opened by address`);
        run('open', ['-a', app, page]);
        return until(`the ${phase} ${path} request after opening it by address`, seen, 90000);
      }
    };
    const storedPrefix = () => readdirSync(join(data, 'Chromium'), { recursive: true }).filter(name => name.endsWith('/Cookies'))
      .map(name => spawnSync('sqlite3', ['-readonly', join(data, 'Chromium', name), "select hex(substr(encrypted_value,1,3)) from cookies where name='ardia_proof'"], { encoding: 'utf8' }).stdout.trim()).find(Boolean);

    seedPrevious(cookiePage);
    await open(previous.app, 'previous-first');
    await requested('/cookie', previous.app, cookiePage);
    await sleep(35000);
    await quit(previous.app);
    assert.equal(storedPrefix(), '763130', 'the previous app seals the cookie with Ardia Safe Storage');
    run('security', ['find-generic-password', ...safeStorage, keychain]);
    seedPrevious(cryptoPage);
    await open(previous.app, 'previous-second');
    assert.deepEqual(JSON.parse((await requested('/result', previous.app, cryptoPage)).body), { webKit: true, state: 'stored now', usable: true });
    await until('the sealed WebCrypto key', () => existsSync(sealed));
    const sealedBefore = sealedKey();
    await sleep(5000);
    await quit(previous.app);
    console.log('PASS the previous app created Ardia Safe Storage in the proof keychain and sealed a cookie and a WebCrypto key');

    run('security', ['set-generic-password-partition-list', '-S', `cdhash:${previous.hash},cdhash:${candidate.hash}`, ...safeStorage, '-k', password, keychain]);
    rmSync(join(data, 'personal-launch.json'), { force: true });
    phase = 'after';
    seedCandidate();
    await open(candidate.app, 'candidate');
    assert.equal((await requested('/cookie', candidate.app, cookiePage)).cookie, `ardia_proof=${value}`, 'the GPUI app decrypts the cookie the previous app sealed');
    assert.deepEqual(JSON.parse((await requested('/result', candidate.app, cryptoPage)).body), { webKit: true, state: 'stored earlier', usable: true }, 'the stored WebCrypto key still opens');
    const saved = await until('the launch receipt', () => {
      const current = receipt(candidate.app);
      return current?.webCrypto?.requested ? current : null;
    });
    assert.deepEqual([saved.version, saved.launch, saved.mockKeychain, saved.safeStorageReads, saved.webCrypto.source, saved.build], [1, 'verified', false, 1, 'file', info(candidate.app).CFBundleVersion]);
    assert.equal(spawnSync('pgrep', ['-x', 'SecurityAgent']).status, 1, 'no keychain prompt is waiting');
    assert.equal(sealedKey(), sealedBefore, 'the WebCrypto key file is read, not replaced');
    await quit(candidate.app);
    console.log('PASS after one partition-list approval the GPUI app is verified, reads Ardia Safe Storage once and uses the sealed WebCrypto key');
  } catch (error) {
    diagnose();
    throw error;
  } finally {
    for (const app of copies) {
      for (const { pid } of processes(app)) try { process.kill(pid, 'SIGKILL'); } catch {}
      spawnSync(lsregister, ['-u', app]);
    }
    server.closeAllConnections();
    server.close();
    if (original) spawnSync('security', ['default-keychain', '-d', 'user', '-s', original]);
    if (search.length) spawnSync('security', ['list-keychains', '-d', 'user', '-s', ...search]);
    if (existsSync(keychain)) spawnSync('security', ['delete-keychain', keychain]);
    if (copies.length) rmSync(data, { recursive: true, force: true });
    rmSync(work, { recursive: true, force: true });
  }
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  const [previous, candidate, ...rest] = process.argv.slice(2);
  if (!previous || !candidate || rest.length) {
    console.error('Usage: node scripts/personal/gpui-keychain-proof.mjs <previous Ardia.app> <candidate Ardia.app>\n\nRuns only on a hosted GitHub macOS runner.');
    process.exit(64);
  }
  try { await prove(resolve(previous), resolve(candidate)); }
  catch (error) {
    console.error(`FAIL ${error.message}`);
    process.exitCode = 1;
  }
}
