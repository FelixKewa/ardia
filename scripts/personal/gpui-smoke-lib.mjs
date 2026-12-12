import assert from "node:assert/strict";
import { createCipheriv, createDecipheriv, createHash, hkdfSync, randomBytes } from "node:crypto";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, rmdirSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { createConnection } from "node:net";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const repo = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
export const stayAwake = () => {
  if (process.platform !== "darwin") return null;
  const holder = spawn("caffeinate", ["-i", "-s", "-w", String(process.pid)], { stdio: "ignore" });
  holder.on("error", () => {});
  holder.unref();
  return holder;
};
stayAwake();
export const sleep = ms => new Promise(done => setTimeout(done, ms));
export const lsregister = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
export const run = (command, args, options = {}) => execFileSync(command, args, { encoding: "utf8", timeout: 300_000, stdio: ["ignore", "pipe", "pipe"], ...options });
export const RELEASE_BUNDLE_ID = "com.ardia.browser";
export const ALL_WEBSITES = ["http://*/*", "https://*/*"];
const SOCKET_DATA_LIMIT = 82;
const TEST_BUNDLE = /^dev\.ardia\.smoke\.[a-z]+\.[a-z0-9]{8}$/;
const LIVE_SUPPORT = join(homedir(), "Library/Application Support", RELEASE_BUNDLE_ID);

export const plistValue = (app, key) => {
  try {
    return run("plutil", ["-extract", key, "raw", join(app, "Contents/Info.plist")]).trim();
  } catch {
    return null;
  }
};
export const executableOf = app => join(app, "Contents/MacOS", plistValue(app, "CFBundleExecutable") ?? "");
export const kindOf = app => {
  if (plistValue(app, "ArdiaMacApp") === "gpui") return "gpui";
  if (existsSync(join(app, "Contents/Resources/main.jsbundle"))) return "react-native";
  if (plistValue(app, "ACPersonalBuild") === null && existsSync(join(app, "Contents/MacOS/ardia"))) return "gpui";
  throw new Error(`${app} is neither a GPUI build (ArdiaMacApp=gpui) nor a React Native build (main.jsbundle)`);
};
export const buildOf = app => plistValue(app, "CFBundleVersion");

export function usage(text, count, argv = process.argv.slice(2)) {
  const positional = argv.filter(value => !value.startsWith("--"));
  const unknown = argv.filter(value => value.startsWith("--") && value !== "--release");
  if (argv.includes("--help") || argv.includes("-h")) {
    console.log(text);
    process.exit(0);
  }
  if (positional.length !== count || unknown.length) {
    console.error(text);
    process.exit(64);
  }
  for (const app of positional) {
    if (/^\/Applications\//.test(resolve(app))) {
      console.error("Pass a build or an unzipped candidate, never an installed app.");
      process.exit(64);
    }
    if (!existsSync(join(resolve(app), "Contents/Info.plist"))) {
      console.error(`${app} is not an app bundle.`);
      process.exit(64);
    }
  }
  return { apps: positional.map(app => resolve(app)), release: argv.includes("--release") };
}

export function scratchRoot(label) {
  const base = resolve(process.env.ARDIA_SMOKE_ROOT ?? join(homedir(), "ardia-scratch/pipeline-dev"));
  const made = [];
  for (let at = base; !existsSync(at); at = dirname(at)) made.unshift(at);
  mkdirSync(base, { recursive: true, mode: 0o700 });
  const dir = mkdtempSync(join(base, `smoke-${label}-`));
  return {
    dir,
    remove() {
      rmSync(dir, { recursive: true, force: true });
      for (const created of made.reverse()) {
        try {
          rmdirSync(created);
        } catch {
          break;
        }
      }
    },
  };
}

export function checks() {
  const failures = [];
  const self = {
    failures,
    async check(name, body) {
      try {
        const detail = await body();
        console.log(`PASS ${name}${typeof detail === "string" && detail ? ` (${detail})` : ""}`);
        return true;
      } catch (error) {
        failures.push(name);
        console.log(`FAIL ${name}: ${String(error?.stack ?? error).split("\n").slice(0, 4).join(" | ")}`);
        return false;
      }
    },
    async sequence(steps) {
      let blocked = null;
      for (const [name, body] of steps) {
        if (blocked) {
          self.fail(name, `not run, because "${blocked}" failed`);
          continue;
        }
        if (!(await self.check(name, body))) blocked = name;
      }
      return !blocked;
    },
    fail(name, reason) {
      failures.push(name);
      console.log(`FAIL ${name}: ${reason}`);
    },
    get passed() {
      return failures.length === 0;
    },
  };
  return self;
}

export function shortData(path) {
  assert(Buffer.byteLength(path) <= SOCKET_DATA_LIMIT, `the data path ${path} is too long for the control socket`);
  return path;
}

const entitlementsOf = (app, file) => {
  const found = spawnSync("codesign", ["-d", "--entitlements", "-", "--xml", app], { encoding: "utf8", timeout: 60_000 });
  const xml = found.status === 0 ? found.stdout.trim() : "";
  if (!xml.startsWith("<?xml")) return null;
  writeFileSync(file, xml);
  return file;
};

export const testBundleId = label => `dev.ardia.smoke.${label}.${randomBytes(4).toString("hex")}`;

export function testCopy(source, dir, { kind, label, data, removeKeys = [], bundleId = testBundleId(label), environment = true }) {
  assert.match(bundleId, TEST_BUNDLE);
  mkdirSync(dir, { recursive: true });
  const app = join(dir, "Ardia.app");
  const info = join(app, "Contents/Info.plist");
  run("ditto", [source, app]);
  run("plutil", ["-replace", "CFBundleIdentifier", "-string", bundleId, info]);
  run("plutil", ["-replace", "CFBundleName", "-string", `Ardia Smoke ${label}`, info]);
  run("plutil", ["-replace", "CFBundleDisplayName", "-string", `Ardia Smoke ${label}`, info]);
  if (environment) run("plutil", ["-replace", "LSEnvironment", "-json", JSON.stringify({ ARDIA_DATA_DIR: data, ARDIA_BACKGROUND: "1" }), info]);
  else spawnSync("plutil", ["-remove", "LSEnvironment", info], { stdio: "ignore" });
  const stripped = ["ACPersonalBuild", "ACPersonalSigningCertificateSHA256", "CFBundleURLTypes", "CFBundleDocumentTypes",
    "NSUserActivityTypes", "NSServices", "SUFeedURL", "SUPublicEDKey", ...removeKeys];
  for (const key of stripped) spawnSync("plutil", ["-remove", key, info], { stdio: "ignore" });
  for (const key of ["ACPersonalBuild", "ACPersonalSigningCertificateSHA256"]) {
    assert.notEqual(spawnSync("plutil", ["-extract", key, "xml1", "-o", "-", info]).status, 0, `${key} survived in the test copy`);
  }
  const entitlements = entitlementsOf(source, join(dir, "entitlements.plist"))
    ?? (kind === "gpui" ? join(repo, "crates/ardia-app/resources/Ardia.entitlements") : null);
  run("codesign", ["--force", "--deep", "--sign", "-", app]);
  run("codesign", ["--force", "--sign", "-", ...(entitlements ? ["--entitlements", entitlements] : []), app]);
  run("codesign", ["--verify", "--deep", "--strict", app]);
  run(lsregister, ["-f", app]);
  return { app, bundleId, kind, executable: executableOf(app), data };
}

export function forgetCopy(copy) {
  if (!copy) return;
  spawnSync(lsregister, ["-u", copy.app], { timeout: 60_000 });
  if (!TEST_BUNDLE.test(copy.bundleId)) return;
  spawnSync("defaults", ["delete", copy.bundleId], { timeout: 20_000, stdio: "ignore" });
  const library = join(homedir(), "Library");
  for (const path of [
    join(library, "WebKit", copy.bundleId),
    join(library, "Caches", copy.bundleId),
    join(library, "HTTPStorages", copy.bundleId),
    join(library, "HTTPStorages", `${copy.bundleId}.binarycookies`),
    join(library, "Preferences", `${copy.bundleId}.plist`),
    join(library, "Saved Application State", `${copy.bundleId}.savedState`),
    join(library, "Application Support", copy.bundleId),
  ]) rmSync(path, { recursive: true, force: true });
}

export function pidsOf(executable) {
  const table = spawnSync("ps", ["-ww", "-axo", "pid=,command="], { encoding: "utf8", timeout: 20_000, maxBuffer: 64 << 20 });
  if (table.status !== 0) throw new Error(`ps failed: ${table.stderr}`);
  return table.stdout.split("\n").flatMap(line => {
    const found = /^\s*(\d+)\s+(.*)$/.exec(line);
    if (!found) return [];
    const command = found[2];
    return command === executable || command.startsWith(`${executable} `) ? [Number(found[1])] : [];
  });
}

export const sessionVersion = file => {
  try {
    const version = Number(JSON.parse(readFileSync(file, "utf8")).version);
    return Number.isSafeInteger(version) ? version : 0;
  } catch {
    return 0;
  }
};

export const olderBuildSession = (previousKind, previousVersion, candidateVersion) =>
  previousKind === "gpui" && previousVersion > 0 && candidateVersion > previousVersion ? `session-older-build-v${previousVersion}.json` : null;

export function pythonTiming() {
  const found = spawnSync("/bin/bash", ["-c", "command -v python3"], { encoding: "utf8" }).stdout.trim() || "none";
  const started = process.hrtime.bigint();
  const probe = spawnSync("python3", ["-c", "import http.server"], { encoding: "utf8", timeout: 120_000 });
  const seconds = Number(process.hrtime.bigint() - started) / 1e9;
  return `INFO python3 is ${found}; import http.server took ${seconds.toFixed(2)} s (${probe.error ? probe.error.code ?? probe.error.message : `exit ${probe.status}`})`;
}

export const until = async (name, test, timeout = 30_000, interval = 150) => {
  let last;
  for (const end = Date.now() + timeout; Date.now() < end; await sleep(interval)) {
    try {
      const answer = await test();
      if (answer) return answer;
    } catch (error) {
      last = error.message;
    }
  }
  throw new Error(`Timed out waiting for ${name}${last ? `: ${last}` : ""}`);
};

const webkitStoresOf = bundleId => {
  const library = join(homedir(), "Library");
  return [join(library, "WebKit", bundleId), join(library, "HTTPStorages", bundleId), join(library, "HTTPStorages", `${bundleId}.binarycookies`)].filter(existsSync);
};

export const webkitCookiesOnDisk = (bundleId, names, timeout = 30_000) =>
  until(`the WebKit cookies ${names.join(", ")} to reach disk`, () => {
    const stores = webkitStoresOf(bundleId);
    return stores.length > 0 && names.every(name => spawnSync("grep", ["-rlaF", "--", name, ...stores], { timeout: 20_000 }).status === 0);
  }, timeout, 250);

export function controlCall(data, method, params = {}, timeout = 100_000) {
  return new Promise((done, fail) => {
    const id = Math.floor(Math.random() * 1e9);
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
        if (answer.error) fail(Object.assign(new Error(answer.error.message), { code: answer.error.code }));
        else done(answer.result);
      }
      received = received.slice(received.lastIndexOf("\n") + 1);
    });
  });
}

export class GpuiApp {
  constructor(copy, { log, env = {} } = {}) {
    this.copy = copy;
    this.data = copy.data;
    this.log = log;
    this.env = env;
    this.pid = null;
  }
  call(method, params = {}, timeout) {
    return controlCall(this.data, method, params, timeout);
  }
  get alive() {
    return this.pid !== null && pidsOf(this.copy.executable).includes(this.pid);
  }
  async start({ waitForSocket = true, timeout = 90_000 } = {}) {
    const before = new Set(pidsOf(this.copy.executable));
    const env = { ARDIA_BACKGROUND: "1", ARDIA_DATA_DIR: this.data, ...this.env };
    run("open", ["-g", "-n", ...Object.entries(env).filter(([, value]) => value !== null && value !== undefined)
      .flatMap(([key, value]) => ["--env", `${key}=${value}`]), "--stdout", this.log, "--stderr", this.log, this.copy.app]);
    this.pid = await until("the app process", () => {
      const fresh = pidsOf(this.copy.executable).filter(pid => !before.has(pid));
      return fresh.length === 1 ? fresh[0] : null;
    }, 30_000);
    if (waitForSocket) {
      await until("the control socket", async () => {
        if (!this.alive) throw new Error(`the app exited; log: ${this.tail()}`);
        return existsSync(join(this.data, "ArdiaControl.sock")) && await this.call("windows", {}, 5000).then(() => true, () => false);
      }, timeout, 250);
    }
    return this.pid;
  }
  tail(lines = 15) {
    return existsSync(this.log) ? readFileSync(this.log, "utf8").split("\n").slice(-lines).join(" | ") : "no log";
  }
  async quit() {
    if (!this.alive) return { how: "gone" };
    await this.call("quit", {}, 10_000).catch(() => {});
    try {
      await until("the app to quit", () => !this.alive, 30_000);
      return { how: "quit" };
    } catch {
      if (this.alive) process.kill(this.pid, "SIGTERM");
      await until("the app to stop", () => !this.alive, 20_000).catch(() => {});
      if (this.alive) process.kill(this.pid, "SIGKILL");
      return { how: "SIGTERM" };
    }
  }
  async kill() {
    for (const pid of pidsOf(this.copy.executable)) {
      try { process.kill(pid, "SIGKILL"); } catch {}
    }
  }
  extensions(verb, params = {}, timeout) {
    return this.call(`webkitExtensions.${verb}`, params, timeout);
  }
}

export class GpuiDriver {
  constructor(copy, { log, env = {} }) {
    this.kind = "gpui";
    this.copy = copy;
    this.app = new GpuiApp(copy, { log, env });
  }
  async start({ session } = {}) {
    if (session) seedGpuiData(this.copy.data, session);
    await this.app.start();
  }
  get pid() { return this.app.pid; }
  get alive() { return this.app.alive; }
  quit() { return this.app.quit(); }
  kill() { return this.app.kill(); }
  inspect(path) { return this.app.extensions("inspect", { path }); }
  async load(grant) { return (await this.app.extensions("load", { profile: "default", ...grant })).row; }
  async list() { return (await this.app.extensions("list", { profile: "default" })).extensions; }
  navigate(tab, url) { return this.app.call("tabs.navigate", { tab, url }); }
  async tabs() { return (await this.app.call("tabs.list")).map(tab => ({ id: tab.id, url: tab.url, profile: tab.profile })); }
  session(spec) { return gpuiSession(spec); }
}

export class ReactNativeDriver {
  constructor(copy, { log, env = {} }) {
    this.kind = "react-native";
    this.copy = copy;
    this.log = log;
    this.env = env;
    this.instance = null;
  }
  async start({ session } = {}) {
    const { launch } = await import("../lib/instance.mjs");
    this.instance = await launch(this.copy.app, {
      data: this.copy.data, log: this.log, probe: true, js: "none", onboarded: true, env: this.env, ...(session ? { session } : {}),
    });
  }
  get pid() { return this.instance?.pid ?? null; }
  get alive() { return !!this.instance?.alive; }
  async quit() {
    if (!this.instance) return { how: "gone" };
    const done = await this.instance.quit();
    this.instance = null;
    return done;
  }
  async kill() {
    for (const pid of pidsOf(this.copy.executable)) {
      try { process.kill(pid, "SIGKILL"); } catch {}
    }
  }
  engine(name, args = {}, timeout = 120_000) {
    return this.instance.eval(`return ac.engine.call(${JSON.stringify(name)}, ${JSON.stringify(args)})`, { timeout });
  }
  inspect(path) { return this.engine("webKit.extensionInspect", { path }); }
  load(grant) { return this.engine("webKit.extensionLoad", { profile: "", ...grant }); }
  async list() { return (await this.engine("webKit.extensionList", { profile: "" }, 60_000)).extensions; }
  navigate(tab, url) {
    return this.instance.eval(`ac.store.getState().navigate(${JSON.stringify(tab)}, ${JSON.stringify(url)}, { userInitiated: true }); return true`);
  }
  tabs() {
    return this.instance.eval(`const tabs = ac.store.getState().tabs; return (Array.isArray(tabs) ? tabs : Object.values(tabs)).map(t => ({ id: t.id, url: t.url, profile: t.profileId }))`);
  }
  async session({ profiles = [{ id: "default", name: "Personal" }], windows, tabs, settings = {} }) {
    const { session } = await import("../lib/instance.mjs");
    return session({
      profiles: profiles.map(profile => ({ ...profile })),
      windows: (windows ?? [{ id: "w1", profileId: profiles[0].id }]).map(window => ({ ...window })),
      tabs: tabs.map(({ engine, ...tab }) => ({ windowId: "w1", ...tab, title: tab.id })),
      settings: { cliControl: true, engineSwitchCarriesSiteData: false, ...settings },
    });
  }
}

export const driverFor = (copy, options) => (copy.kind === "gpui" ? new GpuiDriver(copy, options) : new ReactNativeDriver(copy, options));

const ABORT_CODES = new Set(["ECONNRESET", "ECONNABORTED", "EPIPE", "ERR_STREAM_PREMATURE_CLOSE"]);

export const clientAborted = (request, error) => (request.destroyed && !request.complete) || ABORT_CODES.has(error?.code) || error?.message === "aborted";

const TIMEOUT_SHIM = `
const { spawn } = require("node:child_process");
const { constants } = require("node:os");
const [limit, command, ...args] = process.argv.slice(2);
const seconds = Number(limit);
if (!(seconds >= 0) || !command) {
  console.error("usage: timeout SECONDS COMMAND [ARGUMENT]...");
  process.exit(125);
}
const child = spawn(command, args, { stdio: "inherit", detached: true });
const stop = name => {
  try { process.kill(-child.pid, name); } catch { child.kill(name); }
};
let expired = false;
const timer = setTimeout(() => {
  expired = true;
  stop("SIGTERM");
  setTimeout(() => stop("SIGKILL"), 5000).unref();
}, seconds * 1000);
child.on("error", error => {
  console.error("timeout: " + command + ": " + (error.code === "ENOENT" ? "No such file or directory" : error.message));
  process.exit(error.code === "ENOENT" ? 127 : 126);
});
child.on("exit", (code, signal) => {
  clearTimeout(timer);
  process.exit(expired ? 124 : code ?? 128 + (constants.signals[signal] ?? 0));
});
for (const name of ["SIGINT", "SIGTERM", "SIGHUP"]) process.on(name, () => stop(name));
`;

export function installTimeoutShim(directory) {
  mkdirSync(directory, { recursive: true });
  writeFileSync(join(directory, "timeout"), `#!${process.execPath}\n${TIMEOUT_SHIM}`, { mode: 0o755 });
  return directory;
}

export function fixtureServer(handler) {
  const failures = [];
  const server = createServer((request, response) => {
    Promise.resolve().then(() => handler(request, response)).catch(error => {
      if (clientAborted(request, error)) return;
      failures.push(error);
      if (!response.headersSent) response.writeHead(500, { "Content-Type": "text/plain" });
      if (!response.writableEnded) response.end(String(error?.message ?? error));
    });
  });
  return {
    server,
    failures,
    async listen() {
      await new Promise((done, fail) => {
        server.on("error", fail);
        server.listen(0, "127.0.0.1", done);
      });
      return server.address().port;
    },
    async close() {
      server.closeAllConnections();
      await new Promise(done => server.close(done));
    },
  };
}

export const readBody = request => new Promise((done, fail) => {
  let body = "";
  request.setEncoding("utf8");
  request.on("data", chunk => { body += chunk; });
  request.on("end", () => done(body));
  request.on("error", fail);
});

export function gpuiSession({ profiles = [{ id: "default", name: "Personal" }], windows, tabs, settings = {} }) {
  const session = JSON.parse(readFileSync(join(repo, "scripts/agent/config_matrix/session-template.json"), "utf8"));
  const now = Date.now();
  const template = session.profiles.default;
  session.profiles = Object.fromEntries(profiles.map((profile, index) => [profile.id, { ...template, ...profile, createdAt: now - 10_000 + index }]));
  session.profileOrder = profiles.map(profile => profile.id);
  const windowTemplate = session.windows[0];
  const shaped = (windows ?? [{ id: "w1", profileId: profiles[0].id }]).map((window, index) => {
    const own = tabs.filter(tab => (tab.windowId ?? "w1") === window.id);
    return {
      ...windowTemplate, ...window, frame: [100 + index * 40, 80 + index * 40, 1200, 780], createdAt: now - 5000 + index,
      tabIds: own.map(tab => tab.id), activeTabIds: { [window.profileId]: own[0]?.id },
    };
  });
  session.windows = shaped;
  session.windowOrder = shaped.map(window => window.id);
  session.focusedWindowId = shaped[0].id;
  session.tabs = tabs.map((tab, index) => {
    const windowId = tab.windowId ?? "w1";
    const profileId = tab.profileId ?? shaped.find(window => window.id === windowId).profileId;
    return {
      id: tab.id, windowId, profileId, url: tab.url, title: tab.id, favicon: null, pin: null, muted: false, zoom: 1,
      customTitle: null, customIcon: null, pinnedUrl: null, page: { kind: "idle" }, openerId: null,
      createdAt: now - 1000 + index, lastActiveAt: now - 1000 - index, engine: tab.engine,
    };
  });
  for (const key of ["groups", "splits", "closedTabs", "closedWindows", "closedGroups", "deletedGroups", "cleanedTabs"]) session[key] = [];
  Object.assign(session.settings, {
    cliControl: true, restoreSession: true, searchSuggestions: false, engineSwitchCarriesSiteData: false,
    warnBeforeQuitting: false, warnBeforeClosingWindow: false, warnBeforeClosingLastTab: false, ...settings,
  });
  return session;
}

export function seedGpuiData(data, session) {
  mkdirSync(data, { recursive: true, mode: 0o700 });
  const now = Date.now();
  if (session) writeFileSync(join(data, "session.json"), JSON.stringify(session));
  writeFileSync(join(data, "onboarding.json"), JSON.stringify({ startedAt: now, completedAt: now, version: 1 }));
  writeFileSync(join(data, "telemetry.json"), JSON.stringify({ sharing: false, installId: null, decidedAt: now, askDoneAt: now }));
}

export const hash = value => createHash("sha256").update(value).digest("hex");
export const importedProfile = (scope, profile) => `preview-import-${hash(`ardia.preview-import|${scope}|${profile}`).slice(0, 32)}`;
export const storeIdentifier = (scope, profile) => {
  const bytes = Buffer.from(hash(`ardia.webkit|${scope}|${profile}`).slice(0, 32), "hex");
  bytes[6] = (bytes[6] & 15) | 80;
  bytes[8] = (bytes[8] & 63) | 128;
  const hex = bytes.toString("hex").toUpperCase();
  return [hex.slice(0, 8), hex.slice(8, 12), hex.slice(12, 16), hex.slice(16, 20), hex.slice(20)].join("-");
};

const SEALED_HEADER = Buffer.concat([Buffer.from("ArdiaWCK"), Buffer.from([1])]);
const sealingKey = secret => Buffer.from(hkdfSync("sha256", secret, Buffer.alloc(0), "ardia.webcrypto.master-key.v1", 32));
export function sealMasterKey(secret, master) {
  assert.equal(master.length, 16);
  const nonce = randomBytes(12);
  const cipher = createCipheriv("aes-256-gcm", sealingKey(secret), nonce);
  cipher.setAAD(SEALED_HEADER);
  const sealed = Buffer.concat([cipher.update(master), cipher.final()]);
  return Buffer.concat([SEALED_HEADER, nonce, sealed, cipher.getAuthTag()]);
}
export function openMasterKey(secret, file) {
  assert.equal(file.length, 53, `a sealed key is 53 bytes, this one ${file.length}`);
  assert(file.subarray(0, 9).equals(SEALED_HEADER), "the sealed key must start with ArdiaWCK and version 1");
  const decipher = createDecipheriv("aes-256-gcm", sealingKey(secret), file.subarray(9, 21));
  decipher.setAAD(SEALED_HEADER);
  decipher.setAuthTag(file.subarray(37));
  return Buffer.concat([decipher.update(file.subarray(21, 37)), decipher.final()]);
}

export function releaseIdentity(app, kind) {
  run("codesign", ["--verify", "--deep", "--strict", app]);
  assert.equal(plistValue(app, "CFBundleIdentifier"), RELEASE_BUNDLE_ID);
  assert.equal(plistValue(app, "ACPersonalBuild"), "true", "a signed release candidate carries ACPersonalBuild");
  assert.match(plistValue(app, "ACPersonalSigningCertificateSHA256") ?? "", /^[0-9a-f]{64}$/);
  if (kind === "gpui") {
    assert.equal(plistValue(app, "ArdiaMacApp"), "gpui");
    assert.equal(plistValue(app, "CFBundleExecutable"), "Ardia");
    assert.equal(plistValue(app, "ArdiaEngineMatch"), "exact");
  }
  assert.match(buildOf(app) ?? "", /^\d+$/);
  return `${kind} build ${buildOf(app)}`;
}

export const liveFolderPresent = () => existsSync(LIVE_SUPPORT);

export async function isolatedBoot(candidate, root, report) {
  await report.check("an unmodified copy of the signed candidate boots isolated with the mock keychain and writes its receipt", async () => {
    assert(!liveFolderPresent(), `${LIVE_SUPPORT} exists: this copy keeps the release bundle id and would share that install's preferences, so it runs only on a machine without a live Ardia (CI)`);
    const dir = join(root, "iso");
    const data = shortData(join(root, "i"));
    mkdirSync(dir);
    mkdirSync(data, { mode: 0o700 });
    const app = join(dir, "Ardia.app");
    run("ditto", [candidate, app]);
    run("codesign", ["--verify", "--deep", "--strict", app]);
    const copy = { app, bundleId: RELEASE_BUNDLE_ID, executable: executableOf(app), data };
    const instance = new GpuiApp(copy, { log: join(root, "isolated.log") });
    try {
      const pid = await instance.start({ waitForSocket: false });
      const receipt = await until("personal-launch.json", () => {
        if (!instance.alive) throw new Error(`the copy exited: ${instance.tail()}`);
        const path = join(data, "personal-launch.json");
        return existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : null;
      }, 90_000, 250);
      const mode = statSync(join(data, "personal-launch.json")).mode & 0o777;
      assert.equal(mode, 0o600, "the receipt is mode 0600");
      assert.equal(receipt.version, 1);
      assert.equal(receipt.launch, "isolated");
      assert.equal(receipt.mockKeychain, true);
      assert.equal(receipt.pid, pid, "the receipt's pid is the process this proof started");
      assert.equal(receipt.build, buildOf(candidate));
      assert.equal(typeof receipt.startedAt, "number");
      return `pid ${pid}, build ${receipt.build}`;
    } finally {
      await instance.quit();
      await instance.kill();
      spawnSync(lsregister, ["-u", app], { timeout: 60_000 });
    }
  });
}

export function listing(root) {
  const out = [];
  const walk = (dir, prefix) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const relative = prefix ? `${prefix}/${entry.name}` : entry.name;
      if (entry.isDirectory()) walk(join(dir, entry.name), relative);
      else out.push(relative);
    }
  };
  if (existsSync(root)) walk(root, "");
  return out.sort();
}
