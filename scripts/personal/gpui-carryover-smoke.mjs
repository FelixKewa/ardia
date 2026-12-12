#!/usr/bin/env node
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import {
  GpuiApp, GpuiDriver, buildOf, checks, driverFor, fixtureServer, forgetCopy, gpuiSession, hash, importedProfile, installTimeoutShim, kindOf, lsregister,
  olderBuildSession, pidsOf, pythonTiming, readBody, releaseIdentity, repo, scratchRoot, seedGpuiData, sessionVersion, shortData, sleep, storeIdentifier, testBundleId, testCopy, until, usage, webkitCookiesOnDisk,
} from "./gpui-smoke-lib.mjs";

const { apps: [previousSource, candidateSource], release } = usage(`Usage: node scripts/personal/gpui-carryover-smoke.mjs <previous Ardia.app> <candidate Ardia.app> [--release]

Proves the GPUI candidate carries over what the previous app (React Native, or GPUI when its
Info.plist says ArdiaMacApp=gpui) left behind, and that the previous app reads it all back:
windows, tabs and profiles, cookies and localStorage in Chromium and WebKit pages per profile,
data the candidate writes, the copy of React Native documents, and a candidate start that
must hand off while the previous app holds the folder. With a React Native previous app it
also runs .claude/skills/release/scripts/carryover.sh --gpui and handoff-race.sh. Last, a
synthetic imported profile (ARDIA_TEST=importedStores=scratch) must find its website data and
extension storage under the imported store id.`, 2);

const allParts = ["generic", "upstream", "imported"];
const parts = (process.env.ARDIA_CARRYOVER_PARTS ?? allParts.join(",")).split(",").map(part => part.trim()).filter(Boolean);
console.log(pythonTiming());
const chromiumOf = app => {
  const versions = join(app, "Contents/Frameworks/Chromium Framework.framework/Versions");
  return existsSync(versions) ? readdirSync(versions).filter(name => /^\d+\./.test(name)).sort().join(" ") || "unknown" : "unknown";
};
console.log(`INFO Chromium in the previous app ${chromiumOf(previousSource)}, in the candidate ${chromiumOf(candidateSource)}`);
const report = checks();
const scratch = scratchRoot("carry");
const root = scratch.dir;
const token = randomBytes(12).toString("hex");
const startedAt = Date.now();
const copies = [];
const drivers = [];

let served = "create";
let reports = [];
const fixture = fixtureServer(async (request, response) => {
  if (request.method === "POST") {
    reports.push(JSON.parse(await readBody(request)));
    response.writeHead(204);
    return response.end();
  }
  const path = new URL(request.url, "http://127.0.0.1").pathname;
  const setting = ["create", "fresh", "import-set"].includes(served);
  response.writeHead(200, { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" });
  response.end(`<!doctype html><html data-served="${served}"${served === "import-set" ? ` data-token="${token}"` : ""}><title>Carryover ${path}</title><p>Carryover fixture</p>
<script>
const tag = location.pathname.split("/").pop();
if (${setting}) {
  document.cookie = tag + "_persist=${token}; max-age=31536000; path=/";
  localStorage.setItem(tag + "_ls", "${token}");
}
const load = String(Math.random());
let last = "";
setInterval(() => {
  const set = document.documentElement.dataset;
  const now = JSON.stringify({ load, path: location.pathname, served: set.served, vendor: navigator.vendor, ready: document.readyState,
    cookie: document.cookie, storage: Object.fromEntries(Object.keys(localStorage).map(key => [key, localStorage.getItem(key)])),
    reply: set.extensionFixture ? JSON.parse(set.extensionFixture) : null });
  if (now !== last) { last = now; fetch("/report", { method: "POST", body: now }); }
}, 150);
</script>`);
});

const pageReport = async (path, phase, accept = () => true, timeout = 120_000) => {
  try {
    return await until(`the ${phase} page ${path}`, () => {
      const found = [...reports].reverse().find(entry => entry.path === path && entry.served === phase && entry.ready === "complete");
      return found && accept(found) ? found : null;
    }, timeout, 250);
  } catch (error) {
    const seen = [...new Set(reports.filter(entry => entry.served === phase).map(entry => entry.path))];
    throw new Error(`${error.message} (pages that reported while ${phase} was served: ${seen.length ? seen.join(", ") : "none"})`);
  }
};
const has = (page, tag) => page.cookie.split("; ").includes(`${tag}_persist=${token}`) && page.storage[`${tag}_ls`] === token;
const sha = file => hash(readFileSync(file));
const crashReports = ids => {
  const folder = join(homedir(), "Library/Logs/DiagnosticReports");
  if (!existsSync(folder)) return [];
  return readdirSync(folder).filter(name => name.endsWith(".ips")).filter(name => {
    const file = join(folder, name);
    if (statSync(file).mtimeMs < startedAt) return false;
    const text = readFileSync(file, "utf8");
    return ids.some(id => text.includes(id));
  });
};

async function generic(previousKind, base, cover) {
  const data = shortData(join(root, "g"));
  const bundleId = testBundleId("carry");
  const previous = testCopy(previousSource, join(root, "gp"), { kind: previousKind, label: "carry", data, bundleId });
  const candidate = testCopy(candidateSource, join(root, "gc"), { kind: "gpui", label: "carry", data, bundleId });
  copies.push(previous, candidate);
  const previousDriver = driverFor(previous, { log: join(root, "generic-previous.log"), env: previousKind === "gpui" ? { ARDIA_TEST_ADOPT: "1" } : {} });
  const candidateDriver = new GpuiDriver(candidate, { log: join(root, "generic-candidate.log"), env: { ARDIA_TEST_ADOPT: "1" } });
  drivers.push(previousDriver, candidateDriver);
  const pages = [
    { tab: "pc", window: "w1", profile: "default", path: "/c/pc", origin: cover, engine: "chromium" },
    { tab: "pk", window: "w2", profile: "default", path: "/k/pk", origin: base, engine: "webkit" },
    { tab: "wc", window: "w3", profile: "work", path: "/c/wc", origin: cover, engine: "chromium" },
    { tab: "wk", window: "w4", profile: "work", path: "/k/wk", origin: base, engine: "webkit" },
  ];
  const spec = {
    profiles: [{ id: "default", name: "Personal" }, { id: "work", name: "Work" }],
    windows: pages.map(page => ({ id: page.window, profileId: page.profile })),
    tabs: pages.map(page => ({ id: page.tab, windowId: page.window, profileId: page.profile, url: `${page.origin}${page.path}`, engine: page.engine })),
    settings: { websiteEngines: { [base]: "webkit", [cover]: "chromium" }, newTabOpens: "commandBar" },
  };
  const savedNewTab = (file = "session.json") => JSON.parse(readFileSync(join(data, file), "utf8")).settings?.newTabOpens;
  let previousVersion = 0;
  let candidateVersion = 0;
  let candidateSession = "";
  const sidecar = () => olderBuildSession(previousKind, previousVersion, candidateVersion);
  const others = page => pages.filter(other => other.profile !== page.profile).map(other => other.tab);
  const readAll = async (phase, current, extra = {}) => {
    for (const page of pages) {
      const path = current[page.tab];
      const seen = await pageReport(path, phase);
      assert.equal(seen.vendor === "Apple Computer, Inc." ? "webkit" : "chromium", page.engine, `${path} ran on the wrong engine`);
      for (const tag of [page.tab, ...(extra[page.tab] ?? [])]) assert(has(seen, tag), `${path} lost ${tag}: cookie ${seen.cookie}, storage ${JSON.stringify(seen.storage)}`);
      for (const tag of others(page)) assert(!seen.cookie.includes(`${tag}_persist`) && !seen.storage[`${tag}_ls`], `${path} sees the other profile's ${tag}`);
    }
  };
  const current = Object.fromEntries(pages.map(page => [page.tab, page.path]));
  const tabFor = async (driver, tag) => {
    const tabs = await driver.tabs();
    const found = tabs.find(tab => tab.id === tag) ?? tabs.find(tab => String(tab.url).includes(current[tag]));
    assert(found, `no tab for ${tag} among ${JSON.stringify(tabs)}`);
    return found.id;
  };
  let before = {};
  let backupsBefore = [];
  const nativeBackups = () => existsSync(join(data, "Backups")) ? readdirSync(join(data, "Backups")).filter(name => name.startsWith("react-native-")).sort() : [];
  const ready = await report.sequence([
    [`the previous ${previousKind} build saves two profiles' windows, cookies and localStorage in Chromium and WebKit pages, and quits cleanly`, async () => {
      mkdirSync(data, { recursive: true, mode: 0o700 });
      served = "create";
      await previousDriver.start({ session: await previousDriver.session(spec) });
      for (const page of pages) await pageReport(page.path, "create", seen => has(seen, page.tab));
      await webkitCookiesOnDisk(bundleId, pages.filter(page => page.engine === "webkit").map(page => `${page.tab}_persist`));
      assert.equal((await previousDriver.quit()).how, "quit");
      const documents = readdirSync(data).filter(name => /\.(json|nns)$/.test(name) && !["instance.json", "dev-eval-result.json"].includes(name));
      before = Object.fromEntries(documents.map(name => [name, sha(join(data, name))]));
      backupsBefore = nativeBackups();
      assert(before["session.json"], "no session saved");
      previousVersion = sessionVersion(join(data, "session.json"));
    }],
    ["the candidate restores every window and reads each profile's cookies and localStorage, kept apart", async () => {
      served = "read";
      await candidateDriver.start();
      await readAll("read", current);
      assert.deepEqual(await candidateDriver.app.call("settings.get", { keys: ["newTabOpens"] }), { newTabOpens: "commandBar" }, "the candidate lost the new-tab setting");
    }],
  ]);
  if (!ready) return;
  await report.check("the candidate saves new cookies and localStorage in both engines", async () => {
    served = "fresh";
    for (const [tag, path] of [["pc", "/c/pfresh"], ["pk", "/k/kfresh"]]) {
      await candidateDriver.navigate(await tabFor(candidateDriver, tag), `${pages.find(page => page.tab === tag).origin}${path}`);
      current[tag] = path;
    }
    await pageReport("/c/pfresh", "fresh", seen => has(seen, "pfresh") && has(seen, "pc"));
    await pageReport("/k/kfresh", "fresh", seen => has(seen, "kfresh") && has(seen, "pk"));
    await webkitCookiesOnDisk(bundleId, ["kfresh_persist"]);
  });
  await report.check("the candidate quits cleanly and its session keeps every tab and both profiles", async () => {
    assert.equal((await candidateDriver.quit()).how, "quit");
    candidateVersion = sessionVersion(join(data, "session.json"));
    candidateSession = sha(join(data, "session.json"));
    const session = readFileSync(join(data, "session.json"), "utf8");
    for (const page of pages) assert(session.includes(`${page.origin}${current[page.tab]}`), `the session lost ${current[page.tab]}`);
    for (const name of ["Personal", "Work"]) assert(session.includes(JSON.stringify(name)), `the session lost the ${name} profile`);
    assert.equal(savedNewTab(), "commandBar", "the candidate saved a different new-tab setting");
  });
  await report.check(previousKind === "react-native"
    ? "the candidate kept an exact copy of the React Native documents before its first run"
    : "the candidate made no React Native copy of a GPUI folder", async () => {
    const markerPath = join(data, "gpui-adopted.json");
    if (previousKind === "react-native") {
      const marker = JSON.parse(readFileSync(markerPath, "utf8"));
      assert(marker.backup, "gpui-adopted.json names no backup");
      const changed = Object.entries(before).filter(([name, digest]) => !existsSync(join(data, marker.backup, name)) || sha(join(data, marker.backup, name)) !== digest);
      assert.deepEqual(changed.map(([name]) => name), []);
      return `${marker.files} files in ${marker.backup}`;
    }
    assert.deepEqual(nativeBackups(), backupsBefore, "the candidate copied a folder the previous GPUI app already adopted");
  });
  const older = sidecar();
  const backReady = await report.check(older
    ? `going back across the session format change (v${candidateVersion} to v${previousVersion}), the previous gpui build restores the session it had before the candidate's first run, reads the data the candidate wrote and leaves the candidate's session alone`
    : `going back, the previous ${previousKind} build restores every window and reads everything, the candidate's writes included`, async () => {
    served = "back";
    await previousDriver.start();
    if (!older) return readAll("back", current, { pc: ["pfresh"], pk: ["kfresh"] });
    await readAll("back", Object.fromEntries(pages.map(page => [page.tab, page.path])), { pc: ["pfresh"], pk: ["kfresh"] });
    assert.equal(sha(join(data, "session.json")), candidateSession, "the previous app changed the candidate's session.json");
  });
  if (!backReady) {
    report.fail("a candidate start while the previous app holds the folder hands off and changes nothing", "not run, because the previous app did not start again");
    return;
  }
  await report.check("a candidate start while the previous app holds the folder hands off and changes nothing", async () => {
    const markerPath = join(data, "gpui-adopted.json");
    const marker = existsSync(markerPath) ? sha(markerPath) : null;
    const backups = existsSync(join(data, "Backups")) ? readdirSync(join(data, "Backups")).sort() : [];
    const shape = async () => {
      if (older) return JSON.stringify({ candidate: sha(join(data, "session.json")), live: (await previousDriver.tabs()).map(tab => `${tab.id} ${tab.url}`).sort() });
      const saved = JSON.parse(readFileSync(join(data, "session.json"), "utf8"));
      const rows = Array.isArray(saved.tabs) ? saved.tabs : Object.values(saved.tabs ?? {});
      return JSON.stringify({ windows: (saved.windows ?? []).map(window => window.id).sort(), tabs: rows.map(tab => `${tab.id} ${tab.url}`).sort(), profiles: Object.keys(saved.profiles ?? {}).sort() });
    };
    const session = await shape();
    const second = { log: join(root, "generic-handoff.log") };
    const waited = spawnSync("open", ["-W", "-g", "-n", "--env", "ARDIA_BACKGROUND=1", "--env", `ARDIA_DATA_DIR=${data}`, "--env", "ARDIA_TEST_ADOPT=1",
      "--stdout", second.log, "--stderr", second.log, candidate.app], { timeout: 90_000 });
    const lingering = pidsOf(candidate.executable);
    for (const pid of lingering) process.kill(pid, "SIGKILL");
    assert.equal(waited.error, undefined, `the second start was still running after 90 s: ${waited.error?.message}`);
    assert.deepEqual(lingering, [], "the second start left a process behind");
    assert(previousDriver.alive, "the previous app stopped running");
    if (previousDriver.kind === "gpui") await previousDriver.app.call("windows", {}, 10_000);
    else await previousDriver.instance.eval("return true", { timeout: 10_000 });
    assert.equal(existsSync(markerPath) ? sha(markerPath) : null, marker, "the adoption marker changed");
    assert.deepEqual(existsSync(join(data, "Backups")) ? readdirSync(join(data, "Backups")).sort() : [], backups, "a new backup appeared");
    const log = existsSync(second.log) ? readFileSync(second.log, "utf8") : "";
    assert(!/control socket at|session saved|session from/.test(log), "the second start opened the session or its control socket");
    assert.equal(await shape(), session, "the hand-off changed the saved windows, tabs or profiles");
  });
  await report.check("the previous app quits cleanly at the end and keeps the new-tab setting", async () => {
    assert.equal((await previousDriver.quit()).how, "quit");
    if (older) {
      assert.equal(sha(join(data, "session.json")), candidateSession, "the previous app changed the candidate's session.json");
      assert(existsSync(join(data, older)), `the previous app kept no ${older} beside the candidate's session`);
    }
    assert.equal(savedNewTab(older ?? "session.json"), "commandBar", "going back changed the new-tab setting");
  });
}

function runUpstream(script, args, label) {
  return new Promise(done => {
    const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("ARDIA_")));
    env.PATH = `${installTimeoutShim(join(root, "shim"))}:${process.env.PATH}`;
    const temp = tmpdir();
    const prefix = label === "carryover.sh" ? "ac-carryover." : "ac-handoff-race.";
    const seen = new Set(readdirSync(temp).filter(name => name.startsWith(prefix)));
    const work = new Set();
    const watcher = setInterval(() => {
      for (const name of readdirSync(temp)) if (name.startsWith(prefix) && !seen.has(name)) work.add(join(temp, name));
    }, 500);
    const child = spawn("bash", [script === "handoff-race.sh" ? join(repo, "scripts/personal", script) : join(repo, ".claude/skills/release/scripts", script), ...args], { env, stdio: ["ignore", "pipe", "pipe"] });
    const deadline = setTimeout(() => child.kill("SIGTERM"), 1_500_000);
    let passes = 0;
    let failures = 0;
    let buffer = "";
    const tail = [];
    const line = text => {
      const found = /^(PASS|FAIL)\s+(.*)$/.exec(text.trim());
      if (!found) {
        if (text.trim()) tail.push(text.trim());
        if (tail.length > 20) tail.shift();
        if (/^INFO/.test(text.trim())) console.log(`${label}: ${text.trim()}`);
        return;
      }
      if (found[1] === "PASS") {
        passes++;
        console.log(`PASS ${label}: ${found[2]}`);
      } else {
        failures++;
        report.fail(`${label}: ${found[2]}`, "reported by the upstream proof");
      }
    };
    const feed = chunk => {
      buffer += chunk;
      const lines = buffer.split("\n");
      buffer = lines.pop();
      lines.forEach(line);
    };
    child.stdout.setEncoding("utf8").on("data", feed);
    child.stderr.setEncoding("utf8").on("data", feed);
    child.on("close", code => {
      clearTimeout(deadline);
      clearInterval(watcher);
      if (buffer) line(buffer);
      for (const dir of work) for (const sub of ["old", "new", "react-native", "gpui"]) spawnSync(lsregister, ["-u", join(dir, sub, "Ardia.app")], { timeout: 60_000, stdio: "ignore" });
      if (code !== 0 && failures === 0) report.fail(`${label} finished`, `exit ${code}; ${tail.slice(-5).join(" | ")}`);
      else if (passes === 0) report.fail(`${label} finished`, `no check passed; ${tail.slice(-5).join(" | ")}`);
      else if (code === 0) console.log(`PASS ${label} finished with ${passes} checks`);
      done();
    });
  });
}

async function upstream() {
  const library = join(homedir(), "Library");
  const handoffId = "com.ardia.browser.handoffrace";
  const handoffPaths = [join(library, "WebKit", handoffId), join(library, "Caches", handoffId), join(library, "HTTPStorages", handoffId),
    join(library, "HTTPStorages", `${handoffId}.binarycookies`), join(library, "Preferences", `${handoffId}.plist`),
    join(library, "Saved Application State", `${handoffId}.savedState`)];
  const existing = new Set(handoffPaths.filter(existsSync));
  const previous = testCopy(previousSource, join(root, "up"), { kind: "react-native", label: "upprev", data: join(root, "unused"), environment: false });
  const candidate = testCopy(candidateSource, join(root, "uc"), { kind: "gpui", label: "upcand", data: join(root, "unused"), environment: false });
  copies.push(previous, candidate);
  await runUpstream("carryover.sh", [previous.app, candidate.app, "--gpui"], "carryover.sh");
  await runUpstream("handoff-race.sh", [previous.app, candidate.app], "handoff-race.sh");
  spawnSync("defaults", ["delete", handoffId], { stdio: "ignore", timeout: 20_000 });
  for (const path of handoffPaths) if (!existing.has(path)) rmSync(path, { recursive: true, force: true });
}

async function imported(base) {
  const preview = shortData(join(root, "p"));
  const destination = shortData(join(root, "i"));
  const bundleId = testBundleId("import");
  const seedCopy = testCopy(candidateSource, join(root, "ic"), { kind: "gpui", label: "import", data: destination, bundleId });
  copies.push(seedCopy);
  const extension = join(root, "import-extension");
  mkdirSync(extension);
  writeFileSync(join(extension, "manifest.json"), JSON.stringify({
    manifest_version: 3, name: "Ardia imported profile fixture", version: "1.0.0", permissions: ["storage"],
    host_permissions: ["http://127.0.0.1/*"], background: { scripts: ["background.js"], persistent: false },
    content_scripts: [{ matches: ["http://127.0.0.1/*"], js: ["content.js"], run_at: "document_start" }],
  }));
  writeFileSync(join(extension, "background.js"), `chrome.runtime.onMessage.addListener((message, sender, respond) => {
  (async () => {
    if (message.token) await chrome.storage.local.set({ token: message.token });
    respond({ token: (await chrome.storage.local.get("token")).token ?? null });
  })().catch(error => respond({ error: error.message }));
  return true;
});\n`);
  writeFileSync(join(extension, "content.js"), `document.addEventListener("DOMContentLoaded", () => {
  const set = document.documentElement.dataset;
  chrome.runtime.sendMessage({ token: set.token ?? null }).then(reply => { set.extensionFixture = JSON.stringify(reply); }, error => { set.extensionFixture = JSON.stringify({ error: error.message }); });
}, { once: true });\n`);
  const profile = importedProfile(preview, "");
  const storeId = storeIdentifier(preview, "");
  const records = join("Chromium", "WebKit Extensions", storeId);
  const previewApp = new GpuiApp({ ...seedCopy, data: preview }, { log: join(root, "import-preview.log") });
  drivers.push({ quit: () => previewApp.quit(), kill: () => previewApp.kill() });
  const seeded = await report.check("a synthetic preview profile stores website data and extension storage in its own WebKit store", async () => {
    seedGpuiData(preview, gpuiSession({ tabs: [{ id: "import", url: `${base}/k/imp`, engine: "webkit" }], settings: { websiteEngines: { [base]: "webkit" } } }));
    served = "import-set";
    await previewApp.start();
    const inspection = await previewApp.extensions("inspect", { path: extension });
    await previewApp.extensions("load", { profile: "default", path: extension, fingerprint: inspection.fingerprint, permissions: ["storage"], origins: ["http://127.0.0.1/*"] });
    await previewApp.call("tabs.navigate", { tab: "import", url: `${base}/k/imp` });
    await pageReport("/k/imp", "import-set", seen => has(seen, "imp") && seen.reply?.token === token);
    await sleep(2000);
    assert.equal((await previewApp.quit()).how, "quit");
    assert(existsSync(join(preview, records, "extensions.json")), `no extension records at <preview>/${records}`);
  });
  seedGpuiData(destination, gpuiSession({
    profiles: [{ id: "default", name: "Personal" }, { id: profile, name: "Imported" }],
    windows: [{ id: "w1", profileId: profile }],
    tabs: [{ id: "import", windowId: "w1", profileId: profile, url: `${base}/k/imp`, engine: "webkit" }],
    settings: { websiteEngines: { [base]: "webkit" } },
  }));
  mkdirSync(join(destination, "Chromium"), { recursive: true, mode: 0o700 });
  writeFileSync(join(destination, "Chromium", "WebKit Imported Stores.json"), JSON.stringify({
    version: 1, destination: join(destination, "Chromium"), entries: [{ profile, sourceScope: preview, sourceProfile: "", identifier: storeId }],
  }), { mode: 0o600 });
  if (existsSync(join(preview, records))) cpSync(join(preview, records), join(destination, records), { recursive: true });
  const mapped = new GpuiApp(seedCopy, { log: join(root, "import-mapped.log"), env: { ARDIA_TEST: "importedStores=scratch" } });
  drivers.push({ quit: () => mapped.quit(), kill: () => mapped.kill() });
  const started = await report.check("the instance starts with ARDIA_TEST=importedStores=scratch on the imported profile", async () => {
    served = "import-read";
    reports = [];
    await mapped.start();
  });
  const names = [
    "personal.state maps the imported profile to the preview's store id",
    "the imported profile's page finds the preview's cookies and localStorage under that store id",
    "the imported profile's extension finds its chrome.storage under that store id",
  ];
  if (!started) {
    for (const name of names) report.fail(name, "not run, because the instance did not start");
  } else {
    await report.check(names[0], async () => {
      const state = await mapped.call("personal.state", { profile });
      assert.deepEqual(state.importedStores, [{ profile, storeId }]);
      assert.equal(state.storeId, storeId);
    });
    await report.check(names[1], async () => {
      await pageReport("/k/imp", "import-read", seen => has(seen, "imp"), 45_000).catch(error => {
        const last = [...reports].reverse().find(entry => entry.path === "/k/imp");
        throw new Error(`${error.message}; last seen ${JSON.stringify(last && { cookie: last.cookie, storage: last.storage })}`);
      });
    });
    await report.check(names[2], async () => {
      assert(seeded, "the preview's extension records were not made");
      const rows = (await mapped.extensions("list", { profile })).extensions;
      assert.equal(rows.length, 1, `listed ${JSON.stringify(rows)}`);
      await pageReport("/k/imp", "import-read", seen => seen.reply?.token === token, 45_000);
    });
    await report.check("the imported-store instance quits cleanly", async () => assert.equal((await mapped.quit()).how, "quit"));
  }
  const plain = new GpuiApp(seedCopy, { log: join(root, "import-plain.log") });
  drivers.push({ quit: () => plain.quit(), kill: () => plain.kill() });
  await report.check("negative control: without importedStores=scratch the same folder maps nothing and the page sees no preview data", async () => {
    served = "import-plain";
    reports = [];
    await plain.start();
    const state = await plain.call("personal.state", { profile });
    assert.deepEqual(state.importedStores, []);
    assert.notEqual(state.storeId, storeId);
    const seen = await pageReport("/k/imp", "import-plain");
    await sleep(1500);
    const last = [...reports].reverse().find(entry => entry.load === seen.load);
    assert(!last.cookie.includes("imp_persist") && !last.storage.imp_ls, "the page saw the preview's data without the mapping");
    assert.equal((await plain.quit()).how, "quit");
  });
}

try {
  const previousKind = kindOf(previousSource);
  console.log(`Carrying ${previousKind} build ${buildOf(previousSource)} over to build ${buildOf(candidateSource)} and back; parts: ${parts.join(", ")}`);
  await report.check("the candidate is a GPUI build", () => assert.equal(kindOf(candidateSource), "gpui"));
  if (release) {
    await report.check("the previous app is a signed personal build older than the candidate", () => {
      assert(Number(buildOf(previousSource)) < Number(buildOf(candidateSource)));
      return releaseIdentity(previousSource, previousKind);
    });
    await report.check("the candidate is a signed personal GPUI release candidate", () => releaseIdentity(candidateSource, "gpui"));
  }
  const port = await fixture.listen();
  const base = `http://127.0.0.1:${port}`;
  const cover = `http://localhost:${port}`;
  if (parts.includes("generic")) await generic(previousKind, base, cover);
  if (parts.includes("upstream")) {
    if (previousKind === "react-native") await upstream();
    else await report.check("the upstream React Native proofs are replaced by the GPUI-to-GPUI carryover and hand-off checks above", () => {
      assert(parts.includes("generic"), "the GPUI-to-GPUI checks did not run");
    });
  }
  if (parts.includes("imported")) await imported(base);
  for (const driver of drivers) {
    await driver.quit().catch(() => {});
    await driver.kill();
  }
  await report.check("no crash report from any test copy", () => {
    const found = crashReports([...copies.map(copy => copy.bundleId), ...copies.map(copy => copy.app), "com.ardia.browser.gpuicarryover", "com.ardia.browser.handoffrace"]);
    assert.deepEqual(found, []);
  });
  const skipped = allParts.filter(part => !parts.includes(part));
  if (skipped.length) report.fail("every part ran", `ARDIA_CARRYOVER_PARTS left out ${skipped.join(", ")}`);
} catch (error) {
  report.fail("the smoke ran to the end", error.stack ?? error);
} finally {
  for (const driver of drivers) {
    await driver.quit().catch(() => {});
    await driver.kill();
  }
  await fixture.close();
  for (const copy of copies) forgetCopy(copy);
}
await report.check("the fixture server answered every request it was sent", () => assert.deepEqual(fixture.failures.map(String), []));
if (report.passed) {
  scratch.remove();
  console.log("PASS every carryover check");
} else {
  console.log(`FAIL ${report.failures.length} check(s); test files kept for inspection: ${root}`);
  process.exitCode = 1;
}
