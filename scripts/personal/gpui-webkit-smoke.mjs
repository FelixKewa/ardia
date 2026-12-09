#!/usr/bin/env node
import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  ALL_WEBSITES, GpuiApp, checks, fixtureServer, forgetCopy, gpuiSession, isolatedBoot, kindOf, readBody, releaseIdentity,
  scratchRoot, seedGpuiData, shortData, sleep, testCopy, until, usage,
} from "./gpui-smoke-lib.mjs";

const { apps: [source], release } = usage(`Usage: node scripts/personal/gpui-webkit-smoke.mjs <Ardia.app> [--release]

Copies the GPUI app into a scratch folder, gives the copy its own bundle id without the
ACPersonal keys, signs it ad hoc and drives it hidden through its control socket: WebKit
extension approval, content scripts, storage, reloads after a grant change, the kept-awake
background, refused popups, restart, package updates, all-websites access and private
windows. With --release the app must be a signed personal release candidate, and an
unmodified copy of it must boot isolated with the mock keychain and write its receipt.`, 1);

const report = checks();
const scratch = scratchRoot("webkit");
const root = scratch.dir;
const data = shortData(join(root, "d"));
const extension = join(root, "extension");
const everywhere = join(root, "everywhere");
let copy;
let app;
const fixture = fixtureServer(async (request, response) => {
  if (request.method === "POST") {
    const report = JSON.parse(await readBody(request));
    loads.delete(report.load);
    loads.set(report.load, report);
    response.writeHead(204);
    response.end();
    return;
  }
  response.writeHead(200, { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" });
  response.end(page);
});
const loads = new Map();
const page = `<!doctype html><title>WebKit fixture</title><p>Isolated extension test</p>
<script>
const load = String(Math.random());
let last = "";
setInterval(() => {
  const set = document.documentElement.dataset;
  const now = JSON.stringify({ load, path: location.pathname, vendor: navigator.vendor, ready: document.readyState, injected: set.injected ?? null, everywhere: set.everywhere ?? null, scripted: set.scripted ?? null, fixture: set.extensionFixture ? JSON.parse(set.extensionFixture) : null });
  if (now !== last) { last = now; fetch("/report", { method: "POST", body: now }); }
}, 100);
</script>`;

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
const writeFixtures = () => {
  mkdirSync(extension);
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
  mkdirSync(everywhere);
  writeFileSync(join(everywhere, "manifest.json"), JSON.stringify({
    manifest_version: 3, name: "Ardia all-websites fixture", version: "1.0.0", permissions: [],
    host_permissions: ["<all_urls>"],
    content_scripts: [{ matches: ["<all_urls>"], js: ["everywhere.js"], run_at: "document_start" }],
  }));
  writeFileSync(join(everywhere, "everywhere.js"), `document.documentElement.dataset.everywhere = "yes";\n`);
};

const latest = path => [...loads.values()].reverse().find(found => found.path === path);
let base;
let navigation = 0;
const reload = async () => {
  const path = `/page-${++navigation}`;
  loads.clear();
  await app.call("tabs.navigate", { tab: "fixture", url: `${base}${path}` });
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
const listed = async (profile = "default") => (await app.extensions("list", { profile })).extensions;
const keptAwake = async () => (await app.extensions("state", { profile: "default" })).keptAwake;
const sorted = values => [...values].sort();
const windowIds = async () => {
  const answer = await app.call("windows");
  const rows = Array.isArray(answer) ? answer : answer.windows ?? [];
  return rows.map(row => row.id);
};
const windowCount = async () => (await app.call("status")).windows;

const openPrivatePage = async url => {
  const known = new Set(await windowIds());
  const main = [...known][0];
  const marker = await app.call("new_tab", { window: main, url: "about:blank", background: true });
  const parts = /^tab-(.+)-([0-9a-z]+)$/.exec(marker.tab);
  assert(parts, `unexpected tab id ${marker.tab}`);
  const [, launch, counter] = parts;
  const before = await windowCount();
  await app.call("input", { window: main, actions: [{ type: "key", key: "cmd-shift-n", native: true }] });
  await until("a private window to open", async () => await windowCount() > before, 20_000);
  let found = null;
  for (let step = parseInt(counter, 36) + 1; step < parseInt(counter, 36) + 200 && !found; step++) {
    const candidate = `w-${launch}-${step.toString(36)}`;
    if (known.has(candidate)) continue;
    const exists = await app.call("input", { window: candidate, actions: [{ type: "move", x: 5, y: 5 }] }).then(() => true, () => false);
    if (exists && !(await windowIds()).includes(candidate)) found = candidate;
  }
  assert(found, "the private window was not found among the window ids opened after it");
  await sleep(800);
  await app.call("input", { window: found, actions: [{ type: "key", key: "cmd-l" }] });
  await sleep(500);
  await app.call("input", { window: found, actions: [{ type: "text", text: url }, { type: "key", key: "enter" }] });
  await app.call("close_tab", { tab: marker.tab }).catch(() => {});
  return found;
};

let ready = false;
let id;
let everywhereId;
let approval;
let grants;
let updated;
let count = 0;
let shown;
try {
  writeFixtures();
  const port = await fixture.listen();
  base = `http://127.0.0.1:${port}`;
  const cover = `http://localhost:${port}/cover`;
  if (release) await report.check("the app is a signed personal GPUI release candidate", () => releaseIdentity(source, "gpui"));
  assert.equal(kindOf(source), "gpui", "this smoke drives the GPUI app (ArdiaMacApp=gpui)");
  copy = testCopy(source, join(root, "copy"), { kind: "gpui", label: "webkit", data });
  seedGpuiData(data, gpuiSession({
    profiles: [{ id: "default", name: "Personal" }, { id: "other", name: "Other" }],
    tabs: [{ id: "fixture", url: `${base}/fixture`, engine: "webkit" }, { id: "cover", url: cover, engine: "chromium" }],
    settings: { websiteEngines: { [base]: "webkit", [new URL(cover).origin]: "chromium" } },
  }));
  app = new GpuiApp(copy, { log: join(root, "app.log"), env: { ARDIA_TEST_INPUT: "1" } });
  ready = true;

  await report.sequence([
    ["load needs inspected bytes; host access starts off; profiles are separate", async () => {
      await app.start();
      const first = await until("the WebKit page", () => latest("/fixture"), 60_000);
      assert.equal(first.vendor, "Apple Computer, Inc.", "the fixture must be a WebKit page");
      const inspection = await app.extensions("inspect", { path: extension });
      assert.equal(inspection.name, manifest.name);
      assert.match(inspection.fingerprint, /^[0-9a-f]{64}$/);
      assert.equal((await app.extensions("list", { profile: "default" })).available, true);
      approval = { profile: "default", path: extension, fingerprint: inspection.fingerprint, permissions: [], origins: [] };
      await assert.rejects(app.extensions("load", { ...approval, profile: "incognito:fixture@default" }), /profile|private/i);
      await assert.rejects(app.extensions("load", { ...approval, fingerprint: "0".repeat(64) }), /changed|inspect/i);
      const loaded = (await app.extensions("load", approval)).row;
      id = loaded.id;
      assert.equal(loaded.loaded, true);
      icon(loaded);
      assert.deepEqual(loaded.grantedOrigins, []);
      assert.deepEqual(await listed("other"), []);
      shown = await reload();
      await notInjected(shown);
    }],
    ["a grant change reloads the page; content script, messaging, tab query, script injection and storage work", async () => {
      grants = { profile: "default", id, permissions: manifest.permissions, origins: manifest.host_permissions };
      shown = await reloadedBy(shown, await app.extensions("grant", grants));
      count = await response(shown, 0);
    }],
    ["the background is kept awake for the open page and a hidden instance refuses its popup", async () => {
      await until("the background to be kept awake", async () => (await keptAwake()).includes(id));
      await assert.rejects(app.extensions("show", { tab: "fixture", id }), /background/i);
    }],
    ["disable removes injection; enabling again keeps the extension's data", async () => {
      const disabled = await app.extensions("disable", { profile: "default", id });
      assert.equal(disabled.pagesReloaded, 0, "disabling must not reload pages");
      assert.equal(disabled.row.enabled, false);
      await until("the background to be released", async () => !(await keptAwake()).includes(id));
      shown = await reload();
      await notInjected(shown);
      const again = (await app.extensions("load", { ...approval, permissions: grants.permissions, origins: grants.origins })).row;
      assert.equal(again.id, id);
      shown = await reload();
      count = await response(shown, count);
    }],
    ["grants and extension storage survive a restart", async () => {
      assert.equal((await app.quit()).how, "quit");
      loads.clear();
      await app.start();
      shown = await reload();
      count = await response(shown, count);
      icon((await listed())[0]);
    }],
    ["an inspected update starts without grants and keeps the extension's data", async () => {
      manifest.version = "1.0.1";
      writeFileSync(join(extension, "manifest.json"), JSON.stringify(manifest));
      await assert.rejects(app.extensions("load", approval), /changed|inspect/i);
      updated = await app.extensions("inspect", { path: extension });
      await assert.rejects(app.extensions("load", { ...approval, fingerprint: updated.fingerprint, origins: ["https://denied.example/*"] }), /host|origin|permission|website/i);
      shown = await reload();
      count = await response(shown, count);
      const replaced = (await app.extensions("load", { ...approval, fingerprint: updated.fingerprint })).row;
      assert.equal(replaced.id, id);
      assert.deepEqual(replaced.grantedOrigins, []);
      assert.deepEqual(replaced.grantedPermissions, []);
      await app.extensions("grant", grants);
      shown = await reload();
      count = await response(shown, count);
    }],
    ["a page behind another tab when the extension loads still reaches it", async () => {
      await app.extensions("disable", { profile: "default", id });
      shown = await reload();
      await app.call("input", { actions: [{ type: "key", key: "cmd-2", native: true }] });
      await until("the Chromium tab in front", async () => (await app.call("tabs.list")).some(tab => tab.id === "cover" && tab.active));
      const behind = await app.extensions("load", { ...approval, fingerprint: updated.fingerprint, permissions: grants.permissions, origins: grants.origins });
      assert.equal(behind.row.loaded, true);
      shown = await reload();
      count = await response(shown, count);
      await app.call("input", { actions: [{ type: "key", key: "cmd-1", native: true }] });
      await until("the WebKit tab in front again", async () => (await app.call("tabs.list")).some(tab => tab.id === "fixture" && tab.active));
    }],
    ["all-websites access is exactly http://*/* and https://*/*, never <all_urls> or *://*/*", async () => {
      const inspection = await app.extensions("inspect", { path: everywhere });
      const ask = { profile: "default", path: everywhere, fingerprint: inspection.fingerprint, permissions: [] };
      for (const origins of [["<all_urls>"], ["*://*/*"], ["http://*/*", "https://*/*", "<all_urls>"]]) {
        const tried = await app.extensions("load", { ...ask, origins }).then(answer => answer.row, error => error);
        if (!(tried instanceof Error)) {
          assert.deepEqual(tried.grantedOrigins.filter(origin => !ALL_WEBSITES.includes(origin)), [], `${JSON.stringify(origins)} granted ${JSON.stringify(tried.grantedOrigins)}`);
          await app.extensions("disable", { profile: "default", id: tried.id });
        }
      }
      const loaded = (await app.extensions("load", { ...ask, origins: ALL_WEBSITES })).row;
      everywhereId = loaded.id;
      assert.deepEqual(sorted(loaded.grantedOrigins), ALL_WEBSITES);
      const row = (await listed()).find(found => found.id === everywhereId);
      assert.deepEqual(sorted(row.grantedOrigins), ALL_WEBSITES);
      shown = await reload();
      await until("the all-websites content script", () => latest(shown.path)?.everywhere === "yes");
      count = await response(shown, count);
    }],
    ["a private window has no extension host: neither extension reaches its WebKit page", async () => {
      loads.clear();
      const privateWindow = await openPrivatePage(`${base}/private`);
      const seen = await until("the private page", () => { const found = latest("/private"); return found?.ready === "complete" ? found : null; }, 30_000);
      assert.equal(seen.vendor, "Apple Computer, Inc.", "the private page must be a WebKit page for this check to mean anything");
      await sleep(2500);
      const settled = latest("/private");
      assert.equal(settled.injected, null, "the content script ran in a private window");
      assert.equal(settled.everywhere, null, "the all-websites content script ran in a private window");
      assert.equal(settled.fixture, null);
      const state = await app.extensions("state", { profile: "default" });
      assert(!JSON.stringify(state.tabs).includes("/private"), "the extensions see the private tab");
      return `window ${privateWindow}`;
    }],
  ]);
  await app?.quit();
  if (release) await isolatedBoot(source, root, report);
} catch (error) {
  report.fail(ready ? "the smoke ran to the end" : "the test copy was prepared", error.stack ?? error);
} finally {
  await app?.quit().catch(() => {});
  await app?.kill();
  await fixture.close();
  forgetCopy(copy);
}
await report.check("the fixture server answered every request it was sent", () => assert.deepEqual(fixture.failures.map(String), []));
if (report.passed) {
  scratch.remove();
  console.log("PASS all GPUI WebKit extension checks");
} else {
  console.log(`FAIL ${report.failures.length} check(s); test files kept for inspection: ${root}`);
  process.exitCode = 1;
}
