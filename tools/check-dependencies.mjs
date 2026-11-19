// Check the exact registry package versions in Cargo.lock against OSV.
// Only public package names/versions leave this machine. No credentials are used.
import { readFile, mkdir, writeFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';

const projectDirectory = new URL('../', import.meta.url);
const lockfile = await readFile(new URL('Cargo.lock', projectDirectory), 'utf8');
const packages = lockfile.split(/^\[\[package\]\]$/m).slice(1).flatMap(block => {
  const name = block.match(/^name = "([^"]+)"$/m)?.[1];
  const version = block.match(/^version = "([^"]+)"$/m)?.[1];
  const source = block.match(/^source = "([^"]+)"$/m)?.[1];
  return source === 'registry+https://github.com/rust-lang/crates.io-index' && name && version
    ? [{ name, version }]
    : [];
});
if (packages.length === 0) throw new Error('Cargo.lock contains no recognized registry packages');

const findings = [];
for (let batchStart = 0; batchStart < packages.length; batchStart += 100) {
  const batch = packages.slice(batchStart, batchStart + 100);
  const response = await fetch('https://api.osv.dev/v1/querybatch', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ queries: batch.map(dependency => ({
      package: { name: dependency.name, ecosystem: 'crates.io' },
      version: dependency.version,
    })) }),
    signal: AbortSignal.timeout(30_000),
  });
  if (!response.ok) throw new Error(`OSV returned HTTP ${response.status}`);
  const result = await response.json();
  if (!Array.isArray(result.results) || result.results.length !== batch.length) {
    throw new Error('OSV returned an incomplete batch');
  }
  result.results.forEach((entry, index) => {
    if (entry.vulns?.length) {
      findings.push({ ...batch[index], advisories: entry.vulns.map(advisory => advisory.id) });
    }
  });
}

const advisoryDetails = new Map();
for (const finding of findings) {
  for (const advisoryId of finding.advisories) {
    if (advisoryDetails.has(advisoryId)) continue;
    const response = await fetch(`https://api.osv.dev/v1/vulns/${encodeURIComponent(advisoryId)}`, {
      signal: AbortSignal.timeout(30_000),
    });
    if (!response.ok) throw new Error(`OSV details returned HTTP ${response.status}`);
    const advisory = await response.json();
    const informational = advisory.database_specific?.informational
      ?? advisory.affected?.find(affected => affected.database_specific?.informational)
        ?.database_specific.informational;
    advisoryDetails.set(advisoryId, {
      id: advisoryId,
      classification: informational ?? 'security',
      summary: advisory.summary ?? '',
    });
  }
  finding.advisories = finding.advisories.map(advisoryId => advisoryDetails.get(advisoryId));
}
const report = { checkedAt: new Date().toISOString(), packageCount: packages.length, findings };
const outputDirectory = new URL('target/audit/', projectDirectory);
await mkdir(outputDirectory, { recursive: true });
const outputFile = new URL('dependencies.json', outputDirectory);
await writeFile(outputFile, JSON.stringify(report, null, 2) + '\n');
console.log(JSON.stringify(report, null, 2));
console.log(`Report: ${fileURLToPath(outputFile)}`);
if (findings.some(finding => finding.advisories.some(advisory => advisory.classification === 'security'))) {
  process.exitCode = 1;
}
