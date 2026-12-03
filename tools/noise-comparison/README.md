# Офлайн-сравнение шумоподавления

Этот отдельный Cargo workspace сравнивает путь шумоподавления Campfire 0.2.15
с исходными адаптерами RNNoise и DeepFilterNet3. Пакет `publish = false`;
экспериментальный workspace не подключён к приложению. Изменённые production
адаптеры в `vendor/` не заменяют эти экспериментальные исходники и не меняют
зафиксированное сравнение. Эксперимент не открывает микрофон, устройства воспроизведения,
комнату или соединение. Пользовательские записи и профиль не используются.

Вход для всех вариантов одинаковый: mono PCM16, 48 кГц, блоки по 480 отсчётов
(10 мс). Внешние AGC, AEC, VAD-затвор, усиление и нормализация выхода отключены.
Внутренние фильтры, адаптация и пропуск вычислений на тишине остаются штатными
для каждой библиотеки. Это сравнение DSP-адаптеров, а не всей голосовой цепочки.

## Зафиксированные варианты

| Идентификатор | Реализация и параметры |
| --- | --- |
| `bypass` | Копирование входа; контроль качества и накладных расходов harness. |
| `webrtc-low`, `webrtc-medium`, `webrtc-high` | Sonora **0.3.0**, уровни Low/Moderate/High, только NS. Конфигурация соответствует `CaptureProcessing` Campfire 0.2.15. |
| `rnnoise` | Официальный **RNNoise v0.2**, commit `904a876dce1f9ab8860c0a5000ed151f9f6eef58`, штатная полная модель `0b50c45`, не `little`. |
| `deepfilter` | **DeepFilterNet3**, исходники commit `7b14b895fe7fc42cab72b4a4c1e49c982bd6404b`, `deep_filter` 0.5.7-pre, tract **0.21.4**. Это фиксированный upstream commit, не release v0.5.6. |

Sonora вызывается через производственный **i16 API**. Его текущий
`Config::default().pipeline.maximum_internal_processing_rate` равен **32 кГц**:
при включённом NS вход и выход остаются 48 кГц, внутри выполняется преобразование
48 → 32 → 48. Реальная частота записывается в `internal_processing_sample_rate`.
RNNoise и DeepFilterNet3 работают с нормализованным f32 при 48 кГц. Поэтому
эксперимент не следует описывать как сравнение трёх одинаковых внутренних
full-band 48 кГц трактов или трёх одинаковых форматов выхода.

RNNoise получает PCM float в шкале i16: адаптер умножает вход на 32768 и делит
выход обратно, не применяя дополнительный затвор по возвращаемой вероятности
речи. Сборка C11 использует `cc = 1.11.2`, оптимизацию, встроенную модель и RTCD:
базовый SSE2, отдельные translation units SSE4.1 и AVX2/FMA. Общий executable
не требует AVX2. На Windows используются MSVC `/fp:precise` и `/arch:AVX2`
только для AVX2 unit; на Linux — `-fno-fast-math`, `-msse4.1` и
`-mavx -mavx2 -mfma` для соответствующих units. Конкретный backend отражён
в отчёте. Перед AVX2-вызовом harness проверяет поддержку процессором и ОС.

DeepFilterNet3 использует CPU tract, `default-features = false`, feature `tract`.
Post-filter отключён, attenuation limit — 100 дБ, штатные пороги — −10/30/20 дБ.
Архив модели `DeepFilterNet3_onnx.tar.gz` имеет 7 983 136 байт и SHA-256
`c94d91f70911001c946e0fabb4aa9adc37045f45a03b56008cb0c8244cb63616`.
Python/PyTorch/ONNX Runtime для обработки кадров не нужны; Python используется
отдельно для подготовки корпуса и оценки результатов.

## Внешние артефакты и воспроизводимость

**Обычного клонирования репозитория недостаточно для сборки этого эксперимента.**
В Git находятся harness, адаптер RNNoise, build script и собственный Cargo.lock.
Подготовленные upstream sources, адаптер DeepFilterNet, модель и аудиокорпус
находятся вне checkout. Бинарные модели, WAV, Python environment, исходники
зависимостей и результаты не нужно добавлять в Git.

Ожидаемая структура относительно активного checkout:

```text
<parent>/
  <checkout>/tools/noise-comparison/   # Этот workspace
  noise-comparison/                   # Внешний каталог эксперимента
    rnnoise/rnnoise-0.2/               # src/, include/, COPYING из release tarball
    rnnoise/manifest.json              # Исходники/модель: SHA-256 и сведения
    rnnoise/README.txt
    deepfilter/Cargo.toml              # Локальный Rust adapter package
    deepfilter/src/lib.rs
    deepfilter/source/libDF/           # Pinned upstream checkout
    deepfilter/source/models/DeepFilterNet3_onnx.tar.gz
    deepfilter/README.md
    sources/                          # Исходные лицензированные WAV и лицензии
    sources.lock.json
    inputs/                           # 28 подготовленных PCM16 WAV
    references/                       # Чистые эталоны
    manifest.json                     # Состав корпуса и хеш каждого WAV
    download-corpus.mjs
    corpus.py
    evaluate.py
    requirements-evaluation.txt
    README-corpus.txt                 # Подготовка, авторство, лицензии, ограничения
```

Расположение `deepfilter/` обязательно: path dependency в Cargo.toml ссылается
на `../../../noise-comparison/deepfilter`. Путь к C RNNoise задаётся отдельно
через `RNNOISE_SOURCE`. В текущем Windows workspace `<parent>` — общий `target`,
а в Ubuntu VM — `/home/ubuntu`. Это не причина удалять весь `target`: там также
находятся рабочие копии и VM.

В `provenance/` сохранены небольшие снимки manifest и source lock, а
`artifacts.json` содержит контрольные суммы внешних файлов. Они фиксируют набор
эксперимента; загрузчик harness продолжает читать подготовленный внешний
`manifest.json`. Перед запуском сверить модель, источники и scripts с этими
контрольными суммами. Оценщик дополнительно проверяет SHA-256 входных WAV и
эталонов, сохраняет хеши выходов и версии Python-пакетов.

Корпус: четыре голоса VoiceBank, по два исходных высказывания; три реальных шума
(дождь, тиканье часов, вертолёт) при active-speech SNR 0/10 дБ плюс clean-only.
Всего 28 случаев по 12 секунд: 1,5 с шума, 10 с речи, 0,5 с шума. Речь исходно
48 кГц; шум 44,1 кГц преобразован `scipy.signal.resample_poly`. Общий коэффициент
против клиппинга одинаков для смеси и её эталона. Подготовка зафиксирована
в manifest, без случайного выбора фрагментов.

Python environment локальный: numpy 2.2.6, scipy 1.15.3, soundfile 0.13.1,
pystoi 0.4.1. Не устанавливать эти пакеты глобально. Для повторной подготовки
использовать сохранённые `download-corpus.mjs`, `corpus.py`,
`requirements-evaluation.txt` и инструкции `README-corpus.txt`; эти внешние
scripts не поставляются автоматически при checkout репозитория.

## Запуск Windows

Нужны существующий MSVC/Rust toolchain и заранее подготовленные внешние файлы.
Команды выполняются из корня актуального checkout. Используется общий cache
и один из **двух постоянных слотов**; EXE из `deps/` напрямую не запускать.
Пример ниже занимает slot 1 и не запускает ничего параллельно:

```powershell
$noiseCheckout = (Resolve-Path .).Path
$noiseExperiment = Join-Path (Split-Path $noiseCheckout -Parent) 'noise-comparison'
$noiseCommonGit = (git rev-parse --path-format=absolute --git-common-dir).Trim()
$noiseRepository = Split-Path $noiseCommonGit -Parent
$noiseTarget = Join-Path $noiseRepository 'target'
$noiseRunnerRoot = Join-Path $noiseTarget 'ui-fixtures'
$noiseResults = Join-Path $noiseRunnerRoot 'slot-1/DataCampfire/Profiles/noise-comparison/DataCampfire/outputs'
$noisePackage = Join-Path $noiseCheckout 'tools/noise-comparison'

$env:RNNOISE_SOURCE = Join-Path $noiseExperiment 'rnnoise/rnnoise-0.2'
$env:CAMPFIRE_DFN_MODEL = Join-Path $noiseExperiment 'deepfilter/source/models/DeepFilterNet3_onnx.tar.gz'
$env:CAMPFIRE_NOISE_CORPUS = $noiseExperiment
$env:RAYON_NUM_THREADS = '1'
$env:CARGO_BUILD_JOBS = '2'

# Только предварительная сборка и перечень тестов, без замера.
& "$noiseCheckout/tools/run-local-tests.ps1" -Slot 1 -FixtureName noise-comparison `
  -ProjectDirectory $noisePackage -TargetDirectory $noiseTarget -BuildProfile release `
  -Package campfire-noise-comparison -TestArguments @('--list')

# Дождаться завершения всех других сборок/нагрузочных тестов.
foreach ($noiseMode in @('quality', 'timing')) {
  $env:CAMPFIRE_NOISE_MODE = $noiseMode
  foreach ($noiseBackend in @('bypass', 'webrtc-low', 'webrtc-medium', 'webrtc-high', 'rnnoise', 'deepfilter')) {
    $env:CAMPFIRE_NOISE_BACKEND = $noiseBackend
    $env:CAMPFIRE_NOISE_OUTPUT = Join-Path $noiseResults "windows-$noiseBackend"
    & "$noiseCheckout/tools/run-local-tests.ps1" -Slot 1 -FixtureName noise-comparison `
      -ProjectDirectory $noisePackage -TargetDirectory $noiseTarget -BuildProfile release `
      -Package campfire-noise-comparison `
      -TestArguments @('compare_noise_suppression', '--exact', '--ignored', '--nocapture', '--test-threads=1')
  }
}
```

Если разработка использует другой существующий Cargo cache, указать его
в `$noiseTarget`; новый независимый `target` не создавать. Runner запускает
проверенную копию в `target/ui-fixtures/slot-1/Campfire-test.exe` без отдельного
видимого окна консоли. `CAMPFIRE_DFN_MODEL` требуется harness во всех режимах,
хотя открывается только вариантом `deepfilter`.

## Запуск Ubuntu

Ниже — пути сохранённой тестовой VM. В другой среде заменить пути на её
подготовленный checkout, внешний каталог и **существующий** Cargo cache.
Нужны доступный логический CPU 2 (индексация с нуля), C/C++ toolchain и Rust.

```bash
set -euo pipefail
noise_checkout=/home/ubuntu/Campfire-release-current
noise_experiment=/home/ubuntu/noise-comparison
export PATH=/home/ubuntu/.cargo/bin:$PATH
export CARGO_TARGET_DIR=/home/ubuntu/Campfire-pr-245/target
export CARGO_BUILD_JOBS=2
export RAYON_NUM_THREADS=1
export RNNOISE_SOURCE="$noise_experiment/rnnoise/rnnoise-0.2"
export CAMPFIRE_DFN_MODEL="$noise_experiment/deepfilter/source/models/DeepFilterNet3_onnx.tar.gz"
export CAMPFIRE_NOISE_CORPUS="$noise_experiment"
export CAMPFIRE_TEST_RUNNER_ROOT="$CARGO_TARGET_DIR/ui-fixtures"
export CAMPFIRE_TEST_SLOT=1
export CAMPFIRE_TEST_BUILD_PROFILE=release
export CAMPFIRE_TEST_PACKAGE=campfire-noise-comparison
export CAMPFIRE_TEST_PROJECT_DIRECTORY="$noise_checkout/tools/noise-comparison"
export CAMPFIRE_TEST_PROFILE=noise-comparison
noise_results="$CAMPFIRE_TEST_RUNNER_ROOT/slot-1/DataCampfire/Profiles/noise-comparison/DataCampfire/outputs"

bash "$noise_checkout/tools/run-local-tests.sh" --list
# Далее только после завершения других сборок и нагрузочных тестов.
for noise_mode in quality timing; do
  export CAMPFIRE_NOISE_MODE="$noise_mode"
  for noise_backend in bypass webrtc-low webrtc-medium webrtc-high rnnoise deepfilter; do
    export CAMPFIRE_NOISE_BACKEND="$noise_backend"
    export CAMPFIRE_NOISE_OUTPUT="$noise_results/ubuntu-$noise_backend"
    bash "$noise_checkout/tools/run-local-tests.sh" \
      compare_noise_suppression --exact --ignored --nocapture --test-threads=1
  done
done
```

Сначала runner собирает через `cargo test --locked --no-run`, затем запускает
`slot-1/CampfireTests`. Перенос в VM включает внешние источники, адаптер и модель
по указанной структуре, а не только файлы `tools/noise-comparison`. GitHub Actions
для этого эксперимента не используются.

## Что измеряется

**Качество (`quality`).** На каждый случай создаётся новый processor; подаются
весь шумовой пролог, речь, хвост и ещё 20 нулевых блоков. Результат сохраняется
как float32 WAV без обрезки задержки и без выравнивания громкости. `execution.json`
содержит длины, время инициализации, служебное CPU-время обработки, внутреннюю
частоту, заявленную задержку и пик сигнала. CPU для сравнения брать из `timing`.

Оценивать выходы обеих систем в одном Python environment через подготовленный
`evaluate.py --outputs <outputs>`. Сначала `evaluate.py --self-test` проверяет
выравнивание и расчёт метрик. Можно оценить Windows и скопированные Ubuntu WAV
двумя вызовами и объединить JSON: копировать Windows WAV ради общей папки
не требуется. В `outputs` должны находиться только завершённые каталоги
`windows-<backend>` или `ubuntu-<backend>`, каждый с 28 WAV. `timing.json`
лежит рядом с WAV внутри backend и не мешает оценке.

`pystoi` 0.4.1 использует случайную регуляризацию машинного масштаба в ESTOI.
Внешний `evaluate.py` перед **каждым** вызовом ESTOI устанавливает seed 0
и затем восстанавливает прежнее состояние NumPy RNG. Seed записывается
в отчёт как `estoi_regularization_seed`; обновлённый SHA-256 скрипта хранится
в `provenance/artifacts.json`. Повторная оценка одних WAV в зафиксированном
Python environment поэтому не зависит от порядка обработки backend.
Результаты, полученные старым оценщиком без этого seed, нельзя выдавать
за побайтно воспроизводимые с текущим скриптом, особенно на цифровой тишине.

Оценщик определяет задержку только по clean-only выходам, берёт медиану четырёх
голосов для каждого варианта и применяет её без подбора к шумным случаям.
Разброс задержек сохраняется; его нужно проверить перед интерпретацией.
Ожидания по коду: RNNoise — 960 отсчётов / 20 мс, DFN3 — 1440 / 30 мс.
Измеренный сдвиг не включает накопление входного блока, CPU и сетевые буферы.
Недостающий выход дополняется нулями, а не исключается из оценки.

Метрики: SI-SDR и прирост относительно смеси, STOI/ESTOI, SNR без коррекции
громкости, коэффициент проекции, RMS gain и доля отсчётов около full scale.
Ослабление шума считается только в известных участках без речи. SI-SDR
не замечает постоянного изменения громкости — его нельзя читать отдельно
от gain и unscaled SNR. STOI/ESTOI оценивают разборчивость, а не естественность
голоса или субъективный MOS. Выходы и эталоны сохраняются для прослушивания.

**Вычисления (`timing`).** Один processor последовательно обрабатывает два
workload: десятисекундный речевой участок `p226_rain_snr0` по кругу и нулевую
тишину. На каждый workload — прогрев 200 кадров, затем три повторения. В каждом
повторении отдельный aggregate CPU-проход на **60 000 кадров / 600 с аудио**,
после него отдельный проход такой же длины с per-frame часами. Processor между
повторениями сохраняет состояние: это steady-state, не повторный cold start.

`cpu_percent_of_one_core = 100 * process_cpu_seconds / audio_seconds` — оценка
стоимости обработки в реальном времени относительно одного ядра, а не
загрузка процесса за ускоренный wall-clock прогон. Никаких sleep для имитации
звукового устройства нет. Windows использует `GetProcessTimes`, Linux —
`getrusage(RUSAGE_SELF)`. Per-frame p50/p95/p99/max и число кадров >10 мс
получены из второго прохода и не раздувают aggregate CPU-замер. Квантование
счётчика Windows всё ещё существенно для очень дешёвого пути тишины; нулевое
или малое CPU-время не означает бесплатную обработку. Сверять с bypass.

**Память.** Служебные буферы harness выделены и затронуты до baseline; входной
workload заимствуется без дополнительной копии. Сохраняются RSS до создания,
после инициализации, после прогрева каждого workload и в конце. На Windows это
Working Set, на Linux — resident pages; peak относится ко **всему процессу**
с начала его жизни и включает загрузку входа/модели и временные allocations.
Это не точный размер модели, heap или прирост памяти работающего Campfire.

## Ограничения интерпретации

- Ubuntu проверяется в VM. Affinity к guest CPU 2 не фиксирует физическое ядро
  хоста; планировщик и steal time влияют на wall latency. Сравнивать варианты
  прежде всего внутри одной ОС и одного запуска, не объявлять разницу Windows
  и VM свойством библиотеки. Сохранять конфигурацию VM и сведения о CPU.
- Измеряется адаптер NS без устройств, capture/resampling Campfire, AEC/AGC,
  Opus 128 кбит/с, QUIC, playout и игры. Эти результаты не доказывают отсутствие
  обрывов в живом звонке или итоговую задержку всей цепочки.
- Четыре голоса и три шума — небольшой инженерный корпус. Нет клавиатуры,
  конкурирующей речи, эха, русского произношения и разнообразия микрофонов.
  Пересечение обучающих данных моделей с VoiceBank/ESC не исключено.
- Тишина может включать штатный ранний выход библиотек; её дешёвый CPU-путь
  не характеризует сложную речь с шумом. Частотная полоса, i16/f32 API и
  преобразования текущего Sonora должны сопровождать таблицу результатов.
- Бенчмарки выполнять последовательно, без параллельной сборки на хосте или VM.
  Все builds локальные; использовать общий cache и два существующих test slot.
  После проверки не размножать модели, executable и cache в новых каталогах.

## Происхождение и лицензии

Полные attribution и URL отдельных аудиофайлов сохранены в
`provenance/corpus-sources.lock.json` и внешнем `README-corpus.txt`.
VoiceBank: Cassia Valentini-Botinhao, University of Edinburgh CSTR, 2017,
[DOI 10.7488/ds/2117](https://doi.org/10.7488/ds/2117), CC-BY-4.0.
Шумы: только `esc10=True` из ESC-50 commit
`33c8ce9eb2cf0b1c2f8bcf322eb349b6be34dbb6`, подмножество ESC-10 CC-BY-3.0;
не переносить это разрешение на весь ESC-50. Dataset: Karol J. Piczak,
[DOI 10.7910/DVN/YDEPUT](https://doi.org/10.7910/DVN/YDEPUT).

[Sonora](https://github.com/dignifiedquire/sonora) — BSD-3-Clause.
Исходники [RNNoise v0.2](https://github.com/xiph/rnnoise/releases/tag/v0.2)
содержат BSD-3-Clause COPYING и отдельные файловые notices. Отдельная явная
лицензия pretrained weights остаётся предметом
[upstream issue №284](https://github.com/xiph/rnnoise/issues/284); этот локальный
эксперимент не утверждает подтверждённое право публикации весов в выпуске.
[DeepFilterNet](https://github.com/Rikorose/DeepFilterNet/tree/7b14b895fe7fc42cab72b4a4c1e49c982bd6404b)
указывает MIT OR Apache-2.0 для кода и моделей; тексты находятся в pinned source.
