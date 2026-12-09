#!/usr/bin/env node
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  buildOf, checks, driverFor, fixtureServer, forgetCopy, kindOf, readBody, releaseIdentity, scratchRoot, shortData, testBundleId,
  testCopy, until, usage,
} from "./gpui-smoke-lib.mjs";

const { apps: [previousSource, candidateSource], release } = usage(`Usage: node scripts/personal/gpui-webkit-upgrade-smoke.mjs <previous Ardia.app> <candidate Ardia.app> [--release]

The previous app (React Native, or GPUI when its Info.plist says ArdiaMacApp=gpui) approves a
WebKit extension, saves a value in chrome.storage and runs its content script; the GPUI
candidate then opens the same data and must keep the approval and grants, read the value and
run the content script exactly once per page; then the previous app opens that data again
and must still do all of it. Both run as hidden test copies sharing one test bundle id.`, 2);

const report = checks();
const scratch = scratchRoot("upgrade");
const root = scratch.dir;
const data = shortData(join(root, "d"));
const extension = join(root, "extension");
const token = randomBytes(16).toString("hex");
const manifest = {
  manifest_version: 3,
  name: "Ardia upgrade fixture",
  version: "1.0.0",
  description: "Synthetic extension that checks an approval survives an update.",
  permissions: ["storage", "scripting", "tabs"],
  host_permissions: ["http://127.0.0.1/*"],
  background: { scripts: ["background.js"], persistent: false },
  content_scripts: [{ matches: ["http://127.0.0.1/*"], js: ["content.js"], run_at: "document_start" }],
};
const writeExtension = () => {
  mkdirSync(extension);
  writeFileSync(join(extension, "manifest.json"), JSON.stringify(manifest));
  for (let folder = 0; folder < 20; folder++) {
    const directory = join(extension, "static", String(folder));
    mkdirSync(directory, { recursive: true });
    for (let file = 0; file < 100; file++) writeFileSync(join(directory, `${file}.txt`), `${folder}/${file}`.padEnd(256, "."));
  }
  writeFileSync(join(extension, "background.js"), `
chrome.runtime.onMessage.addListener((message, sender, respond) => {
  if (message.kind !== "fixture") return false;
  (async () => {
    if (message.token) await chrome.storage.local.set({ token: message.token });
    const saved = await chrome.storage.local.get("token");
    const result = await chrome.scripting.executeScript({ target: { tabId: sender.tab.id }, func: () => location.href });
    const access = await chrome.permissions.getAll();
    respond({
      token: saved.token ?? null,
      runtimeId: chrome.runtime.id,
      baseURL: chrome.runtime.getURL(""),
      scriptedURL: result[0].result,
      permissions: [...access.permissions].sort(),
      origins: [...access.origins].sort(),
    });
  })().catch(error => respond({ error: error.message }));
  return true;
});
`);
  writeFileSync(join(extension, "content.js"), `
const set = document.documentElement.dataset;
set.injections = String(Number(set.injections || 0) + 1);
set.injectedWhile = document.readyState;
document.addEventListener("DOMContentLoaded", () => {
  chrome.runtime.sendMessage({ kind: "fixture", token: set.token ?? null }).then(reply => {
    set.extensionFixture = JSON.stringify(reply ?? { error: "no reply" });
  }).catch(error => {
    set.extensionFixture = JSON.stringify({ error: error.message });
  });
}, { once: true });
`);
};

let served = "approval";
const loads = [];
const fixture = fixtureServer(async (request, response) => {
  if (request.method === "POST") {
    loads.push(JSON.parse(await readBody(request)));
    response.writeHead(204);
    return response.end();
  }
  response.writeHead(200, { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" });
  response.end(`<!doctype html><html data-served="${served}"${served === "approval" ? ` data-token="${token}"` : ""}><title>WebKit upgrade fixture</title><p>Isolated upgrade test</p>
<script>
const load = String(Math.random());
let last = "";
const report = () => {
  const set = document.documentElement.dataset;
  const now = JSON.stringify({ load, path: location.pathname, served: set.served, vendor: navigator.vendor, ready: document.readyState, injections: Number(set.injections || 0), injectedWhile: set.injectedWhile ?? null, reply: set.extensionFixture ? JSON.parse(set.extensionFixture) : null });
  if (now !== last) { last = now; fetch("/report", { method: "POST", body: now }); }
};
setInterval(report, 100);
</script>`);
});

const approvalOf = row => Object.fromEntries(["id", "path", "fingerprint", "name", "version", "enabled", "loaded", "requestedPermissions", "requestedOrigins", "grantedPermissions", "grantedOrigins", "errors"].map(key => [key, row[key]]));
const stored = () => {
  const folder = join(data, "Chromium", "WebKit Extensions");
  assert(existsSync(folder), `no extension records in ${folder}`);
  const profiles = readdirSync(folder);
  assert.equal(profiles.length, 1, `expected one WebKit extension profile folder, found ${JSON.stringify(profiles)}`);
  assert.match(profiles[0], /^[0-9A-F]{8}(-[0-9A-F]{4}){3}-[0-9A-F]{12}$/i);
  const profile = join(folder, profiles[0]);
  const packages = readdirSync(profile, { withFileTypes: true }).filter(entry => entry.isDirectory())
    .flatMap(entry => readdirSync(join(profile, entry.name)).map(name => `${entry.name}/${name}`)).sort();
  return { profile: profiles[0], record: readFileSync(join(profile, "extensions.json"), "latin1"), packages };
};
const settled = async (path, phase, { timeout = 45_000 } = {}) => {
  const page = await until(`the ${phase} page at ${path} with the extension's reply`, () => {
    const found = [...loads].reverse().find(entry => entry.path === path && entry.served === phase);
    return found?.ready === "complete" && found.reply ? found : null;
  }, timeout);
  await new Promise(done => setTimeout(done, 1500));
  const last = [...loads].reverse().find(entry => entry.load === page.load);
  assert.equal(last.vendor, "Apple Computer, Inc.", "the fixture must be a WebKit page");
  assert.equal(last.reply.error, undefined, last.reply.error);
  assert.equal(last.injections, 1, `the content script ran ${last.injections} times in one page load`);
  assert.equal(last.injectedWhile, "loading", "the content script must run at document start");
  assert.equal(last.reply.token, token, "the value saved in extension storage must be readable");
  assert.equal(last.reply.scriptedURL, `${base}${path}`, "script injection must reach the page");
  return last.reply;
};
const fixtureTab = async driver => {
  const tabs = await driver.tabs();
  const found = tabs.find(tab => tab.id === "fixture") ?? tabs.find(tab => String(tab.url).startsWith(base));
  assert(found, `no fixture tab among ${JSON.stringify(tabs)}`);
  return found.id;
};
const open = async (driver, path, phase) => {
  served = phase;
  await driver.navigate(await fixtureTab(driver), `${base}${path}`);
  return settled(path, phase);
};

let base;
let previous;
let candidate;
let previousDriver;
let candidateDriver;
try {
  writeExtension();
  const port = await fixture.listen();
  base = `http://127.0.0.1:${port}`;
  const previousKind = kindOf(previousSource);
  const candidateKind = kindOf(candidateSource);
  const previousBuild = buildOf(previousSource);
  const candidateBuild = buildOf(candidateSource);
  console.log(`Approving in ${previousKind} build ${previousBuild}, then checking ${candidateKind} build ${candidateBuild} on the same data and going back`);
  await report.check("the candidate is a GPUI build", () => assert.equal(candidateKind, "gpui"));
  if (release) {
    await report.check("the previous app is a signed personal build older than the candidate", () => {
      assert(Number(previousBuild) < Number(candidateBuild), `${previousBuild} is not older than ${candidateBuild}`);
      return releaseIdentity(previousSource, previousKind);
    });
    await report.check("the candidate is a signed personal GPUI release candidate", () => releaseIdentity(candidateSource, "gpui"));
  }
  const bundleId = testBundleId("upgrade");
  previous = testCopy(previousSource, join(root, "previous"), { kind: previousKind, label: "upgrade", data, bundleId });
  candidate = testCopy(candidateSource, join(root, "candidate"), { kind: candidateKind, label: "upgrade", data, bundleId });
  previousDriver = driverFor(previous, { log: join(root, "previous.log"), env: previousKind === "gpui" ? { ARDIA_TEST_ADOPT: "1" } : {} });
  candidateDriver = driverFor(candidate, { log: join(root, "candidate.log"), env: { ARDIA_TEST_ADOPT: "1" } });

  let approved;
  let before;
  let storedByPrevious;
  const firstReady = await report.sequence([
    [`the previous ${previousKind} build approves the extension, saves a value, runs its content script once and quits cleanly`, async () => {
      mkdirSync(data, { recursive: true, mode: 0o700 });
      const session = await previousDriver.session({
        tabs: [{ id: "fixture", url: `${base}/start`, engine: "webkit" }],
        settings: { websiteEngines: { [base]: "webkit" } },
      });
      await previousDriver.start({ session });
      const inspection = await previousDriver.inspect(extension);
      assert.equal(inspection.name, manifest.name);
      const row = await previousDriver.load({ path: extension, fingerprint: inspection.fingerprint, permissions: manifest.permissions, origins: manifest.host_permissions });
      before = await open(previousDriver, "/approved", "approval");
      const rows = await previousDriver.list();
      assert.equal(rows.length, 1);
      approved = approvalOf(rows[0]);
      assert.equal(approved.id, row.id);
      assert.equal(approved.enabled, true);
      assert.equal(approved.loaded, true);
      assert.deepEqual(approved.grantedPermissions, [...manifest.permissions].sort());
      assert.deepEqual(approved.grantedOrigins, manifest.host_permissions);
      assert.deepEqual(approved.errors, []);
      assert.equal(before.baseURL, `webkit-extension://${approved.id}/`);
      await until("the saved session", () => readFileSync(join(data, "session.json"), "utf8").includes("/approved"));
      assert.equal((await previousDriver.quit()).how, "quit", "the previous app must quit cleanly so that its data is saved");
      storedByPrevious = stored();
      assert.deepEqual(storedByPrevious.packages, [`${approved.id}/${approved.fingerprint}`]);
    }],
    ["the candidate starts on the previous app's data", async () => {
      served = "restored";
      await candidateDriver.start();
    }],
  ]);
  if (firstReady) {
    await report.check("the restored tab gets the extension's reply, with the stored value, without a reload", () => settled("/approved", "restored", { timeout: 60_000 }).then(() => ""));
    await report.check("the approval is listed unchanged, enabled and loaded, with no review", async () => {
      let current = [];
      await until("the extension to load", async () => {
        current = await candidateDriver.list();
        return current.some(row => row.id === approved.id && row.loaded);
      }, 60_000).catch(error => { throw new Error(`${error.message}; listed: ${JSON.stringify(current.map(approvalOf))}`); });
      assert.equal(current.length, 1);
      assert.deepEqual(approvalOf(current[0]), approved);
    });
    await report.check("a fresh page load keeps the context id, granted access and stored value, and runs the content script once", async () => {
      const after = await open(candidateDriver, "/fresh", "fresh");
      for (const key of ["runtimeId", "baseURL", "permissions", "origins"]) assert.deepEqual(after[key], before[key], key);
    });
    await report.check("the candidate quits cleanly", async () => assert.equal((await candidateDriver.quit()).how, "quit"));
    const backReady = await report.check(`the previous ${previousKind} build starts again on the data the candidate used`, async () => {
      served = "back";
      await previousDriver.start();
    });
    if (backReady) {
      await report.check("going back, the approval is still listed unchanged", async () => {
        let current = [];
        await until("the extension to load", async () => {
          current = await previousDriver.list();
          return current.some(row => row.id === approved.id && row.loaded);
        }, 60_000).catch(error => { throw new Error(`${error.message}; listed: ${JSON.stringify(current.map(approvalOf))}`); });
        assert.deepEqual(current.map(approvalOf), [approved]);
      });
      await report.check("going back, a page load gets the reply with the stored value and runs the content script once", async () => {
        const after = await open(previousDriver, "/back", "back");
        for (const key of ["runtimeId", "baseURL", "permissions", "origins"]) assert.deepEqual(after[key], before[key], key);
      });
      await report.check("the previous app quits cleanly again", async () => assert.equal((await previousDriver.quit()).how, "quit"));
    } else {
      for (const name of ["going back, the approval is still listed unchanged", "going back, a page load gets the reply with the stored value and runs the content script once", "the previous app quits cleanly again"]) report.fail(name, "not run, because the previous app did not start again");
    }
    await report.check("the stored approval and installed package are untouched on disk", () => assert.deepEqual(stored(), storedByPrevious));
  }
} catch (error) {
  report.fail("the smoke ran to the end", error.stack ?? error);
} finally {
  for (const driver of [previousDriver, candidateDriver]) {
    await driver?.quit().catch(() => {});
    await driver?.kill();
  }
  await fixture.close();
  forgetCopy(previous);
  forgetCopy(candidate);
}
await report.check("the fixture server answered every request it was sent", () => assert.deepEqual(fixture.failures.map(String), []));
if (report.passed) {
  scratch.remove();
  console.log("PASS the extension approval survived the upgrade and the way back");
} else {
  console.log(`FAIL ${report.failures.length} check(s); test files kept for inspection: ${root}`);
  process.exitCode = 1;
}
