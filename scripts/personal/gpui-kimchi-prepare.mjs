#!/usr/bin/env node
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, realpathSync, renameSync, writeFileSync } from "node:fs";
import { createConnection } from "node:net";
import { join, resolve } from "node:path";

const usage = `Usage: node scripts/personal/gpui-kimchi-prepare.mjs --app <Ardia.app> --data <folder> [options]

Prepares the data folder of the Ardia Kimchi development copy with the app
hidden. A folder without a saved session gets one profile that opens Netflix,
YouTube, Viki and Kimchi Reader in WebKit. With --extension, loads that unpacked
folder into the default profile with exactly the grants given, over the control
socket, which is turned off again before this exits.

  --extension <folder>     The unpacked extension to load
  --permissions <a,b>      Extension APIs to allow
  --origins <a,b>          Website patterns to allow
  --fingerprint <sha256>   Load only if the folder's fingerprint is this one
  --env <NAME=VALUE>       Extra environment for the hidden app; may repeat
  -h, --help               Print this help`;

const WEBKIT_SITES = ["https://www.netflix.com", "https://kimchi-reader.app", "https://www.youtube.com", "https://m.youtube.com", "https://www.viki.com"];

const options = { permissions: [], origins: [], env: [] };
const args = process.argv.slice(2);
while (args.length) {
  const flag = args.shift();
  if (flag === "-h" || flag === "--help") {
    console.log(usage);
    process.exit(0);
  }
  const value = args.shift();
  if (value === undefined || !["--app", "--data", "--extension", "--permissions", "--origins", "--fingerprint", "--env"].includes(flag)) {
    console.error(usage);
    process.exit(64);
  }
  if (flag === "--permissions" || flag === "--origins") options[flag.slice(2)] = value.split(",").map(entry => entry.trim()).filter(Boolean);
  else if (flag === "--env") options.env.push(value);
  else options[flag.slice(2)] = value;
}
if (!options.app || !options.data) {
  console.error(usage);
  process.exit(64);
}
if (!options.extension && (options.permissions.length || options.origins.length || options.fingerprint)) {
  console.error("gpui-kimchi-prepare: --permissions, --origins and --fingerprint need --extension");
  process.exit(64);
}

const app = realpathSync(resolve(options.app));
const data = resolve(options.data);
const executable = join(app, "Contents/MacOS/ardia");
const socket = join(data, "ArdiaControl.sock");
const session = join(data, "session.json");
const sleep = ms => new Promise(done => setTimeout(done, ms));
assert(existsSync(executable), `there is no app at ${app}`);
assert(Buffer.byteLength(data) <= 82, "the data folder's path is too long for the control socket");
const extension = options.extension && realpathSync(resolve(options.extension));

const processes = () => execFileSync("ps", ["-axo", "pid=,command="], { encoding: "utf8" }).split("\n").flatMap(line => {
  const [pid, ...command] = line.trim().split(" ");
  const text = command.join(" ");
  return text === executable || text.startsWith(`${executable} `) ? [Number(pid)] : [];
});
const until = async (name, test, timeout = 60_000) => {
  for (const end = Date.now() + timeout; Date.now() < end; await sleep(200)) {
    const answer = await test();
    if (answer) return answer;
  }
  throw new Error(`Timed out waiting for ${name}`);
};
let serial = 0;
const call = (method, params = {}, timeout = 100_000) => new Promise((done, fail) => {
  const id = ++serial;
  let received = "";
  const link = createConnection(socket);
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
const start = async () => {
  const environment = ["ARDIA_BACKGROUND=1", `ARDIA_DATA_DIR=${data}`, ...options.env];
  execFileSync("open", ["-g", "-n", ...environment.flatMap(entry => ["--env", entry]), app], { timeout: 60_000 });
  await until("the app", () => processes().length > 0);
};
const stop = async () => {
  for (const pid of processes()) process.kill(pid, "SIGTERM");
  await until("the app to quit", () => processes().length === 0, 30_000);
};
const changeSession = change => {
  const saved = JSON.parse(readFileSync(session, "utf8"));
  change(saved);
  writeFileSync(`${session}.prepare`, JSON.stringify(saved), { mode: 0o600 });
  renameSync(`${session}.prepare`, session);
};
const writeIfMissing = (name, value) => {
  const path = join(data, name);
  if (!existsSync(path)) writeFileSync(path, JSON.stringify(value), { mode: 0o600 });
};

assert.equal(processes().length, 0, "Ardia Kimchi is running; quit it first");
mkdirSync(data, { recursive: true, mode: 0o700 });

if (!existsSync(session)) {
  const now = Date.now();
  writeIfMissing("onboarding.json", { startedAt: now, completedAt: now, version: 1 });
  writeIfMissing("telemetry.json", { sharing: false, installId: null, decidedAt: now, askDoneAt: now });
  await start();
  try {
    await until("the first saved session", () => existsSync(session));
    await sleep(2000);
  } finally {
    await stop();
  }
  changeSession(saved => {
    saved.settings.websiteEngines = { ...saved.settings.websiteEngines, ...Object.fromEntries(WEBKIT_SITES.map(site => [site, "webkit"])) };
    saved.settings.cliControl = false;
  });
  console.log(`gpui-kimchi-prepare: new data folder; ${WEBKIT_SITES.join(", ")} open in WebKit`);
}

if (extension) {
  changeSession(saved => { saved.settings.cliControl = true; });
  try {
    await start();
    try {
      await until("the control socket", () => existsSync(socket) && call("windows", {}, 5000).catch(() => null));
      const inspected = await call("webkitExtensions.inspect", { path: extension });
      console.log(`gpui-kimchi-prepare: ${inspected.name} ${inspected.version}, fingerprint ${inspected.fingerprint}`);
      if (options.fingerprint) assert.equal(inspected.fingerprint, options.fingerprint, "the folder's fingerprint is not the expected one; nothing was loaded");
      const change = await call("webkitExtensions.load", {
        profile: "default", path: extension, fingerprint: inspected.fingerprint,
        permissions: options.permissions, origins: options.origins,
      });
      const { extensions } = await call("webkitExtensions.list", { profile: "default" });
      const row = extensions.find(entry => entry.id === change.row.id);
      assert(row?.enabled && row.loaded, "the extension did not stay loaded");
      assert.deepEqual([...row.grantedPermissions].sort(), [...options.permissions].sort(), "the granted APIs differ from the ones asked for");
      assert.deepEqual([...row.grantedOrigins].sort(), [...options.origins].sort(), "the granted websites differ from the ones asked for");
      console.log(`gpui-kimchi-prepare: loaded; APIs ${row.grantedPermissions.join(", ") || "none"}; websites ${row.grantedOrigins.join(", ") || "none"}`);
      for (const problem of row.errors) console.log(`gpui-kimchi-prepare: the extension reports: ${problem}`);
    } finally {
      await stop();
    }
  } finally {
    changeSession(saved => { saved.settings.cliControl = false; });
    console.log("gpui-kimchi-prepare: control is off again");
  }
}
