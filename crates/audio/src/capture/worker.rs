use super::has_voice_level;
use crate::{
    AudioPacketSender, CaptureEffects,
    capture_processing::CaptureProcessing,
    echo::EchoReference,
    voice_activation::{ActivationGate, VoiceActivation},
    voice_codec::{self, FRAME_SAMPLES},
};
use anyhow::{Context, Result};
use crossbeam_channel::{Receiver, Sender, TrySendError};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

pub(super) const QUEUE_PACKETS: usize = 4;
const MAX_PACKET_AGE: Duration = Duration::from_millis(100);

#[derive(Clone)]
pub(super) struct CaptureControls {
    pub muted: Arc<AtomicBool>,
    pub deafened: Arc<AtomicBool>,
    pub generation: Arc<AtomicU64>,
    pub level: Arc<AtomicU32>,
    pub input_gain: Arc<AtomicU32>,
    pub voice_activation: Arc<AtomicU32>,
    pub speech_activity: Arc<AtomicBool>,
    pub input_clipped: Arc<AtomicBool>,
    pub capture_effects: Arc<AtomicU32>,
    pub error: Arc<Mutex<Option<String>>>,
}
impl CaptureControls {
    pub(super) fn silent(&self) -> bool {
        self.muted.load(Ordering::Acquire) || self.deafened.load(Ordering::Acquire)
    }
    fn report_error(&self, error: impl std::fmt::Display, stopped: &AtomicBool) {
        let mut slot = self
            .error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Audio drops the old callback, then clears this slot under the same
        // mutex. A check outside the lock could publish an old failure AFTER
        // that clear and incorrectly restart the newly installed healthy input.
        if !stopped.load(Ordering::Acquire) {
            slot.get_or_insert_with(|| format!("Обработка микрофона: {error}"));
        }
    }
}

pub(super) struct CapturedPacket {
    pub samples: [i16; FRAME_SAMPLES],
    pub capture_sequence: u64,
    pub generation: u64,
    pub capture_delay_ms: i32,
    pub captured_at: Instant,
}

#[derive(Default)]
pub(super) struct TestHooks {
    #[cfg(feature = "test-support")]
    pub pause_first_packet: Option<(Sender<()>, Receiver<()>)>,
}

#[cfg(feature = "test-support")]
struct Progress {
    pending: std::sync::atomic::AtomicUsize,
    changed: Sender<()>,
    observer: Receiver<()>,
}
#[cfg(feature = "test-support")]
impl Progress {
    fn new() -> Arc<Self> {
        let (changed, observer) = crossbeam_channel::bounded(1);
        Arc::new(Self {
            pending: std::sync::atomic::AtomicUsize::new(0),
            changed,
            observer,
        })
    }
    fn finished(&self) {
        self.pending.fetch_sub(1, Ordering::Release);
        let _ = self.changed.try_send(());
    }
}

pub(super) struct CaptureWorker {
    sender: Sender<CapturedPacket>,
    discard_receiver: Receiver<CapturedPacket>,
    stopped: Arc<AtomicBool>,
    #[cfg(feature = "test-support")]
    progress: Arc<Progress>,
}
impl CaptureWorker {
    pub(super) fn spawn(
        sender: Box<dyn AudioPacketSender>,
        controls: CaptureControls,
        echo_reference: Arc<EchoReference>,
        session: u64,
        hooks: TestHooks,
    ) -> Result<Self> {
        let (packets, receiver) = crossbeam_channel::bounded(QUEUE_PACKETS);
        let (ready_sender, ready_receiver) = crossbeam_channel::bounded(1);
        let stopped = Arc::new(AtomicBool::new(false));
        let worker_stopped = stopped.clone();
        let discard_receiver = receiver.clone();
        #[cfg(feature = "test-support")]
        let progress = Progress::new();
        #[cfg(feature = "test-support")]
        let worker_progress = progress.clone();
        std::thread::Builder::new()
            .name("campfire-microphone-dsp".into())
            .spawn(move || {
                // Every non-Send model is constructed, used and destroyed here.
                let initialized = std::cell::Cell::new(false);
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut state =
                        match WorkerState::new(sender, &controls, echo_reference, session) {
                            Ok(state) => {
                                if ready_sender.send(Ok(())).is_err() {
                                    return Ok(());
                                }
                                initialized.set(true);
                                state
                            }
                            Err(error) => {
                                let _ = ready_sender.send(Err(format!("{error:#}")));
                                return Err(error);
                            }
                        };
                    #[cfg(feature = "test-support")]
                    let mut hooks = hooks;
                    #[cfg(not(feature = "test-support"))]
                    let _ = hooks;
                    while !worker_stopped.load(Ordering::Acquire) {
                        state.synchronize_controls(&controls)?;
                        match receiver.recv_timeout(Duration::from_millis(20)) {
                            Ok(packet) => {
                                #[cfg(feature = "test-support")]
                                let pause_result = if let Some((started, release)) =
                                    hooks.pause_first_packet.take()
                                {
                                    let _ = started.try_send(());
                                    release
                                        .recv_timeout(Duration::from_secs(10))
                                        .context("Timed out waiting for fixture release")
                                } else {
                                    Ok(())
                                };
                                #[cfg(not(feature = "test-support"))]
                                let pause_result: Result<()> = Ok(());
                                let result = pause_result.and_then(|()| {
                                    state.process_packet(packet, &controls, &worker_stopped)
                                });
                                #[cfg(feature = "test-support")]
                                worker_progress.finished();
                                result?;
                            }
                            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                        }
                    }
                    Ok::<(), anyhow::Error>(())
                }));
                // Startup failure is returned by new(); it must not mark the
                // still-installed old microphone as failed during replacement.
                if initialized.get() && !worker_stopped.load(Ordering::Acquire) {
                    match result {
                        Ok(Err(error)) => {
                            controls.report_error(format!("{error:#}"), &worker_stopped)
                        }
                        Err(_) => controls
                            .report_error("поток обработки завершился с ошибкой", &worker_stopped),
                        Ok(Ok(())) => {}
                    }
                    controls.speech_activity.store(false, Ordering::Relaxed);
                }
                worker_stopped.store(true, Ordering::Release);
                #[cfg(feature = "test-support")]
                while receiver.try_recv().is_ok() {
                    worker_progress.finished();
                }
            })
            .context("Не удалось запустить обработку микрофона")?;
        match ready_receiver.recv_timeout(Duration::from_secs(30)) {
            Ok(Ok(())) => Ok(Self {
                sender: packets,
                discard_receiver,
                stopped,
                #[cfg(feature = "test-support")]
                progress,
            }),
            result => {
                stopped.store(true, Ordering::Release);
                let description = match result {
                    Ok(Err(error)) => error,
                    _ => "Поток обработки микрофона не подготовился".into(),
                };
                anyhow::bail!(description)
            }
        }
    }

    pub(super) fn enqueue(&self, mut packet: CapturedPacket) {
        if self.stopped.load(Ordering::Acquire) {
            return;
        }
        #[cfg(feature = "test-support")]
        self.progress.pending.fetch_add(1, Ordering::Release);
        // Single producer: after dropping one oldest frame the next try_send
        // has room. A concurrent consumer can only free additional slots.
        loop {
            match self.sender.try_send(packet) {
                Ok(()) => return,
                Err(TrySendError::Full(returned)) => {
                    packet = returned;
                    if self.discard_receiver.try_recv().is_ok() {
                        #[cfg(feature = "test-support")]
                        self.progress.finished();
                    }
                }
                Err(TrySendError::Disconnected(_)) => {
                    #[cfg(feature = "test-support")]
                    self.progress.finished();
                    return;
                }
            }
        }
    }

    pub(super) fn discard_pending(&self) {
        while self.discard_receiver.try_recv().is_ok() {
            #[cfg(feature = "test-support")]
            self.progress.finished();
        }
    }

    #[cfg(feature = "test-support")]
    pub(super) fn wait_idle(&self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.progress.pending.load(Ordering::Acquire) != 0 {
            anyhow::ensure!(
                !self.stopped.load(Ordering::Acquire),
                "Capture worker stopped"
            );
            let remaining = deadline.saturating_duration_since(Instant::now());
            anyhow::ensure!(!remaining.is_zero(), "Capture worker did not become idle");
            self.progress
                .observer
                .recv_timeout(remaining)
                .context("Wait for capture processing")?;
        }
        Ok(())
    }

    #[cfg(feature = "test-support")]
    pub(super) fn queued_packets(&self) -> usize {
        self.discard_receiver.len()
    }
}
impl Drop for CaptureWorker {
    fn drop(&mut self) {
        // CPAL may destroy its closure on a device thread. Never join there.
        self.stopped.store(true, Ordering::Release);
    }
}

struct WorkerState {
    processing: CaptureProcessing,
    encoder: voice_codec::VoiceEncoder,
    sender: Box<dyn AudioPacketSender>,
    activation_gate: ActivationGate,
    consecutive_active_frames: u8,
    expected_capture_sequence: Option<u64>,
    wire_sequence: u64,
    session: u64,
    generation: u64,
    silent: bool,
    effects: CaptureEffects,
}
impl WorkerState {
    fn new(
        sender: Box<dyn AudioPacketSender>,
        controls: &CaptureControls,
        echo_reference: Arc<EchoReference>,
        session: u64,
    ) -> Result<Self> {
        let effects = CaptureEffects::decode(controls.capture_effects.load(Ordering::Relaxed));
        Ok(Self {
            processing: CaptureProcessing::new(echo_reference, effects)?,
            encoder: voice_codec::VoiceEncoder::new()
                .context("Не удалось запустить кодировщик Opus")?,
            sender,
            activation_gate: ActivationGate::default(),
            consecutive_active_frames: 0,
            expected_capture_sequence: Some(0),
            wire_sequence: 0,
            session,
            generation: controls.generation.load(Ordering::Acquire),
            silent: controls.silent(),
            effects,
        })
    }
    fn clear_history(&mut self, controls: &CaptureControls) -> Result<()> {
        self.activation_gate.reset();
        self.consecutive_active_frames = 0;
        controls.speech_activity.store(false, Ordering::Relaxed);
        self.processing.clear_history()?;
        Ok(())
    }
    fn clear_after_capture_gap(&mut self, controls: &CaptureControls) -> Result<()> {
        self.clear_history(controls)?;
        // PLC may already have filled every missing sequence on the receiver.
        // Signal a new session explicitly so it also resets its Opus history.
        // Keep the wire sequence to account for the dropped capture packets.
        self.encoder =
            voice_codec::VoiceEncoder::new().context("Не удалось сбросить кодировщик Opus")?;
        self.session = self.session.wrapping_add(1);
        Ok(())
    }
    fn synchronize_controls(&mut self, controls: &CaptureControls) -> Result<()> {
        let generation = controls.generation.load(Ordering::Acquire);
        let silent = controls.silent();
        if generation != self.generation || silent != self.silent {
            self.generation = generation;
            self.silent = silent;
            self.expected_capture_sequence = None;
            self.clear_history(controls)?;
            // Opus retains lookahead/predictive audio too. Resetting just DSP
            // can replay pre-mute speech in the first resumed silent packet.
            // A new wire session makes the receiver reset its decoder without
            // interpreting this intentional interruption as packet loss.
            self.encoder = voice_codec::VoiceEncoder::new()
                .context("Не удалось сбросить кодировщик Opus после отключения микрофона")?;
            self.session = self.session.wrapping_add(1);
            self.wire_sequence = 0;
        }
        Ok(())
    }
    fn process_packet(
        &mut self,
        mut packet: CapturedPacket,
        controls: &CaptureControls,
        stopped: &AtomicBool,
    ) -> Result<()> {
        self.synchronize_controls(controls)?;
        if controls.silent()
            || packet.generation != self.generation
            || stopped.load(Ordering::Acquire)
        {
            return Ok(());
        }
        let skipped = self.expected_capture_sequence.map_or(0, |expected| {
            packet.capture_sequence.saturating_sub(expected)
        });
        self.expected_capture_sequence = Some(packet.capture_sequence.wrapping_add(1));
        if skipped > 0 {
            self.wire_sequence = self.wire_sequence.wrapping_add(skipped);
            self.clear_after_capture_gap(controls)?;
        }
        if packet.captured_at.elapsed() > MAX_PACKET_AGE {
            self.wire_sequence = self.wire_sequence.wrapping_add(1);
            self.clear_after_capture_gap(controls)?;
            return Ok(());
        }
        let effects = CaptureEffects::decode(controls.capture_effects.load(Ordering::Relaxed));
        if effects.noise_suppression.algorithm != self.effects.noise_suppression.algorithm
            || effects.noise_suppression.is_active() != self.effects.noise_suppression.is_active()
        {
            self.activation_gate.reset();
            self.consecutive_active_frames = 0;
            controls.speech_activity.store(false, Ordering::Relaxed);
            // CaptureProcessing owns model/APM history changes for this switch.
        }
        self.effects = effects;
        let queue_delay_ms = packet
            .captured_at
            .elapsed()
            .as_millis()
            .min(i32::MAX as u128) as i32;
        self.processing.process(
            &mut packet.samples,
            packet.capture_delay_ms.saturating_add(queue_delay_ms),
            effects,
        )?;
        if controls.silent()
            || packet.generation != controls.generation.load(Ordering::Acquire)
            || stopped.load(Ordering::Acquire)
        {
            self.synchronize_controls(controls)?;
            return Ok(());
        }
        if packet.captured_at.elapsed() > MAX_PACKET_AGE {
            self.wire_sequence = self.wire_sequence.wrapping_add(1);
            self.clear_after_capture_gap(controls)?;
            return Ok(());
        }
        let activation = VoiceActivation::decode(controls.voice_activation.load(Ordering::Relaxed));
        if !self
            .activation_gate
            .permits_packet(&packet.samples, activation)
        {
            self.consecutive_active_frames = 0;
            return Ok(());
        }
        if has_voice_level(&packet.samples) {
            self.consecutive_active_frames = self.consecutive_active_frames.saturating_add(1);
            if self.consecutive_active_frames >= 2 {
                controls.speech_activity.store(true, Ordering::Relaxed);
            }
        } else {
            self.consecutive_active_frames = 0;
        }
        let header = voice_codec::VoiceHeader {
            session: self.session,
            sequence: self.wire_sequence,
        };
        #[cfg(feature = "test-support")]
        crate::trace_voice(header, "captured");
        let encoded = self
            .encoder
            .encode(header, &packet.samples)
            .context("Не удалось закодировать голос")?;
        // Check after DSP/Opus too. The epoch catches a short mute/unmute while
        // processing even when the final mute flag has already returned false.
        if !controls.silent()
            && packet.generation == controls.generation.load(Ordering::Acquire)
            && !stopped.load(Ordering::Acquire)
        {
            self.wire_sequence = self.wire_sequence.wrapping_add(1);
            let _ = self.sender.try_send_packet(encoded);
        } else {
            self.synchronize_controls(controls)?;
        }
        Ok(())
    }
}
