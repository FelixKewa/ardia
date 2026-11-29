import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { runSwiftTests } from "./swift-testing.mjs";

export const runAgainstWebKit = (t, name) => {
  const home = mkdtempSync(join(tmpdir(), `ardia-${name}-home-`));
  try {
    runSwiftTests(t, name,
      ["../ios/WebKitExtensionPackage.swift", "../ios/WebKitExtensionHost.swift", "../ios/WebKitExtensionDelegate.swift", "../ios/WebKitExtensionTabs.swift", "../ios/WebKitExtensionKeepAlive.swift", "./webkit-extension-host-stubs.swift", `./${name}.test.swift`],
      { env: { HOME: home, CFFIXED_USER_HOME: home } });
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
};
