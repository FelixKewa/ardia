#!/usr/bin/env node
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  GpuiApp, checks, fixtureServer, forgetCopy, gpuiSession, kindOf, openMasterKey, readBody, releaseIdentity,
  scratchRoot, sealMasterKey, seedGpuiData, shortData, testCopy, until, usage,
} from "./gpui-smoke-lib.mjs";

const { apps: [source], release } = usage(`Usage: node scripts/personal/gpui-webcrypto-smoke.mjs <Ardia.app> [--release]

Runs a hidden test copy of the GPUI app with ARDIA_TEST=keychain=file and its stand-in key
files: WebKit asks the app for its WebCrypto key (personal.state webCrypto.requested), the old
WebKit key is migrated into a sealed key file in the old app's format, CryptoKeys stored in
IndexedDB by a page and a service worker survive a restart, a sealed key file made in the old
app's format is read rather than replaced, and a different sealed key shuts the stored keys.`, 1);

const report = checks();
const scratch = scratchRoot("webcrypto");
const root = scratch.dir;
const data = shortData(join(root, "d"));
const engineData = join(data, "Chromium");
const sealedPath = join(engineData, "WebCrypto Master Key");
const keychainLog = join(engineData, "Test App Keychain Log");
const secret = Buffer.from(randomBytes(16).toString("base64"));
const oldWebKitKey = randomBytes(16);

const exercise = `async name => {
  const finished = request => new Promise((done, fail) => { request.onsuccess = () => done(request.result); request.onerror = () => fail(request.error); });
  let step = "open";
  try {
    const opening = indexedDB.open("webcrypto-smoke-" + name, 1);
    opening.onupgradeneeded = () => opening.result.createObjectStore("keys");
    const database = await finished(opening);
    const keys = () => database.transaction("keys", "readwrite").objectStore("keys");
    step = "read";
    let saved = await finished(keys().get("key"));
    const state = saved === undefined ? "stored now" : "stored earlier";
    if (saved === undefined) {
      step = "store";
      const key = await crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
      const iv = crypto.getRandomValues(new Uint8Array(12));
      const box = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, key, new TextEncoder().encode(name));
      await finished(keys().put({ key, iv, box }, "key"));
      step = "read back";
      saved = await finished(keys().get("key"));
    }
    if (!saved?.key) return { name, state, usable: false };
    step = "decrypt";
    const plain = await crypto.subtle.decrypt({ name: "AES-GCM", iv: saved.iv }, saved.key, saved.box);
    return { name, state, usable: new TextDecoder().decode(plain) === name, extractable: saved.key.extractable };
  } catch (error) {
    return { name, state: "failed to " + step, usable: false, error: error.name };
  }
}`;
const workerScript = `const exercise = ${exercise};
oninstall = () => skipWaiting();
onmessage = event => event.waitUntil(exercise("worker").then(result => event.source.postMessage(result)));
`;
const pageScript = `(async () => {
  const exercise = ${exercise};
  const worker = async () => {
    await navigator.serviceWorker.register("/worker.js");
    const registration = await navigator.serviceWorker.ready;
    return new Promise(done => { navigator.serviceWorker.onmessage = event => done(event.data); registration.active.postMessage("run"); });
  };
  const within = (name, run) => Promise.race([run(), new Promise(done => setTimeout(() => done({ name, state: "no answer", usable: false }), 20000))]);
  const results = [await within("page", () => exercise("page")), await within("worker", worker)];
  await fetch("/report", { method: "POST", body: JSON.stringify({ served: document.documentElement.dataset.served, webKit: navigator.vendor === "Apple Computer, Inc.", results }) });
})();
`;
const refusal = `fetch("/report", { method: "POST", body: JSON.stringify({ served: document.documentElement.dataset.served, refused: true }) });\n`;

let keychainLines = 0;
const keychainReads = () => existsSync(keychainLog) ? readFileSync(keychainLog, "utf8").trim().split("\n").filter(Boolean).slice(keychainLines) : [];
let served = "";
const reports = new Map();
const fixture = fixtureServer(async (request, response) => {
  const path = new URL(request.url, "http://127.0.0.1").pathname;
  const send = (type, body) => {
    response.writeHead(200, { "Content-Type": type, "Cache-Control": "no-store" });
    response.end(body);
  };
  if (request.method === "POST") {
    const found = JSON.parse(await readBody(request));
    reports.set(found.served, found);
    response.writeHead(204);
    return response.end();
  }
  if (path === "/page.js") return send("text/javascript", keychainReads().some(line => line.startsWith("resolved ")) ? pageScript : refusal);
  if (path === "/worker.js") return send("text/javascript", workerScript);
  send("text/html", `<!doctype html><html data-served="${served}"><meta charset="utf-8"><title>WebCrypto fixture</title><p>Isolated WebCrypto key test</p><script src="/page.js"></script>`);
});

let copy;
let app;
const unreadable = () => readdirSync(engineData).filter(name => name.includes(".unreadable-"));
const phase = async (name, { source: wanted, reads, expected }) => {
  served = name;
  await app.start();
  const state = await until("WebKit to ask for the key", async () => {
    const found = await app.call("personal.state");
    return found?.webCrypto?.requested === true ? found : null;
  }, 60_000);
  const seen = await until(`the ${name} result`, () => reports.get(name), 90_000, 250);
  assert.equal((await app.quit()).how, "quit", "the app must quit cleanly so that its data is saved");
  const lines = keychainReads();
  keychainLines += lines.length;
  console.log(`${name}: ${JSON.stringify(seen.results ?? seen)}; personal.state ${JSON.stringify({ launch: state.launch, mockKeychain: state.mockKeychain, webCrypto: state.webCrypto })}; stand-in reads ${JSON.stringify(lines)}`);
  assert.notEqual(seen.refused, true, "the app had not resolved its key before the page loaded");
  assert.equal(seen.webKit, true, "the fixture must run on WebKit");
  assert.equal(state.mockKeychain, true, "a scratch instance must use the mock keychain");
  assert.deepEqual(state.webCrypto, { source: wanted, requested: true });
  assert.deepEqual(lines, reads);
  assert.deepEqual(seen.results.map(result => result.name), ["page", "worker"]);
  for (const outcome of seen.results) expected(outcome);
  assert.deepEqual(unreadable(), [], "no key file may be set aside");
};
const works = state => outcome => assert.deepEqual(outcome, { name: outcome.name, state, usable: true, extractable: false });
const shut = outcome => {
  assert.equal(outcome.usable, false, `${outcome.name}: the stored key must not open under another key`);
  assert(["stored earlier", "failed to read"].includes(outcome.state), `${outcome.name}: ${outcome.state}`);
};

try {
  if (release) await report.check("the app is a signed personal GPUI release candidate", () => releaseIdentity(source, "gpui"));
  assert.equal(kindOf(source), "gpui", "this smoke drives the GPUI app (ArdiaMacApp=gpui)");
  const port = await fixture.listen();
  const base = `http://127.0.0.1:${port}`;
  copy = testCopy(source, join(root, "copy"), { kind: "gpui", label: "webcrypto", data });
  seedGpuiData(data, gpuiSession({
    tabs: [{ id: "fixture", url: `${base}/`, engine: "webkit" }],
    settings: { websiteEngines: { [base]: "webkit" } },
  }));
  mkdirSync(engineData, { recursive: true, mode: 0o700 });
  writeFileSync(join(engineData, "Test Safe Storage Key"), secret, { mode: 0o600 });
  writeFileSync(join(engineData, "Test WebCrypto Master Key"), oldWebKitKey.toString("base64"), { mode: 0o600 });
  app = new GpuiApp(copy, { log: join(root, "app.log"), env: { ARDIA_TEST: "keychain=file" } });
  let sealed;
  let earlier;
  await report.sequence([
    ["WebKit asks for the key; the old WebKit key is migrated and sealed in the old app's format; a page and a service worker store non-extractable keys", async () => {
      await phase("store", { source: "migrated", reads: ["find safe-storage found", "find webcrypto found", "resolved migrated"], expected: works("stored now") });
      sealed = readFileSync(sealedPath);
      assert(openMasterKey(secret, sealed).equals(oldWebKitKey), "the sealed file must hold the migrated key, sealed by the Safe Storage secret");
    }],
    ["a CryptoKey stored in IndexedDB survives a restart without reading the old item again", async () => {
      await phase("restart", { source: "file", reads: ["find safe-storage found", "resolved file"], expected: works("stored earlier") });
      assert(readFileSync(sealedPath).equals(sealed), "the sealed key file must not change on a restart");
    }],
    ["a sealed key file made in the old app's format is read, not replaced, and opens the stored keys", async () => {
      earlier = sealMasterKey(secret, oldWebKitKey);
      assert(!earlier.equals(sealed));
      writeFileSync(sealedPath, earlier, { mode: 0o600 });
      await phase("old-file", { source: "file", reads: ["find safe-storage found", "resolved file"], expected: works("stored earlier") });
      assert(readFileSync(sealedPath).equals(earlier), "the app replaced a key file made in the old app's format");
    }],
    ["negative control: a sealed file holding another key shuts the stored keys", async () => {
      const other = sealMasterKey(secret, randomBytes(16));
      writeFileSync(sealedPath, other, { mode: 0o600 });
      await phase("other-key", { source: "file", reads: ["find safe-storage found", "resolved file"], expected: shut });
      assert(readFileSync(sealedPath).equals(other));
    }],
  ]);
} catch (error) {
  report.fail("the smoke ran to the end", error.stack ?? error);
} finally {
  await app?.quit().catch(() => {});
  await app?.kill();
  await fixture.close();
  forgetCopy(copy);
}
await report.check("the fixture server answered every request it was sent", () => assert.deepEqual(fixture.failures.map(String), []));
if (report.passed) {
  scratch.remove();
  console.log("PASS all GPUI WebCrypto checks");
} else {
  console.log(`FAIL ${report.failures.length} check(s); test files kept for inspection: ${root}`);
  process.exitCode = 1;
}
