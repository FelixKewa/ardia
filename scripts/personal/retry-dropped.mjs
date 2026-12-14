import { existsSync, realpathSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { api } from './pipeline.mjs';

export const nightlyPath = '.github/workflows/personal-nightly.yml';
export const maxAttempts = 40;
const droppedNote = 'not acquired by Runner';
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));

export async function settledRun(run, { call = api, wait = pause, tries = 60 } = {}) {
  for (let attempt = 1; ; attempt += 1) {
    const found = await call(`actions/runs/${run}`);
    if (found.status === 'completed' || attempt >= tries) return found;
    await wait(10_000);
  }
}

export async function droppedForRunners(job, { call = api, wait = pause, noteTries = 6 } = {}) {
  for (let attempt = 1; attempt <= noteTries; attempt += 1) {
    const notes = await call(`check-runs/${job.id}/annotations`);
    if (notes.some(note => String(note.message ?? '').includes(droppedNote))) return true;
    if (attempt < noteTries) await wait(20_000);
  }
  return false;
}

export async function retryDropped(run, options = {}) {
  const { call = api, log = console.log, attempt } = options;
  if (!/^[1-9][0-9]{5,14}$/.test(String(run))) throw new Error(`${JSON.stringify(String(run))} is not a workflow run id.`);
  if (attempt !== undefined && !/^[1-9][0-9]{0,3}$/.test(String(attempt))) throw new Error(`${JSON.stringify(String(attempt))} is not a run attempt.`);
  if (attempt !== undefined) {
    const current = await call(`actions/runs/${run}`);
    if (current.run_attempt > Number(attempt)) {
      log(`Run ${run} is already on attempt ${current.run_attempt}, so attempt ${attempt} needs no retry.`);
      return 'nothing';
    }
  }
  const found = await settledRun(run, options);
  if (found.path !== nightlyPath || found.head_branch !== 'main') throw new Error(`Run ${run} is ${found.path} on ${found.head_branch}, not the personal nightly on main.`);
  if (found.status !== 'completed') {
    log(`::error title=Nightly still running::Run ${run} attempt ${found.run_attempt} is still ${found.status} after 10 minutes, so it was not retried.`);
    return 'unsettled';
  }
  if (found.conclusion !== 'failure') {
    log(`Run ${run} attempt ${found.run_attempt} ended ${found.conclusion}; nothing to retry.`);
    return 'nothing';
  }
  const { jobs } = await call(`actions/runs/${run}/attempts/${found.run_attempt}/jobs?per_page=100`);
  const failed = jobs.filter(job => ['failure', 'cancelled', 'timed_out'].includes(job.conclusion));
  if (!failed.length) {
    log(`Run ${run} attempt ${found.run_attempt} failed with no failed job; nothing to retry.`);
    return 'nothing';
  }
  for (const job of failed) {
    if (!(await droppedForRunners(job, options))) {
      log(`::warning title=Real nightly failure::${job.name} in run ${run} attempt ${found.run_attempt} ${job.conclusion} for a reason other than a missing runner, so it is left for a person.`);
      return 'real';
    }
  }
  if (found.run_attempt >= maxAttempts) {
    log(`::error title=Nightly gave up on runners::GitHub dropped ${failed.map(job => job.name).join(', ')} in run ${run} for lack of runners ${found.run_attempt} times; no more retries.`);
    return 'exhausted';
  }
  await call(`actions/runs/${run}/rerun-failed-jobs`, 'POST');
  log(`::notice title=Nightly retried::GitHub dropped ${failed.map(job => job.name).join(', ')} in run ${run} attempt ${found.run_attempt} for lack of runners; attempt ${found.run_attempt + 1} is queued.`);
  return 'retried';
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  try {
    const outcome = await retryDropped(process.argv[2], process.argv[3] === undefined ? {} : { attempt: process.argv[3] });
    if (outcome === 'unsettled' || outcome === 'exhausted') process.exitCode = 1;
  } catch (error) {
    console.log(`::error title=Retry refused::${String(error.message).replace(/[\r\n]+/g, ' ')}`);
    process.exitCode = 1;
  }
}
