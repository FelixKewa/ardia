#!/usr/bin/env node
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { createConnection } from "node:net";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const source = process.argv[2];
if (!source || source === "--help" || source === "-h") {
  console.log("Usage: node scripts/personal/gpui-webkit-smoke.mjs <Ardia.app>\n\nCopies the app into a scratch folder under your home folder, signs the copy with\nits own bundle id and drives it hidden through its control socket: WebKit\nextension approval, content scripts, storage, reloads after a grant change,\nthe kept-awake background, refused popups, restart and package updates.");
  process.exit(source ? 0 : 64);
}

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const scratch = mkdtempSync(join(homedir(), "ak-smoke-"));
const data = join(scratch, "d");
const extension = join(scratch, "extension");
const app = join(scratch, "Ardia.app");
const executable = join(app, "Contents/MacOS/ardia");
const info = join(app, "Contents/Info.plist");
const lsregister = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
const bundleId = "dev.ardia.browser.kimchi.smoke";
const run = (command, args) => execFileSync(command, args, { encoding: "utf8", timeout: 300_000, stdio: ["ignore", "pipe", "pipe"] });
const sleep = ms => new Promise(done => setTimeout(done, ms));
assert(Buffer.byteLength(data) <= 82, "the scratch data path is too long for the control socket");

run("cp", ["-c", "-R", resolve(source), app]);
run("plutil", ["-replace", "CFBundleIdentifier", "-string", bundleId, info]);
run("plutil", ["-replace", "CFBundleName", "-string", "Ardia Kimchi Smoke", info]);
run("plutil", ["-replace", "CFBundleDisplayName", "-string", "Ardia Kimchi Smoke", info]);
run("plutil", ["-replace", "LSEnvironment", "-json", JSON.stringify({ ARDIA_DATA_DIR: data, ARDIA_BACKGROUND: "1" }), info]);
for (const key of ["CFBundleURLTypes", "CFBundleDocumentTypes", "NSUserActivityTypes", "NSServices", "SUFeedURL"]) {
  try {
    run("plutil", ["-extract", key, "raw", info]);
  } catch {
    continue;
  }
  run("plutil", ["-remove", key, info]);
}
run("codesign", ["--force", "--deep", "--sign", "-", app]);
run("codesign", ["--force", "--sign", "-", "--entitlements", join(root, "crates/ardia-app/resources/Ardia.entitlements"), app]);
run("codesign", ["--verify", "--deep", "--strict", app]);
run(lsregister, ["-f", app]);

mkdirSync(data, { mode: 0o700 });
mkdirSync(extension);
const manifest = {
  manifest_version: 3,
  name: "Ardia isolated extension fixture",
  version: "1.0.0",
  icons: { 1: "icon.png" },
  permissions: ["storage", "scripting", "tabs"],
  host_permissions: ["http://127.0.0.1/*"],
  action: { default_popup: "popup.html" },
  background: { scripts: ["background.js"], persistent: false },
  content_scripts: [{ matches: ["http://127.0.0.1/*"], js: ["한글.js"], run_at: "document_start" }],
};
writeFileSync(join(extension, "icon.png"), Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP438DwHwAGgAJ/EEwb4QAAAABJRU5ErkJggg==", "base64"));
writeFileSync(join(extension, "popup.html"), "<!doctype html><title>Fixture popup</title><p>Fixture</p>");
writeFileSync(join(extension, "manifest.json"), JSON.stringify(manifest));
writeFileSync(join(extension, "background.js"), `
const started = (async () => {
  const saved = await chrome.storage.local.get("boots");
  await chrome.storage.local.set({ boots: (saved.boots || 0) + 1 });
  return true;
})().catch(error => ({ failure: error.message }));
chrome.runtime.onMessage.addListener((message, sender, respond) => {
  if (message.kind !== "fixture") return false;
  (async () => {
    const initialized = await started;
    if (initialized !== true) throw new Error(initialized.failure);
    const saved = await chrome.storage.local.get("count");
    const count = (saved.count || 0) + 1;
    await chrome.storage.local.set({ count });
    const tabs = await chrome.tabs.query({ active: true, currentWindow: true });
    const result = await chrome.scripting.executeScript({
      target: { tabId: sender.tab.id },
      func: () => { document.documentElement.dataset.scripted = "yes"; return location.href; },
    });
    respond({ count, senderId: sender.tab.id, activeIds: tabs.map(tab => tab.id), url: result[0].result });
  })().catch(error => respond({ error: error.message }));
  return true;
});
`);
writeFileSync(join(extension, "한글.js"), `
document.documentElement.dataset.injected = "yes";
document.addEventListener("DOMContentLoaded", () => {
  chrome.runtime.sendMessage({ kind: "fixture" }).then(reply => {
    document.documentElement.dataset.extensionFixture = JSON.stringify(reply);
  }).catch(error => {
    document.documentElement.dataset.extensionFixture = JSON.stringify({ error: error.message });
  });
}, { once: true });
`);

const loads = new Map();
const page = `<!doctype html><title>WebKit fixture</title><p>Isolated extension test</p>
<script>
const load = String(Math.random());
let last = "";
setInterval(() => {
  const set = document.documentElement.dataset;
  const now = JSON.stringify({ load, path: location.pathname, vendor: navigator.vendor, ready: document.readyState, injected: set.injected ?? null, scripted: set.scripted ?? null, fixture: set.extensionFixture ? JSON.parse(set.extensionFixture) : null });
  if (now !== last) { last = now; fetch("/report", { method: "POST", body: now }); }
}, 100);
</script>`;
const server = createServer((request, response) => {
  if (request.method === "POST") {
    let body = "";
    request.on("data", chunk => { body += chunk; });
    request.on("end", () => {
      const report = JSON.parse(body);
      loads.delete(report.load);
      loads.set(report.load, report);
      response.writeHead(204);
      response.end();
    });
    return;
  }
  response.writeHead(200, { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" });
  response.end(page);
});
await new Promise((done, fail) => {
  server.on("error", fail);
  server.listen(0, "127.0.0.1", done);
});
const base = `http://127.0.0.1:${server.address().port}`;
const cover = `http://localhost:${server.address().port}/cover`;

const now = Date.now();
const session = JSON.parse(readFileSync(join(root, "scripts/agent/config_matrix/session-template.json"), "utf8"));
const window = session.windows[0];
session.profiles.other = { ...session.profiles.default, id: "other", name: "Other", createdAt: now };
session.profileOrder = ["default", "other"];
session.tabs = [["fixture", `${base}/fixture`, "webkit"], ["cover", cover, "chromium"]].map(([id, url, engine], index) => ({
  id, windowId: window.id, profileId: "default", url, title: id, favicon: null, pin: null, muted: false, zoom: 1,
  customTitle: null, customIcon: null, pinnedUrl: null, page: { kind: "idle" }, openerId: null,
  createdAt: now - 1000 + index, lastActiveAt: now - 1000 - index, engine,
}));
session.groups = [];
session.splits = [];
session.closedTabs = [];
window.tabIds = ["fixture", "cover"];
window.activeTabIds = { default: "fixture" };
Object.assign(session.settings, {
  cliControl: true, restoreSession: true, searchSuggestions: false, engineSwitchCarriesSiteData: false,
  websiteEngines: { [base]: "webkit", [new URL(cover).origin]: "chromium" },
  warnBeforeQuitting: false, warnBeforeClosingWindow: false, warnBeforeClosingLastTab: false,
});
writeFileSync(join(data, "session.json"), JSON.stringify(session));
writeFileSync(join(data, "onboarding.json"), JSON.stringify({ startedAt: now, completedAt: now, version: 1 }));
writeFileSync(join(data, "telemetry.json"), JSON.stringify({ sharing: false, installId: null, decidedAt: now, askDoneAt: now }));

const processes = () => run("ps", ["-axo", "pid=,command="]).split("\n").flatMap(line => {
  const [pid, ...command] = line.trim().split(" ");
  const text = command.join(" ");
  return text === executable || text.startsWith(`${executable} `) ? [Number(pid)] : [];
});
const until = async (name, test, timeout = 30_000) => {
  for (const end = Date.now() + timeout; Date.now() < end; await sleep(150)) {
    const answer = await test();
    if (answer) return answer;
  }
  throw new Error(`Timed out waiting for ${name}`);
};
let serial = 0;
const call = (method, params = {}, timeout = 100_000) => new Promise((done, fail) => {
  const id = ++serial;
  let received = "";
  const link = createConnection(join(data, "ArdiaControl.sock"));
  const timer = setTimeout(() => { link.destroy(); fail(new Error(`${method} did not answer`)); }, timeout);
  link.setEncoding("utf8");
  link.on("connect", () => link.write(`${JSON.stringify({ id, method, params })}\n`));
  link.on("error", error => { clearTimeout(timer); fail(error); });
  link.on("data", chunk => {
    received += chunk;
    for (const line of received.split("\n").slice(0, -1)) {
      const answer = JSON.parse(line);
      if (answer.id !== id) continue;
      clearTimeout(timer);
      link.end();
      if (answer.error) fail(new Error(answer.error.message));
      else done(answer.result);
    }
    received = received.slice(received.lastIndexOf("\n") + 1);
  });
});
const extensions = (verb, params = {}) => call(`webkitExtensions.${verb}`, params);
const start = async () => {
  run("open", ["-g", "-n", "--env", "ARDIA_BACKGROUND=1", "--env", `ARDIA_DATA_DIR=${data}`, "--env", "ARDIA_TEST_INPUT=1",
    "--stdout", join(scratch, "app.log"), "--stderr", join(scratch, "app.log"), app]);
  await until("the app", () => processes().length > 0);
  await until("the control socket", () => existsSync(join(data, "ArdiaControl.sock")) && call("windows", {}, 5000).catch(() => null), 60_000);
};
const stop = async () => {
  await call("quit", {}, 10_000).catch(() => {});
  try {
    await until("the app to quit", () => processes().length === 0, 20_000);
  } catch {
    for (const pid of processes()) process.kill(pid, "SIGTERM");
    await until("the app to stop", () => processes().length === 0, 20_000);
  }
};
const latest = path => [...loads.values()].reverse().find(report => report.path === path);
let navigation = 0;
const reload = async () => {
  const path = `/page-${++navigation}`;
  loads.clear();
  await call("tabs.navigate", { tab: "fixture", url: `${base}${path}` });
  return until(path, () => { const found = latest(path); return found?.ready === "complete" ? found : null; });
};
const reloadedBy = async (previous, change) => {
  assert.equal(change.pagesReloaded, 1, "the open page its content script runs on must reload");
  return until(`${previous.path} to reload`, () => {
    const found = latest(previous.path);
    return found && found.load !== previous.load && found.ready === "complete" ? found : null;
  });
};
const response = async (shown, previousCount) => {
  const done = await until("the extension's response", () => {
    const found = latest(shown.path);
    return found?.fixture && (found.fixture.error || found.scripted) ? found : null;
  });
  const reply = done.fixture;
  assert.equal(reply.error, undefined, reply.error);
  assert(reply.count > previousCount, "the storage counter must survive reloads");
  assert(reply.activeIds.includes(reply.senderId), "the active-tab query must return the WebKit page");
  assert(reply.url.startsWith(base), "the script must run in the WebKit page");
  assert.equal(done.injected, "yes");
  return reply.count;
};
const notInjected = async shown => {
  await sleep(1500);
  assert.equal(latest(shown.path).injected, null, "the content script must not be injected");
};
const icon = row => {
  assert.match(row.icon, /^data:image\/png;base64,/);
  const png = Buffer.from(row.icon.split(",")[1], "base64");
  assert.equal(png.subarray(0, 8).toString("hex"), "89504e470d0a1a0a");
  assert.equal(png.readUInt32BE(16), 64);
  assert.equal(png.readUInt32BE(20), 64);
};
const listed = async (profile = "default") => (await extensions("list", { profile })).extensions;
const keptAwake = async () => (await extensions("state", { profile: "default" })).keptAwake;

let passed = false;
try {
  await start();
  const first = await until("the WebKit page", () => latest("/fixture"));
  assert.equal(first.vendor, "Apple Computer, Inc.", "the fixture must be a WebKit page");
  const inspection = await extensions("inspect", { path: extension });
  assert.equal(inspection.name, manifest.name);
  assert.match(inspection.fingerprint, /^[0-9a-f]{64}$/);
  assert.equal((await extensions("list", { profile: "default" })).available, true);
  const approval = { profile: "default", path: extension, fingerprint: inspection.fingerprint, permissions: [], origins: [] };
  await assert.rejects(extensions("load", { ...approval, profile: "incognito:fixture@default" }), /profile|private/i);
  await assert.rejects(extensions("load", { ...approval, fingerprint: "0".repeat(64) }), /changed|inspect/i);
  const loaded = (await extensions("load", approval)).row;
  const id = loaded.id;
  assert.equal(loaded.loaded, true);
  icon(loaded);
  assert.deepEqual(loaded.grantedOrigins, []);
  assert.deepEqual(await listed("other"), []);
  let shown = await reload();
  await notInjected(shown);
  console.log("PASS load needs inspected bytes; host access starts off; profiles are separate");

  const grants = { profile: "default", id, permissions: manifest.permissions, origins: manifest.host_permissions };
  shown = await reloadedBy(shown, await extensions("grant", grants));
  let count = await response(shown, 0);
  console.log("PASS a grant change reloads the page; content script, messaging, tab query, script injection and storage work");

  await until("the background to be kept awake", async () => (await keptAwake()).includes(id));
  await assert.rejects(extensions("show", { tab: "fixture", id }), /background/i);
  console.log("PASS the background is kept awake for the open page and a hidden instance refuses its popup");

  const disabled = await extensions("disable", { profile: "default", id });
  assert.equal(disabled.pagesReloaded, 0, "disabling must not reload pages");
  assert.equal(disabled.row.enabled, false);
  await until("the background to be released", async () => !(await keptAwake()).includes(id));
  shown = await reload();
  await notInjected(shown);
  const again = (await extensions("load", { ...approval, permissions: grants.permissions, origins: grants.origins })).row;
  assert.equal(again.id, id);
  shown = await reload();
  count = await response(shown, count);
  console.log("PASS disable removes injection; enabling again keeps the extension's data");

  await stop();
  loads.clear();
  await start();
  shown = await reload();
  count = await response(shown, count);
  icon((await listed())[0]);
  console.log("PASS grants and extension storage survive a restart");

  manifest.version = "1.0.1";
  writeFileSync(join(extension, "manifest.json"), JSON.stringify(manifest));
  await assert.rejects(extensions("load", approval), /changed|inspect/i);
  const updated = await extensions("inspect", { path: extension });
  await assert.rejects(extensions("load", { ...approval, fingerprint: updated.fingerprint, origins: ["https://denied.example/*"] }), /host|origin|permission|website/i);
  shown = await reload();
  count = await response(shown, count);
  const replaced = (await extensions("load", { ...approval, fingerprint: updated.fingerprint })).row;
  assert.equal(replaced.id, id);
  assert.deepEqual(replaced.grantedOrigins, []);
  assert.deepEqual(replaced.grantedPermissions, []);
  await extensions("grant", grants);
  shown = await reload();
  count = await response(shown, count);
  console.log("PASS an inspected update starts without grants and keeps the extension's data");

  await extensions("disable", { profile: "default", id });
  shown = await reload();
  await call("input", { actions: [{ type: "key", key: "cmd-2", native: true }] });
  await until("the Chromium tab in front", async () => (await call("tabs.list")).some(tab => tab.id === "cover" && tab.active));
  const behind = await extensions("load", { ...approval, fingerprint: updated.fingerprint, permissions: grants.permissions, origins: grants.origins });
  assert.equal(behind.row.loaded, true);
  shown = await reload();
  await response(shown, count);
  console.log("PASS a page behind another tab when the extension loads still reaches it");
  passed = true;
} finally {
  await stop();
  server.closeAllConnections();
  await new Promise(done => server.close(done));
  run(lsregister, ["-u", app]);
  if (passed) rmSync(scratch, { recursive: true, force: true });
  else console.log(`Test files kept for inspection: ${scratch}`);
}
