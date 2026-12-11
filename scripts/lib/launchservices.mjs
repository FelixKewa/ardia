import { spawnSync } from "node:child_process";
import { existsSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

const SYSTEM_LSREGISTER = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

export const lsregisterTool = () => process.env.ARDIA_LSREGISTER || SYSTEM_LSREGISTER;
export const installedApp = () => process.env.ARDIA_INSTALLED_APP || "/Applications/Ardia.app";

const realOrResolved = (path) => {
  try {
    return realpathSync(path);
  } catch {
    return resolve(path);
  }
};

const inside = (path, folder) => path.toLowerCase().startsWith(`${folder.toLowerCase().replace(/\/+$/, "")}/`);

export function installedCopy(app, installed = installedApp(), home = process.env.ARDIA_LS_HOME || homedir()) {
  const real = realOrResolved(app);
  if (real === realOrResolved(installed)) return true;
  const folders = ["/Applications", join(home, "Applications")].flatMap((folder) => [folder, realOrResolved(folder)]);
  return folders.some((folder) => inside(real, folder));
}

export function forgetApps(apps, { tool = lsregisterTool(), installed = installedApp(), home, run = spawnSync, timeout = 15_000 } = {}) {
  if (!existsSync(tool)) return [];
  const forgotten = [];
  for (const app of apps) {
    if (!app || installedCopy(app, installed, home)) continue;
    run(tool, ["-u", app], { stdio: "ignore", timeout });
    forgotten.push(app);
  }
  if (existsSync(installed)) run(tool, ["-f", installed], { stdio: "ignore", timeout });
  return forgotten;
}
