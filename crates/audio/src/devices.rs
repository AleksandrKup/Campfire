use super::voice_output::VoiceOutputRate;
use anyhow::{Context, Result, bail};
use campfire_application::devices::AudioDevices;
use cpal::{
    Device, Host, InputCallbackInfo, OutputCallbackInfo, SampleFormat, Stream,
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

#[cfg(target_os = "linux")]
#[path = "devices/linux.rs"]
mod linux;

// The driver may invoke the output callback before play() returns. A staged
// device must produce silence until the entire selection is committed.
fn start_output<E>(
    enabled: &AtomicBool,
    health: &super::device_recovery::DeviceHealth,
    play: impl FnOnce() -> Result<(), E>,
) -> Result<(), E> {
    enabled.store(false, Ordering::Release);
    play().inspect_err(|_| health.fail())
}

pub(super) struct PreparedOutput {
    stream: Stream,
    pub(super) enabled: Arc<AtomicBool>,
    pub(super) health: Arc<super::device_recovery::DeviceHealth>,
}
impl PreparedOutput {
    pub(super) fn prepare(
        output_id: &str,
        mixer: Mixer,
        control: Arc<MixerControl>,
        voice_inbox: super::voice_inbox::VoiceInbox,
        deafened: Arc<AtomicBool>,
        echo_reference: Arc<EchoReference>,
    ) -> Result<Self> {
        let output = find_device(output_id, Host::default_output_device)?
            .context("Наушники или колонки не найдены")?;
        let config = output.default_output_config()?;
        let health = Arc::new(super::device_recovery::DeviceHealth::default());
        let callback_health = health.clone();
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
                callback_health.fail();
            }
        };
        let stream = match stream_format(&output, config.sample_format()) {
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
        Ok(Self {
            stream,
            enabled,
            health,
        })
    }
    pub(super) fn start_silent(&self) -> Result<()> {
        start_output(&self.enabled, &self.health, || self.stream.play())?;
        Ok(())
    }
    pub(super) fn enable(&self) {
        self.enabled.store(true, Ordering::Release);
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
        health: Arc<super::device_recovery::DeviceHealth>,
        muted: Arc<AtomicBool>,
    ) -> Result<Stream> {
        let input =
            find_device(input_id, Host::default_input_device)?.context("Микрофон не найден")?;
        let config = input.default_input_config()?;
        let mut capture = MicrophonePacketizer::new(
            self,
            muted,
            sender,
            config.sample_rate(),
            config.channels() as usize,
        )?;
        let error = move |error: cpal::Error| {
            if error.kind() != cpal::ErrorKind::Xrun {
                health.fail();
            }
        };
        let stream = match stream_format(&input, config.sample_format()) {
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

fn find_device(id: &str, system_default: fn(&Host) -> Option<Device>) -> Result<Option<Device>> {
    if id.is_empty() {
        return Ok(system_default(&cpal::default_host()));
    }
    // The stored ID includes its host, so earlier ALSA selections can still be opened.
    let id: cpal::DeviceId = id.parse()?;
    Ok(cpal::host_from_id(id.host())?.device_by_id(&id))
}

fn stream_format(_device: &Device, native_format: SampleFormat) -> SampleFormat {
    #[cfg(target_os = "linux")]
    if matches!(
        _device.as_inner(),
        cpal::platform::DeviceInner::PulseAudio(_)
    ) {
        // The server negotiates sample conversion, including for 24- and 32-bit endpoints.
        return SampleFormat::F32;
    }
    native_format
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

/// Scans the platform audio catalog on the caller's worker thread.
pub fn devices() -> Result<AudioDevices> {
    #[cfg(target_os = "linux")]
    return linux::devices();
    #[cfg(not(target_os = "linux"))]
    cpal_devices(&cpal::default_host(), |_| true)
}

fn cpal_devices(host: &Host, include: impl Fn(&cpal::DeviceId) -> bool) -> Result<AudioDevices> {
    use campfire_application::devices::AudioDevice;

    let mut catalog = AudioDevices::default();
    for device in host.devices()? {
        let Ok(id) = device.id() else { continue };
        if !include(&id) {
            continue;
        }
        let input = device.supports_input();
        let output = device.supports_output();
        if !input && !output {
            continue;
        }
        let id = id.to_string();
        let name = device.to_string();
        if input && output {
            catalog.inputs.push(AudioDevice {
                id: id.clone(),
                name: name.clone(),
            });
        }
        let devices = if output {
            &mut catalog.outputs
        } else {
            &mut catalog.inputs
        };
        devices.push(AudioDevice { id, name });
    }
    Ok(catalog)
}

#[cfg(test)]
#[test]
fn staged_output_is_silent_during_start_and_after_an_aborted_selection() {
    use super::device_recovery::{DeviceHealth, Retry};
    use std::time::{Duration, Instant};

    let enabled = AtomicBool::new(false);
    let failed = DeviceHealth::default();
    assert!(start_output(&enabled, &failed, || Err(())).is_err());
    assert!(!enabled.load(Ordering::Acquire));
    assert!(failed.failed());
    assert!(failed.take_notice());
    assert!(!failed.take_notice());
    let now = Instant::now();
    let mut retry = Retry::default();
    assert!(!retry.due(failed.failed(), now));
    assert!(retry.due(failed.failed(), now + Duration::from_secs(1)));
    let restored = DeviceHealth::default();
    start_output(&enabled, &restored, || {
        assert!(!enabled.load(Ordering::Acquire));
        Ok::<_, ()>(())
    })
    .unwrap();
    assert!(!enabled.load(Ordering::Acquire));
    assert!(!restored.failed());
}
