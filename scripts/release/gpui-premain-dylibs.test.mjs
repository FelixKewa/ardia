import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { PREMAIN_ALLOWED, executableOf, parseLoadCommands, premainVerdict } from "./gpui-premain-dylibs.mjs";

const script = join(dirname(fileURLToPath(import.meta.url)), "gpui-premain-dylibs.mjs");

const command = (cmd, field, value) => `Load command 9\n          cmd ${cmd}\n      cmdsize 104\n         ${field} ${value} (offset 24)\n`;
const load = (cmd, name) => command(cmd, "name", name);
const CHROMIUM = "@executable_path/../Frameworks/Chromium Framework.framework/Versions/158.0.8127.107/Chromium Framework";
const SYSTEM = [
  command("LC_LOAD_DYLINKER", "name", "/usr/lib/dyld"),
  load("LC_LOAD_DYLIB", "/System/Library/Frameworks/AppKit.framework/Versions/C/AppKit"),
  load("LC_LOAD_DYLIB", "/usr/lib/libSystem.B.dylib"),
  load("LC_LOAD_DYLIB", "@rpath/libswift_Concurrency.dylib"),
  command("LC_RPATH", "path", "/usr/lib/swift"),
].join("");

test("main today, with #6517's weak Chromium Framework, passes", () => {
  const verdict = premainVerdict(parseLoadCommands(SYSTEM + load("LC_LOAD_WEAK_DYLIB", CHROMIUM)));
  assert.deepEqual(verdict.unexpected, []);
  assert.deepEqual(verdict.unused, []);
});

test("main after #8221 drops the weak load passes and notes the entry to remove", () => {
  const verdict = premainVerdict(parseLoadCommands(SYSTEM));
  assert.deepEqual(verdict.unexpected, []);
  assert.deepEqual(verdict.unused, ["chromium-framework-weak"]);
});

test("a framework from the bundle loaded before main() fails, weak or not, unless it is the allowed weak load", () => {
  const strong = premainVerdict(parseLoadCommands(SYSTEM + load("LC_LOAD_DYLIB", CHROMIUM)));
  assert.deepEqual(strong.unexpected, [{ command: "LC_LOAD_DYLIB", name: CHROMIUM }]);
  const sparkle = "@executable_path/../Frameworks/Sparkle.framework/Versions/B/Sparkle";
  for (const cmd of ["LC_LOAD_DYLIB", "LC_LOAD_WEAK_DYLIB", "LC_REEXPORT_DYLIB", "LC_LOAD_UPWARD_DYLIB", "LC_LAZY_LOAD_DYLIB"]) {
    assert.deepEqual(premainVerdict(parseLoadCommands(SYSTEM + load(cmd, sparkle))).unexpected, [{ command: cmd, name: sparkle }], cmd);
  }
  assert.deepEqual(premainVerdict(parseLoadCommands(SYSTEM + load("LC_LOAD_DYLIB", "/opt/homebrew/lib/libfoo.dylib"))).unexpected.length, 1);
});

test("the Swift runtime through @rpath is the OS's while the first rpath dyld tries is in the OS", () => {
  const swift = load("LC_LOAD_DYLIB", "@rpath/libswift_Concurrency.dylib");
  const bundleRpath = command("LC_RPATH", "path", "@executable_path/../Frameworks");
  const afterWeakLoadDropped = premainVerdict(parseLoadCommands(SYSTEM + bundleRpath));
  assert.deepEqual(afterWeakLoadDropped.unexpected, []);
  assert.deepEqual(afterWeakLoadDropped.unused, ["chromium-framework-weak"]);
  const bundleFirst = premainVerdict(parseLoadCommands(swift + bundleRpath + command("LC_RPATH", "path", "/usr/lib/swift")));
  assert.deepEqual(bundleFirst.unexpected, [{ command: "LC_LOAD_DYLIB", name: "@rpath/libswift_Concurrency.dylib" }]);
  assert.deepEqual(premainVerdict(parseLoadCommands(swift)).unexpected.length, 1);
});

test("a Swift runtime linked below 10.14.4 names @rpath/libswiftCore and fails, though /usr/lib/swift is the first rpath (#8687)", () => {
  const intel = `${SYSTEM}${load("LC_LOAD_DYLIB", "@rpath/libswiftCore.dylib")}${load("LC_LOAD_WEAK_DYLIB", "@rpath/libswiftDarwin.dylib")}`;
  assert.deepEqual(premainVerdict(parseLoadCommands(intel)).unexpected, [
    { command: "LC_LOAD_DYLIB", name: "@rpath/libswiftCore.dylib" },
    { command: "LC_LOAD_WEAK_DYLIB", name: "@rpath/libswiftDarwin.dylib" },
  ]);
  const linkedForTheBundle = `${SYSTEM}${load("LC_LOAD_DYLIB", "/usr/lib/swift/libswiftCore.dylib")}${load("LC_LOAD_WEAK_DYLIB", "/usr/lib/swift/libswiftDarwin.dylib")}`;
  assert.deepEqual(premainVerdict(parseLoadCommands(linkedForTheBundle)).unexpected, []);
});

test("each architecture of a universal binary is read, and a load named twice counts once", () => {
  const verdict = premainVerdict(parseLoadCommands(`${SYSTEM}Ardia (architecture x86_64):\n${SYSTEM}${load("LC_LOAD_DYLIB", "@rpath/libextra.dylib")}`));
  assert.deepEqual(verdict.unexpected, [{ command: "LC_LOAD_DYLIB", name: "@rpath/libextra.dylib", arch: "x86_64" }]);
  assert.equal(verdict.loads, 4);
});

test("each architecture is judged by its own rpath order, so a slice that finds a bundled Swift runtime first fails", () => {
  const swift = load("LC_LOAD_DYLIB", "@rpath/libswift_Concurrency.dylib");
  const osRpath = command("LC_RPATH", "path", "/usr/lib/swift");
  const bundleRpath = command("LC_RPATH", "path", "@executable_path/../Frameworks");
  const slice = (arch, body) => `/Applications/Ardia.app/Contents/MacOS/Ardia (architecture ${arch}):\n${body}`;
  const mixed = premainVerdict(parseLoadCommands(slice("arm64", swift + osRpath + bundleRpath) + slice("x86_64", swift + bundleRpath + osRpath)));
  assert.deepEqual(mixed.unexpected, [{ command: "LC_LOAD_DYLIB", name: "@rpath/libswift_Concurrency.dylib", arch: "x86_64" }]);
  const both = premainVerdict(parseLoadCommands(slice("arm64", swift + osRpath + bundleRpath) + slice("x86_64", swift + osRpath + bundleRpath)));
  assert.deepEqual(both.unexpected, []);
  assert.equal(both.loads, 1);
});

test("every allowed entry says why", () => {
  for (const entry of PREMAIN_ALLOWED) assert.ok(entry.why.length > 20, entry.id);
});

test("an app bundle resolves to the executable its Info.plist names", () => {
  const dir = mkdtempSync(join(realpathSync(tmpdir()), "premain-dylibs-"));
  try {
    const app = join(dir, "Ardia.app");
    mkdirSync(join(app, "Contents", "MacOS"), { recursive: true });
    writeFileSync(join(app, "Contents", "Info.plist"), "<plist><dict>\n  <key>CFBundleExecutable</key>\n  <string>ardia</string>\n</dict></plist>");
    assert.equal(executableOf(app), join(app, "Contents", "MacOS", "ardia"));
    assert.equal(executableOf(join(app, "Contents", "Info.plist")), join(app, "Contents", "Info.plist"));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("usage and a missing path exit 64", () => {
  assert.equal(spawnSync(process.execPath, [script], { encoding: "utf8" }).status, 64);
  assert.equal(spawnSync(process.execPath, [script, "/no/such/Ardia.app"], { encoding: "utf8" }).status, 64);
});

const canLink = process.platform === "darwin" && spawnSync("clang", ["--version"]).status === 0 && spawnSync("otool", ["-h", "/bin/ls"]).status === 0;

test("a real executable linked against a library outside the OS fails, and one without it passes", { skip: !canLink && "needs clang and otool on macOS" }, () => {
  const dir = mkdtempSync(join(realpathSync(tmpdir()), "premain-dylibs-"));
  try {
    writeFileSync(join(dir, "lib.c"), "int big(void) { return 7; }\n");
    writeFileSync(join(dir, "main.c"), "int big(void);\nint main(void) { return big() == 7 ? 0 : 1; }\n");
    writeFileSync(join(dir, "plain.c"), "int main(void) { return 0; }\n");
    const cc = (...args) => assert.equal(spawnSync("clang", args, { cwd: dir, encoding: "utf8" }).status, 0, args.join(" "));
    cc("-dynamiclib", "lib.c", "-install_name", "@executable_path/../Frameworks/libbig.dylib", "-o", "libbig.dylib");
    cc("main.c", "libbig.dylib", "-o", "linked");
    cc("plain.c", "-o", "plain");
    const linked = spawnSync(process.execPath, [script, join(dir, "linked")], { encoding: "utf8" });
    assert.equal(linked.status, 1, linked.stdout + linked.stderr);
    assert.match(linked.stderr, /LC_LOAD_DYLIB @executable_path\/\.\.\/Frameworks\/libbig\.dylib/);
    const plain = spawnSync(process.execPath, [script, join(dir, "plain")], { encoding: "utf8" });
    assert.equal(plain.status, 0, plain.stdout + plain.stderr);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
