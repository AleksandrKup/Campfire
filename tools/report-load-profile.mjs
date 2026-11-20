import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { requireValue, integer, formatted, xml, panel, writeReportFiles } from './report-resource-soak.mjs';

const scope = 'whole-process loopback mesh, chat, Opus packets, file snapshots, synthetic video packets, creator departure; no devices or WAN';
const trafficScope = 'sum of Iroh room-service endpoint IPv4/IPv6 UDP payload counters, including file connections and handshake traffic; headers excluded; sent and received are separate';
const mebibyte = 1048576;
const phaseLabels = {
  setup: 'Запуск', mesh_ready: 'Mesh собран', chat_ready: 'Чат', voice_ready: 'Opus',
  files_ready: 'Файл', media_ready: 'Видеопакеты', creator_left: 'Создатель вышел', closed: 'Закрытие',
};
export function parseLoadProfile(text) {
  const marker = 'CAMPFIRE_LOAD_PROFILE ';
  const records = text.split(/\r?\n/).filter(line => line.includes(marker))
    .map(line => JSON.parse(line.slice(line.indexOf(marker) + marker.length)));
  requireValue(records.length === 1, 'Нужен один завершённый нагрузочный профиль');
  const source = records[0];
  requireValue(source.schema_version === 1 && source.scope === scope && source.traffic_scope === trafficScope, 'Неизвестная область нагрузочной проверки');
  requireValue(typeof source.debug_assertions === 'boolean', 'Не указан режим сборки');
  requireValue([11, 20, 50].includes(source.peers) && source.sample_interval_milliseconds === 250, 'Неизвестная конфигурация стенда');
  requireValue(Array.isArray(source.samples) && source.samples.length >= 2 && source.samples.length <= 10000, 'Неполный профиль');
  const samples = source.samples.map((sample, index) => {
    requireValue(sample.round === index, 'Нарушен порядок выборок');
    return {
      round: index, elapsed_milliseconds: integer(sample.elapsed_milliseconds, 'время'),
      handles: integer(sample.handles, 'дескрипторы'), private_bytes: integer(sample.private_bytes, 'private bytes'),
      working_set_bytes: integer(sample.working_set_bytes, 'working set'),
      processor_milliseconds: integer(sample.processor_milliseconds, 'CPU'), threads: integer(sample.threads, 'потоки', 1),
      registered_endpoints: integer(sample.registered_endpoints, 'узлы'),
      sent_udp_bytes: integer(sample.sent_udp_bytes, 'отправленные байты'),
      received_udp_bytes: integer(sample.received_udp_bytes, 'принятые байты'), relay_bytes: integer(sample.relay_bytes, 'relay'),
    };
  });
  for (let index = 1; index < samples.length; index++) {
    requireValue(samples[index].elapsed_milliseconds > samples[index - 1].elapsed_milliseconds, 'Время не возрастает');
    for (const field of ['processor_milliseconds', 'registered_endpoints', 'sent_udp_bytes', 'received_udp_bytes', 'relay_bytes']) {
      requireValue(samples[index][field] >= samples[index - 1][field], 'Счётчик уменьшился: ' + field);
    }
  }
  requireValue(Array.isArray(source.phases) && source.phases.length >= 1 && source.phases.length <= 8, 'Неизвестные этапы');
  const phaseOrder = Object.keys(phaseLabels);
  let previousPhase = -1;
  let previousTime = -1;
  const phases = source.phases.map(stamp => {
    const position = phaseOrder.indexOf(stamp.phase);
    const elapsed = integer(stamp.elapsed_milliseconds, 'время этапа');
    requireValue(position > previousPhase && elapsed >= previousTime && elapsed <= samples.at(-1).elapsed_milliseconds, 'Нарушен порядок этапов');
    previousPhase = position; previousTime = elapsed;
    return { phase: phaseOrder[position], elapsed_milliseconds: elapsed };
  });
  requireValue(phases[0].phase === 'setup', 'Нет начала сценария');
  requireValue(typeof source.scenario_completed === 'boolean' && typeof source.counters_valid === 'boolean', 'Нет исхода проверки');
  if (source.scenario_completed) requireValue(phases.length === phaseOrder.length, 'Не подтверждены все этапы');
  const last = samples.at(-1);
  const countersValid = last.registered_endpoints >= source.peers && last.sent_udp_bytes >= 2 * mebibyte && last.received_udp_bytes >= 2 * mebibyte && last.relay_bytes === 0;
  requireValue(source.counters_valid === countersValid, 'Счётчики не совпадают с исходом стенда');
  const outcomes = [...text.matchAll(/test result: (ok|FAILED)\.\s*(\d+) passed;\s*(\d+) failed;/g)];
  requireValue(outcomes.length === 1 && Number(outcomes[0][2]) + Number(outcomes[0][3]) === 1, 'Нужен один завершённый тест');
  const testPassed = outcomes[0][1] === 'ok' && Number(outcomes[0][3]) === 0;
  return {
    schema_version: 1, scope, traffic_scope: trafficScope, debug_assertions: source.debug_assertions, peers: source.peers, sample_interval_milliseconds: 250,
    samples, phases, scenario_completed: source.scenario_completed, counters_valid: countersValid,
    test_passed: testPassed, passed: testPassed && source.scenario_completed && countersValid,
  };
}
export function renderLoadProfileSvg(report) {
  const last = report.samples.at(-1);
  const series = getter => report.samples.map(sample => ({ round: sample.round, time: sample.elapsed_milliseconds / 1000, value: getter(sample) }));
  const rates = getter => report.samples.slice(1).map((sample, index) => ({
    round: sample.round, time: sample.elapsed_milliseconds / 1000,
    value: getter(sample, report.samples[index]) / (sample.elapsed_milliseconds - report.samples[index].elapsed_milliseconds),
  }));
  const processor = rates((sample, previous) => (sample.processor_milliseconds - previous.processor_milliseconds) * 100);
  const outgoing = rates((sample, previous) => (sample.sent_udp_bytes - previous.sent_udp_bytes) / mebibyte * 1000);
  const incoming = rates((sample, previous) => (sample.received_udp_bytes - previous.received_udp_bytes) / mebibyte * 1000);
  const phases = report.phases.map(stamp => phaseLabels[stamp.phase] + ' ' + formatted(stamp.elapsed_milliseconds / 1000) + ' с');
  const status = report.passed ? 'ПРОВЕРКА ПРОШЛА' : 'ТРЕБУЕТСЯ РАССЛЕДОВАНИЕ';
  return '<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="1150" viewBox="0 0 1200 1150" role="img" aria-labelledby="title description">' +
    '<title id="title">Нагрузка mesh Campfire</title><desc id="description">Все тестовые узлы и измеритель находятся в одном процессе. Loopback, без аппаратных устройств и WAN.</desc>' +
    '<style>text{font-family:Segoe UI,Arial,sans-serif;fill:#17232f;font-size:14px}.title{font-size:18px;font-weight:600}.muted,.tick{fill:#566777;font-size:12px}.grid{stroke:#dfe5eb}.series{fill:none;stroke:#b26a24;stroke-width:2}.point{fill:#b26a24}</style><rect width="1200" height="1150" fill="#fafbfd"/>' +
    '<text x="40" y="40" style="font-size:26px;font-weight:600">Нагрузка mesh Campfire · ' + report.peers + ' узлов</text>' +
    '<text x="1160" y="40" text-anchor="end" style="font-weight:600;fill:' + (report.passed ? '#24724c' : '#a52e2e') + '">' + status + '</text>' +
    '<text x="40" y="69" class="muted">' + (report.debug_assertions ? 'Отладочная' : 'Релизная') + ' сборка · все узлы и измеритель в одном процессе · ' + report.samples.length + ' выборок · номинальный интервал 250 мс</text>' +
    '<text x="40" y="99">Отправлено ' + xml(formatted(last.sent_udp_bytes / mebibyte, 2)) + ' МиБ · принято ' + xml(formatted(last.received_udp_bytes / mebibyte, 2)) + ' МиБ · длительность ' + xml(formatted(last.elapsed_milliseconds / 1000)) + ' с</text>' +
    panel('Занятость CPU', '% одного ядра; значение может превышать 100%', processor, 35, 120, undefined, true, 'Время от начала, с') +
    panel('Приватная память', 'МиБ процесса', series(sample => sample.private_bytes / mebibyte), 625, 120, undefined, true, 'Время от начала, с') +
    panel('Рабочий набор', 'МиБ процесса', series(sample => sample.working_set_bytes / mebibyte), 35, 420, undefined, true, 'Время от начала, с') +
    panel('Передача', 'UDP payload, МиБ/с по фактическому интервалу', outgoing, 625, 420, undefined, true, 'Время от начала, с') +
    panel('Приём', 'UDP payload, МиБ/с по фактическому интервалу', incoming, 35, 720, undefined, true, 'Время от начала, с') +
    panel('Потоки процесса', 'Все узлы и измеритель', series(sample => sample.threads), 625, 720, undefined, true, 'Время от начала, с') +
    '<text x="40" y="1030" class="muted">' + xml(phases.slice(0, 4).join(' → ')) + '</text>' +
    '<text x="40" y="1052" class="muted">' + xml(phases.slice(4).join(' → ')) + '</text>' +
    '<text x="40" y="1076" class="muted">Сумма счётчиков всех тестовых endpoints; отправка и приём показаны отдельно, без IP/UDP-заголовков.</text>' +
    '<text x="40" y="1098" class="muted">Включены handshake и файловые соединения. График не описывает нагрузку одного клиента в сети разных ПК.</text>' +
    '<text x="40" y="1120" class="muted">Локальный транспорт, Opus и синтетические видеопакеты. Аппаратные медиа и WAN проверяются отдельно.</text></svg>';
}
function renderCsv(report) {
  const fields = ['round', 'elapsed_milliseconds', 'handles', 'private_bytes', 'working_set_bytes', 'processor_milliseconds', 'threads', 'registered_endpoints', 'sent_udp_bytes', 'received_udp_bytes', 'relay_bytes'];
  return fields.join(',') + '\n' + report.samples.map(sample => fields.map(field => sample[field]).join(',')).join('\n') + '\n';
}
export function writeLoadProfile(logPath) {
  return writeReportFiles(logPath, { kind: 'mesh', parseReport: parseLoadProfile, renderChart: renderLoadProfileSvg, renderCsv });
}
if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  try {
    requireValue(process.argv.length === 3, 'Укажите stdout.log завершённого нагрузочного профиля');
    const result = await writeLoadProfile(process.argv[2]);
    process.stdout.write(JSON.stringify(result) + '\n');
    if (!result.passed) process.exitCode = 2;
  } catch (error) { process.stderr.write('Профиль нагрузки: ' + error.message + '\n'); process.exitCode = 1; }
}