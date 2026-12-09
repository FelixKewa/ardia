#!/usr/bin/env node
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, realpathSync } from "node:fs";
import { userInfo } from "node:os";
import { basename, join } from "node:path";
import { checks, executableOf, plistValue, releaseIdentity, run, scratchRoot, usage } from "./gpui-smoke-lib.mjs";

const { apps: [candidate], release } = usage(`Usage: node scripts/personal/gpui-launch-smoke.mjs <Ardia.app> [--release]

Runs an unmodified copy of a signed personal GPUI build only as far as its launch decision (ARDIA_PREWARM=1), so no
data folder, keychain, window or network is touched. Proves that --data-dir and ARDIA_DATA_DIR give the same decision
for a scratch folder, the installed folder, a folder inside it and the one around it, that the flag wins when both are
set, that a relative folder resolves against the working directory in both forms, that a HOME other than the
account's, or none, is refused, and that a copy whose certificate pin changed is refused.`, 1);

const report = checks();
const scratch = scratchRoot("launch");
const root = scratch.dir;
const accountHome = realpathSync(userInfo().homedir);
const support = join(accountHome, "Library/Application Support");
const installed = join(support, "com.ardia.browser");
const REFUSED = 78;

const decide = (app, { args = [], env = {}, home = accountHome, cwd = root } = {}) => {
  const environment = { PATH: "/usr/bin:/bin", ARDIA_PREWARM: "1", ...(home === null ? {} : { HOME: home }), ...env };
  const done = spawnSync(executableOf(app), args, { env: environment, cwd, encoding: "utf8", timeout: 60_000 });
  if (done.error || done.status === null) throw new Error(`the copy did not finish: ${done.error?.message ?? done.signal}`);
  return { status: done.status, stderr: done.stderr.trim() };
};
const both = (app, folder, extra = {}) => ({
  flag: decide(app, { ...extra, args: ["--data-dir", folder] }),
  variable: decide(app, { ...extra, env: { ...extra.env, ARDIA_DATA_DIR: folder } }),
});

try {
  const copy = join(root, "candidate", "Ardia.app");
  const tampered = join(root, "tampered", "Ardia.app");
  for (const [source, destination] of [[candidate, copy], [candidate, tampered]]) {
    mkdirSync(join(destination, ".."), { recursive: true });
    run("ditto", [source, destination]);
  }
  const folder = join(root, "d");
  mkdirSync(folder, { mode: 0o700 });
  await report.sequence([
    ["the build is a signed personal GPUI build", () => {
      if (release) return releaseIdentity(copy, "gpui");
      assert.equal(plistValue(copy, "ACPersonalBuild"), "true", "this proof needs a personal build");
      assert.match(plistValue(copy, "ACPersonalSigningCertificateSHA256") ?? "", /^[0-9a-f]{64}$/);
      run("codesign", ["--verify", "--deep", "--strict", copy]);
    }],
    ["a launch with no data folder is authorised as the installed copy", () => {
      const decision = decide(copy);
      assert.deepEqual(decision, { status: 0, stderr: "" });
    }],
    ["--data-dir and ARDIA_DATA_DIR authorise a scratch folder alike", () => {
      const { flag, variable } = both(copy, folder);
      assert.deepEqual(flag, { status: 0, stderr: "" });
      assert.deepEqual(variable, flag);
    }],
    ["both refuse the installed folder, a folder inside it and the folder around it alike", () => {
      for (const unsafe of [installed, join(installed, "scratch"), support]) {
        const { flag, variable } = both(copy, unsafe);
        assert.equal(flag.status, REFUSED, `--data-dir ${unsafe}: ${flag.stderr}`);
        assert.match(flag.stderr, /refused to open/);
        assert.deepEqual(variable, flag, unsafe);
      }
    }],
    ["the flag wins when both name a folder", () => {
      assert.equal(decide(copy, { args: ["--data-dir", folder], env: { ARDIA_DATA_DIR: installed } }).status, 0);
      assert.equal(decide(copy, { args: ["--data-dir", installed], env: { ARDIA_DATA_DIR: folder } }).status, REFUSED);
    }],
    ["a relative folder resolves against the working directory in both forms", () => {
      const { flag, variable } = both(copy, "d", { cwd: root });
      assert.deepEqual(flag, { status: 0, stderr: "" });
      assert.deepEqual(variable, flag);
      const inside = both(copy, join(basename(installed), "scratch"), { cwd: support });
      assert.equal(inside.flag.status, REFUSED);
      assert.deepEqual(inside.variable, inside.flag);
    }],
    ["a HOME other than the account's home is refused, with or without a data folder", () => {
      const elsewhere = join(root, "elsewhere");
      mkdirSync(join(elsewhere, "Library/Application Support"), { recursive: true });
      for (const extra of [{}, { args: ["--data-dir", folder] }, { env: { ARDIA_DATA_DIR: folder } }]) {
        const refused = decide(copy, { ...extra, home: elsewhere });
        assert.equal(refused.status, REFUSED, JSON.stringify(extra));
        assert.match(refused.stderr, /refused to open/);
      }
    }],
    ["an unset HOME is refused", () => {
      const refused = decide(copy, { home: null, args: ["--data-dir", folder] });
      assert.equal(refused.status, REFUSED);
      assert.match(refused.stderr, /refused to open/);
    }],
    ["the account's own home is accepted again, so the refusals above come from the check", () => {
      assert.equal(decide(copy, { args: ["--data-dir", folder] }).status, 0);
    }],
    ["a copy whose certificate pin was changed is refused", () => {
      run("plutil", ["-replace", "ACPersonalSigningCertificateSHA256", "-string", "0".repeat(64), join(tampered, "Contents/Info.plist")]);
      const refused = decide(tampered, { args: ["--data-dir", folder] });
      assert.equal(refused.status, REFUSED);
      assert.match(refused.stderr, /refused to open/);
    }],
  ]);
} catch (error) {
  report.fail("the proof ran to the end", error.stack ?? error);
}
if (report.passed) {
  scratch.remove();
  console.log("PASS all GPUI launch rule checks");
} else {
  console.log(`FAIL ${report.failures.length} check(s); test files kept for inspection: ${root}`);
  process.exitCode = 1;
}
