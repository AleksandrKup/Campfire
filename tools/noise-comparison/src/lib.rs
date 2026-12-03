//! Offline comparison; uses the fixed test runner and never opens audio devices.
#![cfg(test)]

mod resources;
mod rnnoise;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sonora::{AudioProcessing, Config, StreamConfig, config::NoiseSuppressionLevel};
use std::{
    env, fs,
    hint::black_box,
    path::{Path, PathBuf},
    time::Instant,
};

const SAMPLE_RATE: u32 = 48_000;
const FRAME_SAMPLES: usize = 480;
const FLUSH_FRAMES: usize = 20;
// Longer runs reduce Windows process-CPU counter quantization for cheap DSP.
const TIMING_FRAMES: usize = 60_000;

#[derive(Deserialize)]
struct Corpus {
    cases: Vec<Case>,
}
#[derive(Deserialize)]
struct Case {
    id: String,
    input: CorpusFile,
}
#[derive(Deserialize)]
struct CorpusFile {
    file: String,
}

enum Engine {
    Bypass,
    WebRtc(Box<AudioProcessing>),
    Rnnoise(rnnoise::Rnnoise),
    DeepFilter(Box<deepfilter::DeepFilterNet>),
}

impl Engine {
    fn new(name: &str, model: &Path) -> Result<Self> {
        Ok(match name {
            "bypass" => Self::Bypass,
            "webrtc-low" | "webrtc-medium" | "webrtc-high" => {
                let level = match name {
                    "webrtc-low" => NoiseSuppressionLevel::Low,
                    "webrtc-medium" => NoiseSuppressionLevel::Moderate,
                    _ => NoiseSuppressionLevel::High,
                };
                // Same NS-only configuration as Campfire CaptureProcessing:
                // No echo reference, AGC, activation gate or additional
                // Campfire resampler/gain. Sonora's internal rate remains 32 kHz.
                let format = StreamConfig::new(SAMPLE_RATE, 1);
                Self::WebRtc(Box::new(
                    AudioProcessing::builder()
                        .config(Config {
                            noise_suppression: Some(sonora::config::NoiseSuppression {
                                level,
                                ..Default::default()
                            }),
                            ..Config::default()
                        })
                        .capture_config(format)
                        .render_config(format)
                        .build(),
                ))
            }
            "rnnoise" => {
                if rnnoise::Rnnoise::backend_name() == "AVX2/FMA" {
                    ensure!(
                        is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma"),
                        "RNNoise selected AVX2/FMA without OS support"
                    );
                }
                Self::Rnnoise(rnnoise::Rnnoise::new()?)
            }
            "deepfilter" => Self::DeepFilter(Box::new(deepfilter::DeepFilterNet::new(model)?)),
            _ => bail!("Unknown backend {name}"),
        })
    }

    fn process(
        &mut self,
        input: &[f32; FRAME_SAMPLES],
        output: &mut [f32; FRAME_SAMPLES],
    ) -> Result<()> {
        match self {
            Self::Bypass => output.copy_from_slice(input),
            Self::WebRtc(processor) => {
                let source =
                    input.map(|sample| (sample * 32768.0).round().clamp(-32768.0, 32767.0) as i16);
                let mut destination = [0i16; FRAME_SAMPLES];
                processor
                    .process_capture_i16(&source, &mut destination)
                    .map_err(|error| anyhow::anyhow!("Sonora capture failed: {error:?}"))?;
                for (destination, source) in output.iter_mut().zip(destination) {
                    *destination = f32::from(source) / 32768.0;
                }
            }
            Self::Rnnoise(processor) => {
                output.copy_from_slice(input);
                black_box(processor.process(output));
            }
            Self::DeepFilter(processor) => processor.process(input, output)?,
        }
        Ok(())
    }

    fn declared_delay_samples(&self) -> Option<usize> {
        match self {
            Self::Bypass => Some(0),
            Self::WebRtc(_) => None,
            Self::Rnnoise(_) => Some(rnnoise::EXPECTED_DELAY_SAMPLES),
            Self::DeepFilter(processor) => Some(processor.algorithmic_latency_samples()),
        }
    }

    fn processing_sample_rate(&self) -> usize {
        match self {
            Self::WebRtc(processor) => processor.proc_sample_rate_hz(),
            _ => SAMPLE_RATE as usize,
        }
    }
}

fn load_frames(path: &Path) -> Result<(Vec<[f32; FRAME_SAMPLES]>, usize)> {
    let mut reader = hound::WavReader::open(path)?;
    let specification = reader.spec();
    ensure!(
        specification.channels == 1
            && specification.sample_rate == SAMPLE_RATE
            && specification.bits_per_sample == 16
            && specification.sample_format == hound::SampleFormat::Int,
        "Expected PCM16 mono 48 kHz: {}",
        path.display()
    );
    let samples = reader
        .samples::<i16>()
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let count = samples.len();
    let frames = samples
        .chunks(FRAME_SAMPLES)
        .map(|samples| {
            let mut frame = [0.0; FRAME_SAMPLES];
            for (destination, &sample) in frame.iter_mut().zip(samples) {
                *destination = f32::from(sample) / 32768.0;
            }
            frame
        })
        .collect();
    Ok((frames, count))
}

fn save_output(path: &Path, samples: &[f32]) -> Result<()> {
    let mut writer = hound::WavWriter::create(
        path,
        hound::WavSpec {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )?;
    for &sample in samples {
        ensure!(sample.is_finite(), "Non-finite output");
        writer.write_sample(sample)?;
    }
    writer.finalize()?;
    Ok(())
}

#[derive(Serialize)]
struct QualityRun {
    case: String,
    source_samples: usize,
    output_samples: usize,
    initialization_ms: f64,
    processing_cpu_ms: f64,
    declared_delay_samples: Option<usize>,
    internal_processing_sample_rate: usize,
    peak_absolute_sample: f32,
}

fn quality(root: &Path, output: &Path, backend: &str, model: &Path, corpus: &Corpus) -> Result<()> {
    let mut records = Vec::new();
    for case in &corpus.cases {
        let (frames, source_samples) = load_frames(&root.join(&case.input.file))?;
        let start = Instant::now();
        let mut processor = Engine::new(backend, model)?;
        let initialization_ms = start.elapsed().as_secs_f64() * 1000.0;
        let declared_delay_samples = processor.declared_delay_samples();
        let internal_processing_sample_rate = processor.processing_sample_rate();
        let mut processed = Vec::with_capacity((frames.len() + FLUSH_FRAMES) * FRAME_SAMPLES);
        let zero = [0.0; FRAME_SAMPLES];
        let mut destination = zero;
        let before = resources::cpu_seconds()?;
        for frame in frames
            .iter()
            .chain(std::iter::repeat_n(&zero, FLUSH_FRAMES))
        {
            processor.process(frame, &mut destination)?;
            processed.extend_from_slice(&destination);
        }
        let processing_cpu_ms = (resources::cpu_seconds()? - before) * 1000.0;
        save_output(&output.join(format!("{}.wav", case.id)), &processed)?;
        records.push(QualityRun {
            case: case.id.clone(),
            source_samples,
            output_samples: processed.len(),
            initialization_ms,
            processing_cpu_ms,
            declared_delay_samples,
            internal_processing_sample_rate,
            peak_absolute_sample: processed
                .iter()
                .map(|sample| sample.abs())
                .fold(0.0, f32::max),
        });
        println!("{backend}: {} complete", case.id);
    }
    fs::write(
        output.join("execution.json"),
        serde_json::to_vec_pretty(&records)?,
    )?;
    Ok(())
}

#[derive(Serialize)]
struct Timing {
    workload: String,
    repetition: usize,
    audio_seconds: f64,
    cpu_seconds: f64,
    cpu_percent_of_one_core: f64,
    wall_seconds: f64,
    frame_median_us: f64,
    frame_p95_us: f64,
    frame_p99_us: f64,
    frame_max_us: f64,
    frames_over_10ms: usize,
    memory_after_warmup: resources::Memory,
}

fn timings(
    output: &Path,
    backend: &str,
    model: &Path,
    noisy: &[[f32; FRAME_SAMPLES]],
) -> Result<()> {
    // Touch measurement buffers before measuring the processor's working set.
    let mut durations = vec![1.0; TIMING_FRAMES];
    black_box(&mut durations);
    let silence = [[0.0; FRAME_SAMPLES]];
    let mut records = Vec::with_capacity(6);
    let memory_before = resources::memory()?;
    let start = Instant::now();
    let mut processor = Engine::new(backend, model)?;
    let initialization_ms = start.elapsed().as_secs_f64() * 1000.0;
    let declared_delay_samples = processor.declared_delay_samples();
    let memory_initialized = resources::memory()?;
    let mut destination = [0.0; FRAME_SAMPLES];
    for (workload, frames) in [("speech-noise", noisy), ("silence", silence.as_slice())] {
        // Warm the actual workload and exclude model preparation from steady state.
        for index in 0..200 {
            processor.process(&frames[index % frames.len()], &mut destination)?;
        }
        let memory_after_warmup = resources::memory()?;
        for repetition in 0..3 {
            let before_cpu = resources::cpu_seconds()?;
            let before_wall = Instant::now();
            for index in 0..TIMING_FRAMES {
                let frame = &frames[index % frames.len()];
                processor.process(black_box(frame), black_box(&mut destination))?;
                black_box(&destination);
            }
            let wall_seconds = before_wall.elapsed().as_secs_f64();
            let cpu_seconds = resources::cpu_seconds()? - before_cpu;
            // Separate latency pass: per-frame clocks must not inflate CPU load.
            for (index, duration) in durations.iter_mut().enumerate() {
                let frame = &frames[index % frames.len()];
                let started = Instant::now();
                processor.process(black_box(frame), black_box(&mut destination))?;
                *duration = started.elapsed().as_secs_f64() * 1_000_000.0;
                black_box(&destination);
            }
            let frames_over_10ms = durations
                .iter()
                .filter(|&&duration| duration > 10000.0)
                .count();
            durations.sort_unstable_by(f64::total_cmp);
            let percentile = |fraction: f64| {
                durations[((durations.len() - 1) as f64 * fraction).ceil() as usize]
            };
            let audio_seconds = durations.len() as f64 / 100.0;
            records.push(Timing {
                workload: workload.into(),
                repetition,
                audio_seconds,
                cpu_seconds,
                cpu_percent_of_one_core: 100.0 * cpu_seconds / audio_seconds,
                wall_seconds,
                frame_median_us: percentile(0.5),
                frame_p95_us: percentile(0.95),
                frame_p99_us: percentile(0.99),
                frame_max_us: *durations.last().unwrap(),
                frames_over_10ms,
                memory_after_warmup,
            });
        }
    }
    let report = serde_json::json!({"backend":backend,"os":env::consts::OS,"architecture":env::consts::ARCH,
        "sample_rate":SAMPLE_RATE,"internal_processing_sample_rate":processor.processing_sample_rate(),
        "frame_samples":FRAME_SAMPLES,"timing_frames_per_repetition":TIMING_FRAMES,"pinned_logical_cpu":2,
        "initialization_ms":initialization_ms,"declared_delay_samples":declared_delay_samples,
        "memory_before":memory_before,"memory_initialized":memory_initialized,"memory_final":resources::memory()?,
        "rnnoise_cpu_backend":rnnoise::Rnnoise::backend_name(),"rnnoise_state_bytes":rnnoise::Rnnoise::state_bytes(),
        "api_sample_format":if backend.starts_with("webrtc-") {"production i16 API"} else {"normalized f32 API"},
        "measurements":records,"scope":"Offline DSP adapter: separate aggregate CPU and per-frame latency passes; no devices, codec, transport, disk I/O or pacing sleeps"});
    fs::write(
        output.join("timing.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    println!("{backend}: timing complete");
    Ok(())
}

#[test]
#[ignore = "Offline comparison on public speech; explicit experiment paths required"]
fn compare_noise_suppression() -> Result<()> {
    resources::pin_cpu(2)?;
    let root =
        PathBuf::from(env::var_os("CAMPFIRE_NOISE_CORPUS").context("Set CAMPFIRE_NOISE_CORPUS")?);
    let backend = env::var("CAMPFIRE_NOISE_BACKEND").context("Set CAMPFIRE_NOISE_BACKEND")?;
    let mode = env::var("CAMPFIRE_NOISE_MODE").unwrap_or_else(|_| "quality".into());
    let output =
        PathBuf::from(env::var_os("CAMPFIRE_NOISE_OUTPUT").context("Set CAMPFIRE_NOISE_OUTPUT")?);
    let model = PathBuf::from(env::var_os("CAMPFIRE_DFN_MODEL").context("Set CAMPFIRE_DFN_MODEL")?);
    fs::create_dir_all(&output)?;
    let corpus: Corpus = serde_json::from_slice(&fs::read(root.join("manifest.json"))?)?;
    ensure!(!corpus.cases.is_empty(), "Empty corpus");
    match mode.as_str() {
        "quality" => quality(&root, &output, &backend, &model, &corpus)?,
        "timing" => {
            let case = corpus
                .cases
                .iter()
                .find(|case| case.id == "p226_rain_snr0")
                .context("Timing input missing")?;
            let (mut frames, _) = load_frames(&root.join(&case.input.file))?;
            // Corpus has a 1.5 s noise lead; only speech+noise enters the main timing workload.
            frames = frames[150..1150].to_vec();
            timings(&output, &backend, &model, &frames)?;
        }
        _ => bail!("Unknown mode {mode}"),
    }
    Ok(())
}
