import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const release = join(root, "scripts/release.sh");
const bin = join(mkdtempSync(join(tmpdir(), "release-channel-")), "bin");
mkdirSync(bin, { recursive: true });
writeFileSync(join(bin, "node"), '#!/bin/sh\nprintf "preflight:"\nprintf " %s" "$@"\nprintf "\\n"\nexit 1\n');
chmodSync(join(bin, "node"), 0o755);

const run = (args, env = {}) => {
  const result = spawnSync("bash", [release, ...args], {
    encoding: "utf8",
    timeout: 60_000,
    env: { PATH: `${bin}:${process.env.PATH}`, HOME: process.env.HOME, TMPDIR: tmpdir(), ...env },
  });
  const preflight = result.stdout.split("\n").find((line) => line.startsWith("preflight:")) ?? "";
  return { ...result, preflight: preflight.split(" ").slice(1) };
};
const flag = (args, name) => args[args.indexOf(name) + 1];

test("a stable version builds the GPUI app: release.sh takes it on to the preflight instead of refusing it", () => {
  const stable = run(["0.2.51"]);
  assert.doesNotMatch(stable.stderr, /nightly only/);
  assert.equal(stable.preflight[0], join(root, "scripts/release/preflight.mjs"), stable.stdout + stable.stderr);
  assert.equal(stable.preflight[1], "0.2.51");
  assert.equal(flag(stable.preflight, "--mode"), "release");
  assert.match(flag(stable.preflight, "--feed"), /\/releases\/latest\/download\/appcast\.xml$/);
  assert.ok(!stable.preflight.includes("--allow-no-feed"), "the Apple Silicon stable needs the published feed");
  assert.match(stable.stderr, /preflight stopped the release/);
});

test("a stable candidate and an Intel stable reach the preflight with their own mode and feed", () => {
  const candidate = run(["0.2.51", "--rc"]);
  assert.equal(flag(candidate.preflight, "--mode"), "candidate", candidate.stdout + candidate.stderr);
  const intel = run(["0.2.51"], { ARDIA_ARCH: "x86_64" });
  assert.equal(intel.preflight[1], "0.2.51", intel.stdout + intel.stderr);
  assert.match(flag(intel.preflight, "--feed"), /\/releases\/latest\/download\/appcast-x86_64\.xml$/);
  assert.ok(intel.preflight.includes("--allow-no-feed"));
});

test("a nightly takes the same path it always did", () => {
  const nightly = run(["0.2.52-nightly.1"]);
  assert.equal(nightly.preflight[1], "0.2.52-nightly.1", nightly.stdout + nightly.stderr);
  assert.equal(flag(nightly.preflight, "--mode"), "release");
  assert.match(flag(nightly.preflight, "--feed"), /\/releases\/latest\/download\/appcast\.xml$/);
});

test("a version that is neither channel still stops before anything runs", () => {
  const bad = run(["0.2"]);
  assert.notEqual(bad.status, 0);
  assert.deepEqual(bad.preflight, []);
  assert.match(bad.stderr, /neither a stable .* nor a nightly/);
});

test("the usage and the hand-off name both channels and the stable perf gate", () => {
  const text = readFileSync(release, "utf8");
  assert.doesNotMatch(text, /nightly only/);
  assert.match(text, /<major>\.<minor>\.<patch> is a stable/);
  assert.match(text, /\[ "\$channel" = stable \] && \[ "\$rc" = 0 \] && \[ "\$arch" = arm64 \] && echo "Stable: gate it with scripts\/benchmarks\/desktop\/stable-gate\.sh/);
});
