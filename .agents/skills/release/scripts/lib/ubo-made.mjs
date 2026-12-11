export const UBO_WANT = { filters: "||carryover-ads.example^\n##.carryover-banner", filtersOn: true, advancedUser: true, trusted: ["carryover.example"] };

export const WRITE_UBO = `await send({ what: "writeUserFilters", content: ${JSON.stringify(UBO_WANT.filters)}, enabled: true, trusted: false });
  await send({ what: "userSettings", name: "advancedUserEnabled", value: true });
  const w = await send({ what: "getWhitelist" });
  await send({ what: "setWhitelist", whitelist: w.whitelist.filter((h) => h !== "carryover.example").concat("carryover.example").join("\\n") }); return 1;`;

export const READY_UBO = `return (await send({ what: "readyToFilter" })) === true;`;

export const READ_UBO = `const f = await send({ what: "readUserFilters" }); const u = await send({ what: "userSettings" }); const w = await send({ what: "getWhitelist" });
  return { filters: f && f.content, filtersOn: f && f.enabled, advancedUser: u && u.advancedUserEnabled, trusted: w && w.whitelist.filter((h) => /carryover/.test(h)) };`;

const wait = ms => new Promise(done => setTimeout(done, ms));
const tenths = (since, now) => Math.round((now() - since) / 100) / 10;
export const sameAsWanted = value => JSON.stringify(value) === JSON.stringify(UBO_WANT);

export async function uboWhenReady(inUbo, { limitMs = 120_000, pause = 2000, sleep = wait, now = Date.now } = {}) {
  const started = now();
  let tries = 0;
  let answer;
  while (now() - started < limitMs) {
    tries++;
    answer = await inUbo(READY_UBO);
    if (answer === true) return { tries, seconds: tenths(started, now) };
    await sleep(pause);
  }
  return { tries, seconds: tenths(started, now), notReady: JSON.stringify(answer) };
}

export async function makeUbo(inUbo, { limitMs = 120_000, pause = 2000, sleep = wait, now = Date.now } = {}) {
  const started = now();
  const ready = await uboWhenReady(inUbo, { limitMs, pause, sleep, now });
  let attempts = 0;
  let written;
  let readBack;
  while (now() - started < limitMs) {
    attempts++;
    written = await inUbo(WRITE_UBO);
    readBack = await inUbo(READ_UBO);
    if (sameAsWanted(readBack)) break;
    await sleep(pause);
  }
  return { ready, attempts, seconds: tenths(started, now), written, readBack, matches: sameAsWanted(readBack) };
}

export function readiness(ready) {
  return `ready after ${ready.tries} ${ready.tries === 1 ? "try" : "tries"} in ${ready.seconds} s${ready.notReady ? ` (never answered true: ${ready.notReady})` : ""}`;
}

export function describeMade(made) {
  return `uBO made: ${readiness(made.ready)}; written ${made.attempts} time${made.attempts === 1 ? "" : "s"} in ${made.seconds} s; read back ${made.matches ? "as made" : JSON.stringify(made.readBack)}`;
}
