import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdir, mkdtemp, writeFile, readFile, rm } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseLoadProfile, renderLoadProfileSvg, writeLoadProfile } from './report-load-profile.mjs';

// Synthetic parser fixtures, not performance results.
function fixture() {
  return {
    schema_version: 1, debug_assertions: false, peers: 11, sample_interval_milliseconds: 250,
    scope: 'whole-process loopback mesh, chat, Opus packets, file snapshots, synthetic video packets, creator departure; no devices or WAN',
    traffic_scope: 'sum of Iroh room-service endpoint IPv4/IPv6 UDP payload counters, including file connections and handshake traffic; headers excluded; sent and received are separate',
    scenario_completed: true, counters_valid: true,
    samples: [0, 1, 2].map(round => ({ round, elapsed_milliseconds: round * 250, handles: 100,
      private_bytes: 104857600, working_set_bytes: 52428800, processor_milliseconds: round * 1000,
      threads: 2 + round * 22, registered_endpoints: round === 0 ? 0 : 11,
      sent_udp_bytes: round * 2097152, received_udp_bytes: round * 2097152, relay_bytes: 0 })),
    phases: ['setup', 'mesh_ready', 'chat_ready', 'voice_ready', 'files_ready', 'media_ready', 'creator_left', 'closed']
      .map((phase, elapsed_milliseconds) => ({ phase, elapsed_milliseconds })),
  };
}
function log(report = fixture(), outcome = 'test result: ok. 1 passed; 0 failed;') {
  return 'CAMPFIRE_LOAD_PROFILE ' + JSON.stringify(report) + '\n' + outcome + '\n';
}
test('partial, mixed, rewound and inconsistent profiles cannot pass', () => {
  assert.throws(() => parseLoadProfile(log().replace(/test result:.*/, '')));
  assert.throws(() => parseLoadProfile(log() + log()));
  for (const mutate of [
    report => { report.peers = 10; },
    report => { report.samples[2].elapsed_milliseconds = 250; },
    report => { report.samples[2].sent_udp_bytes = 1; },
    report => { report.phases[3].phase = 'secret-address'; },
    report => { report.phases.pop(); },
    report => { report.samples[2].relay_bytes = 500; },
  ]) {
    const report = fixture(); mutate(report);
    assert.throws(() => parseLoadProfile(log(report)));
  }
});
test('failed completed framework output remains a failed diagnostic report', () => {
  const report = fixture();
  report.scenario_completed = false;
  report.counters_valid = false;
  report.phases = report.phases.slice(0, 3);
  for (const sample of report.samples) {
    sample.sent_udp_bytes = sample.round * 500;
    sample.received_udp_bytes = sample.round * 500;
  }
  const parsed = parseLoadProfile(log(report, 'test result: FAILED. 0 passed; 1 failed;'));
  assert.equal(parsed.passed, false);
  assert.match(renderLoadProfileSvg(parsed), /ТРЕБУЕТСЯ РАССЛЕДОВАНИЕ/);
});
test('graphs use measured intervals and export no identities or unknown log fields', () => {
  const report = fixture();
  report.private_token = 'PRIVATE'; report.samples[0].address = 'PRIVATE';
  const parsed = parseLoadProfile(log(report));
  assert.equal(parsed.passed, true);
  assert.doesNotMatch(JSON.stringify(parsed), /PRIVATE|private_token|address/);
  const chart = renderLoadProfileSvg(parsed);
  assert.match(chart, /Время от начала, с/);
  assert.match(chart, /МиБ\/с/);
  assert.match(chart, /может превышать 100%/);
  assert.doesNotMatch(chart, /прогрева|NaN|Infinity|PRIVATE/);
});
test('load artifacts use the shared DataCampfire boundary and a separate mesh namespace', async () => {
  const project = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
  const parent = path.join(project, 'target', 'load-report-tests');
  await mkdir(parent, { recursive: true });
  const root = await mkdtemp(path.join(parent, 'case-'));
  assert.ok(root.startsWith(parent + path.sep));
  try {
    const profile = path.join(root, 'DataCampfire'); await mkdir(profile);
    const input = path.join(profile, 'stdout.log'); await writeFile(input, log());
    const result = await writeLoadProfile(input);
    assert.equal(result.passed, true);
    assert.equal(result.files.length, 3);
    for (const output of result.files) {
      assert.ok(output.startsWith(profile + path.sep));
      assert.match(path.basename(output), /^mesh-[a-f0-9]{16}\./);
    }
    assert.match(await readFile(result.files[1], 'utf8'), /source_log_sha256/);
    assert.match(await readFile(result.files[2], 'utf8'), /sent_udp_bytes,received_udp_bytes/);
  } finally { await rm(root, { recursive: true, force: true }); }
});