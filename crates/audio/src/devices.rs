use super::voice_output::VoiceOutputRate;
use anyhow::{Context, Result, bail};
use campfire_application::devices::{AudioDevice, AudioDevices};
use cpal::{
    InputCallbackInfo, OutputCallbackInfo, SampleFormat, Stream,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use super::Audio;
use super::capture::MicrophonePacketizer;
use super::echo::{EchoReference, EchoRender};
use super::playback::{Mixer, MixerControl, OutputMixer};
pub(super) struct PreparedOutput {
    pub(super) stream: Stream,
    pub(super) enabled: Arc<AtomicBool>,
}
impl PreparedOutput {
    pub(super) fn prepare(
        output_id: &str,
        mixer: Mixer,
        control: Arc<MixerControl>,
        voice_inbox: super::voice_inbox::VoiceInbox,
        deafened: Arc<AtomicBool>,
        echo_reference: Arc<EchoReference>,
        error_sender: &std::sync::mpsc::Sender<String>,
    ) -> Result<Self> {
        let host = cpal::default_host();
        let output = if output_id.is_empty() {
            host.default_output_device()
        } else {
            host.device_by_id(&output_id.parse()?)
        }
        .context("Наушники или колонки не найдены")?;
        let config = output.default_output_config()?;
        let sender = error_sender.clone();
        let enabled = Arc::new(AtomicBool::new(false));
        let mut playback = OutputMixer {
            limiter: super::limiter::PeakLimiter::new(config.sample_rate()),
            enabled: enabled.clone(),
            mixer,
            control,
            voice_inbox,
            pending_voice_batch: Default::default(),
            pending_screen_batch: Default::default(),
            deafened: deafened.clone(),
            output_rate: VoiceOutputRate::new(config.sample_rate()),
            channels: config.channels() as usize,
            echo_render: Some(EchoRender::new(echo_reference, config.sample_rate())),
        };
        let error = move |error: cpal::Error| {
            if error.kind() != cpal::ErrorKind::Xrun {
                let _ =
                    sender.send("Не удалось воспроизвести звук. Проверь устройство вывода".into());
            }
        };
        let stream = match config.sample_format() {
            SampleFormat::F32 => output.build_output_stream(
                config.config(),
                move |data: &mut [f32], info: &OutputCallbackInfo| {
                    playback.render_output(data, playback_delay(info), |sample| sample)
                },
                error,
                None,
            )?,
            SampleFormat::I16 => output.build_output_stream(
                config.config(),
                move |data: &mut [i16], info: &OutputCallbackInfo| {
                    playback.render_output(data, playback_delay(info), |sample| {
                        (sample * 32767.0) as i16
                    })
                },
                error,
                None,
            )?,
            SampleFormat::U16 => output.build_output_stream(
                config.config(),
                move |data: &mut [u16], info: &OutputCallbackInfo| {
                    playback.render_output(data, playback_delay(info), |sample| {
                        ((sample + 1.0) * 32767.5) as u16
                    })
                },
                error,
                None,
            )?,
            _ => bail!("Формат устройства вывода пока не поддерживается"),
        };
        Ok(Self { stream, enabled })
    }
    pub(super) fn start(&self) -> Result<()> {
        self.enabled.store(true, Ordering::Relaxed);
        if let Err(error) = self.stream.play() {
            self.enabled.store(false, Ordering::Relaxed);
            return Err(error.into());
        }
        Ok(())
    }
    pub(super) fn pause(&self) {
        self.enabled.store(false, Ordering::Relaxed);
        let _ = self.stream.pause();
    }
}
impl Audio {
    pub(super) fn prepare_microphone(
        &self,
        sender: impl super::AudioPacketSender,
        input_id: &str,
    ) -> Result<Stream> {
        let host = cpal::default_host();
        let input = if input_id.is_empty() {
            host.default_input_device()
        } else {
            host.device_by_id(&input_id.parse()?)
        }
        .context("Микрофон не найден")?;
        let config = input.default_input_config()?;
        let mut capture = MicrophonePacketizer::new(
            self,
            sender,
            config.sample_rate(),
            config.channels() as usize,
        )?;
        let sender = self.error_sender.clone();
        let error = move |error: cpal::Error| {
            if error.kind() != cpal::ErrorKind::Xrun {
                let _ = sender.send("Микрофон недоступен. Проверь подключение устройства".into());
            }
        };
        let stream = match config.sample_format() {
            SampleFormat::F32 => input.build_input_stream(
                config.config(),
                move |data: &[f32], info: &InputCallbackInfo| {
                    capture.packetize_input(data, capture_delay(info), |sample| sample)
                },
                error,
                None,
            )?,
            SampleFormat::I16 => input.build_input_stream(
                config.config(),
                move |data: &[i16], info: &InputCallbackInfo| {
                    capture.packetize_input(data, capture_delay(info), |sample| {
                        sample as f32 / 32768.0
                    })
                },
                error,
                None,
            )?,
            SampleFormat::U16 => input.build_input_stream(
                config.config(),
                move |data: &[u16], info: &InputCallbackInfo| {
                    capture.packetize_input(data, capture_delay(info), |sample| {
                        (sample as f32 - 32768.0) / 32768.0
                    })
                },
                error,
                None,
            )?,
            _ => bail!("Формат микрофона пока не поддерживается"),
        };
        Ok(stream)
    }
}

fn playback_delay(info: &OutputCallbackInfo) -> i32 {
    let timestamps = info.timestamp();
    timestamps
        .playback
        .duration_since(timestamps.callback)
        .as_millis()
        .min(500) as i32
}

fn capture_delay(info: &InputCallbackInfo) -> i32 {
    let timestamps = info.timestamp();
    timestamps
        .callback
        .duration_since(timestamps.capture)
        .as_millis()
        .min(500) as i32
}
/// Returns the input and output devices exposed by the platform audio host.
pub fn devices() -> AudioDevices {
    let host = cpal::default_host();
    let inputs = host
        .input_devices()
        .map(|available_devices| {
            available_devices
                .filter_map(|device| {
                    Some(AudioDevice {
                        id: device.id().ok()?.to_string(),
                        name: device.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let outputs = host
        .output_devices()
        .map(|available_devices| {
            available_devices
                .filter_map(|device| {
                    Some(AudioDevice {
                        id: device.id().ok()?.to_string(),
                        name: device.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    AudioDevices { inputs, outputs }
}
