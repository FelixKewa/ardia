import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import test from "node:test";
import { attach, processInfo } from "./instance.mjs";

const running = async (t) => {
  const dir = mkdtempSync(join(tmpdir(), "ardia-instance-failure-"));
  const child = spawn("/bin/sleep", ["60"], { stdio: "ignore" });
  const exited = new Promise((done) => child.once("exit", done));
  t.after(() => {
    child.kill("SIGKILL");
    rmSync(dir, { recursive: true, force: true });
  });
  await new Promise((done) => child.once("spawn", done));
  const log = join(dir, "app.out.log");
  writeFileSync(log, "engine started\nlast line before the failure\n");
  const record = { pid: child.pid, started: processInfo(child.pid).started, binary: "/bin/sleep", data: dir, log, launchedAt: Date.now() - 1000 };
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

test("a process lookup that fails is not reported as the app exiting", async (t) => {
  const { dir, instance } = await running(t);
  for (const script of ["kill -9 $$", "echo 'cannot read the process table' >&2; exit 1", "exit 71"]) {
    withProcessLookup(dir, script, () => {
      assert.equal(instance.alive, true, script);
      assert.equal(instance.stillOwned(), false, `${script}: an unconfirmed process must not be signalled`);
    });
  }
});

test("an app that is gone, or a pid now running something else, is reported as exited", async (t) => {
  const { dir, instance, stop } = await running(t);
  assert.equal(instance.alive, true);
  withProcessLookup(dir, "echo 'Sun Nov 29 21:00:00 2026 /usr/bin/other'", () => assert.equal(instance.alive, false));
  withProcessLookup(dir, "exit 1", () => assert.equal(instance.alive, false));
  await stop();
  assert.equal(instance.alive, false);
});

const crash = (pid, symbol) => [
  JSON.stringify({ app_name: "Ardia" }),
  JSON.stringify({
    pid,
    exception: { type: "EXC_BAD_ACCESS", signal: "SIGSEGV" },
    faultingThread: 0,
    threads: [{ queue: "com.apple.main-thread", frames: [{ imageIndex: 0, symbol, symbolLocation: 12 }, { imageIndex: 0, imageOffset: 4096 }] }],
    usedImages: [{ name: "Ardia" }],
  }),
].join("\n");

test("the failure report gives the process state, the crashed thread of that process and the app log", async (t) => {
  const { dir, instance, stop } = await running(t);
  writeFileSync(join(dir, "Ardia-other.ips"), crash(instance.pid + 1, "anotherProcessFrame"));
  writeFileSync(join(dir, "Ardia-partial.ips"), "{\"app_name\":\"Ardia\"}\n{\"pid\":");
  const alive = await instance.failureReport({ crashReports: dir });
  assert.match(alive, /was still running/);
  assert.match(alive, /no crash report for this process/);
  assert.match(alive, /last line before the failure/);
  assert.doesNotMatch(alive, /anotherProcessFrame/);
  await stop();
  setTimeout(() => writeFileSync(join(dir, "Ardia-this.ips"), crash(instance.pid, "crashingFrame")), 400);
  const gone = await instance.failureReport({ crashReports: dir, wait: 5000 });
  assert.match(gone, /was gone/);
  assert.match(gone, /no such process/);
  assert.match(gone, /crash report Ardia-this\.ips/);
  assert.match(gone, /EXC_BAD_ACCESS/);
  assert.match(gone, /crashed thread 0 \(com\.apple\.main-thread\):\n  0 Ardia crashingFrame \+ 12\n  1 Ardia \+ 4096/);
});
