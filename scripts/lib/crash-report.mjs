import { readdirSync, readFileSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

const crashReportsFolder = () => join(homedir(), "Library/Logs/DiagnosticReports");

const stack = (frames = [], images = []) => frames.slice(0, 32).map((frame, index) =>
  `  ${index} ${images[frame.imageIndex]?.name ?? "?"} ${frame.symbol ? `${frame.symbol} + ${frame.symbolLocation ?? 0}` : `+ ${frame.imageOffset}`}`);

function describe(name, text) {
  const report = JSON.parse(text.slice(text.indexOf("\n") + 1));
  const thread = report.threads?.[report.faultingThread];
  const lines = [
    `crash report ${name}`,
    `exception: ${JSON.stringify(report.exception ?? null)}`,
    `termination: ${JSON.stringify(report.termination ?? null)}`,
    ...(report.asi ? [`messages: ${JSON.stringify(report.asi)}`] : []),
    ...(report.lastExceptionBacktrace ? ["exception backtrace:", ...stack(report.lastExceptionBacktrace, report.usedImages)] : []),
    `crashed thread ${report.faultingThread}${thread?.queue ? ` (${thread.queue})` : ""}:`,
    ...stack(thread?.frames, report.usedImages),
  ];
  return { pid: report.pid, text: lines.join("\n") };
}

export function crashReportFor(pid, since, folder = crashReportsFolder()) {
  let names;
  try {
    names = readdirSync(folder);
  } catch {
    return null;
  }
  for (const name of names.filter((entry) => entry.endsWith(".ips"))) {
    try {
      const file = join(folder, name);
      if (statSync(file).mtimeMs < since) continue;
      const report = describe(name, readFileSync(file, "utf8"));
      if (report.pid === pid) return report.text;
    } catch {}
  }
  return null;
}
