import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import test from "node:test";
import { attach, processInfo } from "./instance.mjs";

const posix = { skip: process.platform === "win32" && "the instance harness reads the process table with ps" };

const running = async (t) => {
  const dir = mkdtempSync(join(tmpdir(), "ardia-instance-alive-"));
  const child = spawn("/bin/sleep", ["60"], { stdio: "ignore" });
  const exited = new Promise((done) => child.once("exit", done));
  t.after(() => {
    child.kill("SIGKILL");
    rmSync(dir, { recursive: true, force: true });
  });
  await new Promise((done) => child.once("spawn", done));
  const record = { pid: child.pid, started: processInfo(child.pid).started, binary: "/bin/sleep", data: dir };
  writeFileSync(join(dir, "instance.json"), JSON.stringify(record));
  const instance = attach(dir);
  const stop = async () => {
    child.kill("SIGKILL");
    await exited;
  };
  return { dir, instance, stop };
};

const withProcessLookup = (dir, script, check) => {
  const fake = join(dir, "ps");
  writeFileSync(fake, `#!/bin/sh\n${script}\n`);
  chmodSync(fake, 0o755);
  const path = process.env.PATH;
  process.env.PATH = `${dir}${delimiter}${path}`;
  try {
    return check();
  } finally {
    process.env.PATH = path;
  }
};

test("a process lookup that fails is not reported as the app exiting", posix, async (t) => {
  const { dir, instance } = await running(t);
  for (const script of ["kill -9 $$", "echo 'cannot read the process table' >&2; exit 1", "exit 71"]) {
    withProcessLookup(dir, script, () => {
      assert.equal(instance.alive, true, script);
      assert.equal(instance.stillOwned(), false, `${script}: an unconfirmed process must not be signalled`);
    });
  }
});

test("an app that is gone, or a pid now running something else, is reported as exited", posix, async (t) => {
  const { dir, instance, stop } = await running(t);
  assert.equal(instance.alive, true);
  withProcessLookup(dir, "echo 'Sun Nov 29 21:00:00 2026 /usr/bin/other'", () => assert.equal(instance.alive, false));
  withProcessLookup(dir, "exit 1", () => assert.equal(instance.alive, false));
  await stop();
  assert.equal(instance.alive, false);
});
