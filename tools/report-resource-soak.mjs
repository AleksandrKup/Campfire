import { open, mkdir, realpath, lstat, writeFile, rename, unlink } from 'node:fs/promises';
import { createHash, randomBytes } from 'node:crypto';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const maximumLogBytes = 64 * 1024 * 1024;
const supportedScope = 'loopback transport, Opus packets, file snapshots, synthetic video packets; no WASAPI/GPU/GUI or WAN';
const mebibyte = 1024 * 1024;

export function requireValue(condition, message) {
  if (!condition) throw new Error(message);
}
export function integer(value, label, minimum = 0) {
  requireValue(Number.isSafeInteger(value) && value >= minimum, 'Некорректное значение: ' + label);
  return value;
}
export function parseSoakLog(text) {
  const records = [];
  for (const line of text.split(/\r?\n/)) {
    const position = line.indexOf('CAMPFIRE_SOAK ');
    if (position !== -1) records.push(JSON.parse(line.slice(position + 'CAMPFIRE_SOAK '.length)));
  }
  requireValue(records.length === 1, 'Нужен один завершённый отчёт CAMPFIRE_SOAK');
  const source = records[0];
  requireValue(source.schema_version === 1 && source.scope === supportedScope, 'Неподдерживаемый вид отчёта');
  const rounds = integer(source.config?.rounds, 'число циклов', 2);
  const peers = integer(source.config?.peers, 'число узлов', 3);
  const settle = integer(source.config?.settle_milliseconds, 'пауза');
  requireValue(rounds <= 1000 && peers <= 50 && settle <= 10000, 'Конфигурация выходит за пределы стенда');
  requireValue(source.warmup_rounds === 2, 'Не подтверждён прогрев стенда');
  requireValue(Array.isArray(source.samples) && source.samples.length === rounds + 1, 'Неполный набор измерений');
  const samples = source.samples.map((sample, index) => {
    requireValue(sample.round === index, 'Нарушена последовательность циклов');
    return {
      round: index,
      elapsed_milliseconds: integer(sample.elapsed_milliseconds, 'время'),
      handles: integer(sample.handles, 'дескрипторы'),
      private_bytes: integer(sample.private_bytes, 'приватная память'),
      working_set_bytes: integer(sample.working_set_bytes, 'рабочий набор'),
      processor_milliseconds: integer(sample.processor_milliseconds, 'время CPU'),
    };
  });
  for (let index = 1; index < samples.length; index++) {
    requireValue(samples[index].elapsed_milliseconds > samples[index - 1].elapsed_milliseconds, 'Время измерений не возрастает');
    requireValue(samples[index].processor_milliseconds >= samples[index - 1].processor_milliseconds, 'Время CPU уменьшилось');
  }
  const first = samples[0];
  const last = samples.at(-1);
  const handleGrowth = Math.max(0, last.handles - first.handles);
  const privateGrowth = Math.max(0, last.private_bytes - first.private_bytes);
  requireValue(source.final_handle_growth === handleGrowth && source.final_private_growth_bytes === privateGrowth, 'Итоговые значения не совпадают с измерениями');
  requireValue(source.handle_growth_limit === 32 && source.private_growth_limit_bytes === 64 * mebibyte, 'Неизвестные пороги проверки');
  const outcomes = [...text.matchAll(/test result: (ok|FAILED)\.\s*(\d+) passed;\s*(\d+) failed;/g)];
  requireValue(outcomes.length === 1, 'Журнал не подтверждает один завершённый тест');
  const outcome = outcomes[0];
  requireValue(Number(outcome[2]) + Number(outcome[3]) === 1, 'Ресурсы должны измеряться отдельным тестом');
  const growthPassed = handleGrowth <= 32 && privateGrowth <= 64 * mebibyte;
  return {
    schema_version: 1,
    scope: supportedScope,
    config: { rounds, peers, settle_milliseconds: settle },
    warmup_rounds: 2,
    samples,
    final_handle_growth: handleGrowth,
    final_private_growth_bytes: privateGrowth,
    handle_growth_limit: 32,
    private_growth_limit_bytes: 64 * mebibyte,
    test_passed: outcome[1] === 'ok' && Number(outcome[3]) === 0,
    growth_within_limits: growthPassed,
    passed: outcome[1] === 'ok' && Number(outcome[3]) === 0 && growthPassed,
  };
}
export function formatted(value, digits = 1) {
  return new Intl.NumberFormat('ru-RU', { maximumFractionDigits: digits }).format(value);
}
export function xml(text) {
  return String(text).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');
}
export function panel(title, unit, points, left, top, limit, nonnegative = false, timeLabel = 'Время после прогрева, с') {
  const chart = { left: left + 64, top: top + 45, width: 450, height: 185 };
  const maximumTime = Math.max(1, ...points.map(point => point.time));
  let minimumValue = Math.min(0, ...points.map(point => point.value));
  let maximumValue = Math.max(0, ...points.map(point => point.value), limit ?? 0);
  const span = maximumValue - minimumValue || 1;
  minimumValue = nonnegative ? 0 : minimumValue - span * 0.08;
  maximumValue += span * 0.12;
  const horizontal = time => chart.left + time / maximumTime * chart.width;
  const vertical = value => chart.top + chart.height - (value - minimumValue) / (maximumValue - minimumValue) * chart.height;
  let result = '<g><text x="' + (left + 10) + '" y="' + (top + 21) + '" class="title">' + xml(title) + '</text>';
  result += '<text x="' + (left + 10) + '" y="' + (top + 38) + '" class="muted">' + xml(unit) + '</text>';
  for (let index = 0; index <= 4; index++) {
    const value = minimumValue + (maximumValue - minimumValue) * index / 4;
    const position = vertical(value);
    result += '<line x1="' + chart.left + '" y1="' + position + '" x2="' + (chart.left + chart.width) + '" y2="' + position + '" class="grid"/>';
    result += '<text x="' + (chart.left - 8) + '" y="' + (position + 4) + '" text-anchor="end" class="tick">' + xml(formatted(value)) + '</text>';
    const time = maximumTime * index / 4;
    result += '<text x="' + horizontal(time) + '" y="' + (chart.top + chart.height + 20) + '" text-anchor="middle" class="tick">' + xml(formatted(time)) + '</text>';
  }
  if (limit !== undefined) {
    const position = vertical(limit);
    result += '<line x1="' + chart.left + '" y1="' + position + '" x2="' + (chart.left + chart.width) + '" y2="' + position + '" class="limit"/>';
    result += '<text x="' + (chart.left + chart.width - 4) + '" y="' + (position - 5) + '" text-anchor="end" class="limit-label">Порог итогового роста</text>';
  }
  result += '<polyline points="' + points.map(point => horizontal(point.time).toFixed(2) + ',' + vertical(point.value).toFixed(2)).join(' ') + '" class="series"/>';
  for (const point of points) {
    result += '<circle cx="' + horizontal(point.time) + '" cy="' + vertical(point.value) + '" r="2.7" class="point"><title>Цикл ' + point.round + ': ' + xml(formatted(point.value, 3)) + '</title></circle>';
  }
  return result + '<text x="' + (chart.left + chart.width / 2) + '" y="' + (chart.top + chart.height + 40) + '" text-anchor="middle" class="muted">' + xml(timeLabel) + '</text></g>';
}
export function renderReportSvg(report) {
  const baseline = report.samples[0];
  const final = report.samples.at(-1);
  const series = getter => report.samples.map(sample => ({
    round: sample.round,
    time: (sample.elapsed_milliseconds - baseline.elapsed_milliseconds) / 1000,
    value: getter(sample),
  }));
  const processor = report.samples.slice(1).map((sample, index) => {
    const previous = report.samples[index];
    return {
      round: sample.round,
      time: (sample.elapsed_milliseconds - baseline.elapsed_milliseconds) / 1000,
      value: (sample.processor_milliseconds - previous.processor_milliseconds) / (sample.elapsed_milliseconds - previous.elapsed_milliseconds) * 100,
    };
  });
  const status = report.passed ? 'ПРОВЕРКА ПРОШЛА' : 'ТРЕБУЕТСЯ РАССЛЕДОВАНИЕ';
  const color = report.passed ? '#24724c' : '#a52e2e';
  return '<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="800" viewBox="0 0 1200 800" role="img" aria-labelledby="title description">' +
    '<title id="title">Ресурсы повторных сеансов Campfire</title><desc id="description">Показатели процесса после закрытия локальных комнат, относительно прогретого состояния.</desc>' +
    '<style>text{font-family:Segoe UI,Arial,sans-serif;fill:#17232f;font-size:14px}.title{font-size:18px;font-weight:600}.muted,.tick{fill:#566777;font-size:12px}.grid{stroke:#dfe5eb}.series{fill:none;stroke:#b26a24;stroke-width:2}.point{fill:#b26a24}.limit{stroke:#ac5555;stroke-width:1;stroke-dasharray:5 4}.limit-label{fill:#934646;font-size:11px}</style>' +
    '<rect width="1200" height="800" fill="#fafbfd"/><text x="40" y="40" style="font-size:26px;font-weight:600">Ресурсы повторных сеансов Campfire</text>' +
    '<text x="40" y="69" class="muted">' + report.config.peers + ' узлов · 2 прогревочных + ' + report.config.rounds + ' измеряемых циклов · пауза ' + report.config.settle_milliseconds + ' мс</text>' +
    '<text x="1160" y="40" text-anchor="end" style="fill:' + color + ';font-weight:600">' + status + '</text>' +
    '<text x="40" y="99">Итог: дескрипторы ' + xml(formatted(final.handles - baseline.handles, 0)) + ' · приватная память ' + xml(formatted((final.private_bytes - baseline.private_bytes) / mebibyte, 2)) + ' МиБ · длительность ' + xml(formatted((final.elapsed_milliseconds - baseline.elapsed_milliseconds) / 1000)) + ' с</text>' +
    panel('Дескрипторы', 'Изменение после прогрева', series(sample => sample.handles - baseline.handles), 35, 120, 32) +
    panel('Приватная память', 'Изменение после прогрева, МиБ', series(sample => (sample.private_bytes - baseline.private_bytes) / mebibyte), 625, 120, 64) +
    panel('Рабочий набор', 'Изменение после прогрева, МиБ', series(sample => (sample.working_set_bytes - baseline.working_set_bytes) / mebibyte), 35, 420) +
    panel('Средняя занятость CPU за цикл', '% одного ядра; многопоточная работа может превышать 100%', processor, 625, 420, undefined, true) +
    '<text x="40" y="738" class="muted">Локальный транспорт, Opus-пакеты, файловые снимки, синтетические видеопакеты.</text>' +
    '<text x="40" y="760" class="muted">Измерения после закрытия комнат. WASAPI, GPU, GUI и WAN требуют отдельных сценариев.</text>' +
    '<text x="40" y="781" class="muted">Пороги применяются к итоговой точке. График сохраняет промежуточные колебания.</text></svg>';
}
async function readBounded(filename) {
  const file = await open(filename, 'r');
  try {
    const chunks = [];
    let length = 0;
    while (true) {
      const buffer = Buffer.alloc(64 * 1024);
      const { bytesRead } = await file.read(buffer);
      if (!bytesRead) break;
      length += bytesRead;
      requireValue(length <= maximumLogBytes, 'Журнал превышает 64 МиБ');
      chunks.push(buffer.subarray(0, bytesRead));
    }
    return Buffer.concat(chunks);
  } finally { await file.close(); }
}
function renderResourceCsv(report) {
  return ['round,elapsed_milliseconds,handles,private_bytes,working_set_bytes,processor_milliseconds',
    ...report.samples.map(sample => Object.values(sample).join(','))].join('\n') + '\n';
}
export async function writeReportFiles(logPath, {
  kind = 'soak', parseReport = parseSoakLog, renderChart = renderReportSvg, renderCsv = renderResourceCsv,
} = {}) {
  requireValue(['soak', 'mesh'].includes(kind), 'Неизвестный вид отчёта');
  const input = path.resolve(logPath);
  let directory = path.dirname(input);
  while (path.basename(directory).toLowerCase() !== 'datacampfire') {
    const parent = path.dirname(directory);
    requireValue(parent !== directory, 'Отчёт записывается только для журнала внутри DataCampfire');
    directory = parent;
  }
  const dataRoot = await realpath(directory);
  const inputReal = await realpath(input);
  requireValue(inputReal.startsWith(dataRoot + path.sep), 'Журнал находится за пределами DataCampfire');
  const bytes = await readBounded(input);
  const report = parseReport(new TextDecoder('utf-8', { fatal: true }).decode(bytes));
  const sourceHash = createHash('sha256').update(bytes).digest('hex');
  // Validate each existing ancestor before creating anything below it.
  // In particular, do not follow a Settings/Diagnostics junction outside the profile.
  let actualOutput = dataRoot;
  for (const component of ['Settings', 'Diagnostics', 'ResourceReports']) {
    const candidate = path.join(actualOutput, component);
    try { await mkdir(candidate); }
    catch (error) { if (error.code !== 'EEXIST') throw error; }
    const information = await lstat(candidate);
    requireValue(information.isDirectory() && !information.isSymbolicLink(), 'Папка отчётов не должна быть ссылкой');
    const resolved = await realpath(candidate);
    requireValue(resolved.startsWith(dataRoot + path.sep), 'Папка отчётов находится за пределами DataCampfire');
    actualOutput = resolved;
  }
  const prefix = path.join(actualOutput, kind + '-' + sourceHash.slice(0, 16));
  const csv = renderCsv(report);
  const files = [
    [prefix + '.svg', renderChart(report)],
    [prefix + '.json', JSON.stringify({ ...report, source_log_sha256: sourceHash }, null, 2) + '\n'],
    [prefix + '.csv', csv],
  ];
  for (const [filename, content] of files) {
    try { requireValue(!(await lstat(filename)).isSymbolicLink(), 'Файл отчёта не должен быть ссылкой'); }
    catch (error) { if (error.code !== 'ENOENT') throw error; }
    const temporary = filename + '.' + randomBytes(6).toString('hex') + '.tmp';
    try { await writeFile(temporary, content, { flag: 'wx' }); await rename(temporary, filename); }
    catch (error) { await unlink(temporary).catch(() => {}); throw error; }
  }
  return { passed: report.passed, files: files.map(([filename]) => filename) };
}
if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  try {
    requireValue(process.argv.length === 3, 'Укажите путь к stdout.log завершённого ресурсного теста');
    const result = await writeReportFiles(process.argv[2]);
    process.stdout.write(JSON.stringify(result) + '\n');
    if (!result.passed) process.exitCode = 2;
  } catch (error) {
    process.stderr.write('Отчёт ресурсов: ' + error.message + '\n');
    process.exitCode = 1;
  }
}