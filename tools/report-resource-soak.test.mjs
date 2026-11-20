import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdir, mkdtemp, writeFile, readFile, symlink, readdir, rm } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseSoakLog, renderReportSvg, writeReportFiles } from './report-resource-soak.mjs';

// Synthetic parser fixtures only. Real resource results come from the native soak.
function fixture() {
  return {
    schema_version: 1,
    scope: 'loopback transport, Opus packets, file snapshots, synthetic video packets; no WASAPI/GPU/GUI or WAN',
    config: { rounds: 2, peers: 3, settle_milliseconds: 750 },
    warmup_rounds: 2,
    samples: [0, 1, 2].map(round => ({ round, elapsed_milliseconds: round * 1000, handles: 100 + round,
      private_bytes: 1000000 + round * 100, working_set_bytes: 2000000, processor_milliseconds: round * 2000 })),
    final_handle_growth: 2, final_private_growth_bytes: 200,
    handle_growth_limit: 32, private_growth_limit_bytes: 67108864,
  };
}
function log(report = fixture(), outcome = 'test result: ok. 1 passed; 0 failed; 0 ignored;') {
  return 'unrelated private text must never be exported\nCAMPFIRE_SOAK ' + JSON.stringify(report) + '\n' + outcome + '\n';
}
test('incomplete, mixed and inconsistent runs cannot become successful reports', () => {
  assert.throws(() => parseSoakLog(log().replace(/test result:.*/, '')));
  assert.throws(() => parseSoakLog(log() + log()));
  assert.throws(() => parseSoakLog(log(fixture(), 'test result: ok. 2 passed; 0 failed;')));
  for (const mutate of [
    report => report.samples.pop(),
    report => { report.samples[1].elapsed_milliseconds = 0; },
    report => { report.samples[2].processor_milliseconds = 1; },
    report => { report.final_handle_growth = 0; },
    report => { report.private_growth_limit_bytes *= 2; },
    report => { report.scope = 'real GPU and WAN'; },
  ]) {
    const report = fixture(); mutate(report);
    assert.throws(() => parseSoakLog(log(report)));
  }
});
test('a completed failed run retains measurements without claiming success', () => {
  const report = fixture();
  report.samples[2].handles = 200;
  report.final_handle_growth = 100;
  const parsed = parseSoakLog(log(report, 'test result: FAILED. 0 passed; 1 failed;'));
  assert.equal(parsed.passed, false);
  assert.equal(parsed.samples.length, 3);
  assert.match(renderReportSvg(parsed), /ТРЕБУЕТСЯ РАССЛЕДОВАНИЕ/);
});
test('export includes only supported metrics and labels CPU above one core accurately', () => {
  const report = fixture();
  report.private_token = 'SECRET';
  report.samples[0].private_message = 'SECRET';
  const parsed = parseSoakLog(log(report));
  assert.equal(parsed.passed, true);
  assert.doesNotMatch(JSON.stringify(parsed), /SECRET|private_token|private_message/);
  const chart = renderReportSvg(parsed);
  assert.match(chart, /200/);
  assert.match(chart, /может превышать 100%/);
  assert.match(chart, /WASAPI, GPU, GUI и WAN требуют отдельных сценариев/);
  assert.doesNotMatch(chart, /NaN|Infinity|SECRET/);
  assert.doesNotMatch(chart.slice(chart.indexOf("Средняя занятость CPU за цикл")), />-\d/);
});
const projectRoot = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
async function withDirectory(action) {
  const parent = path.join(projectRoot, 'target', 'resource-report-tests');
  await mkdir(parent, { recursive: true });
  const root = await mkdtemp(path.join(parent, 'case-'));
  assert.ok(root.startsWith(parent + path.sep));
  try { await action(root); }
  finally { await rm(root, { recursive: true, force: true }); }
}
test('artifacts stay inside the source profile and exclude unrelated log content', async () => withDirectory(async root => {
  const profile = path.join(root, 'DataCampfire');
  await mkdir(profile);
  const input = path.join(profile, 'stdout.log');
  await writeFile(input, log());
  const result = await writeReportFiles(input);
  assert.equal(result.passed, true);
  assert.equal(result.files.length, 3);
  for (const output of result.files) {
    assert.ok(output.startsWith(profile + path.sep));
    assert.doesNotMatch(await readFile(output, 'utf8'), /unrelated private text/);
  }
  assert.match(await readFile(result.files[1], 'utf8'), /source_log_sha256/);
  const outside = path.join(root, 'outside.log');
  await writeFile(outside, log());
  await assert.rejects(writeReportFiles(outside), /DataCampfire/);
}));
test('a Settings junction is rejected before any directories are created outside the profile', async () => withDirectory(async root => {
  const profile = path.join(root, 'DataCampfire');
  const outside = path.join(root, 'outside');
  await mkdir(profile); await mkdir(outside);
  await writeFile(path.join(profile, 'stdout.log'), log());
  await symlink(outside, path.join(profile, 'Settings'), process.platform === 'win32' ? 'junction' : 'dir');
  await assert.rejects(writeReportFiles(path.join(profile, 'stdout.log')), /ссылкой/);
  assert.deepEqual(await readdir(outside), []);
}));