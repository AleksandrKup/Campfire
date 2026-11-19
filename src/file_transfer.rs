use std::{
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

#[derive(Clone, Debug, PartialEq)]
pub enum TransferPhase {
    Waiting,
    Receiving,
    Saving,
    Complete,
    Cancelled,
    Failed(String),
}
pub enum VerificationStatus {
    Checking,
    Valid { checked_at: u64 },
    Failed(String),
}
pub fn verification_button(
    interface: &mut eframe::egui::Ui,
    status: Option<&VerificationStatus>,
) -> bool {
    match status {
        Some(VerificationStatus::Checking) => {
            interface.horizontal(|interface| {
                interface.spinner();
                interface.small("Проверяем SHA-256…");
            });
            return false;
        }
        Some(VerificationStatus::Valid { checked_at }) => {
            let time =
                crate::message_time::format_message_time(*checked_at, jiff::tz::TimeZone::system());
            interface.colored_label(crate::ui_bits::GREEN, format!("Хеш совпал · {time}"))
                .on_hover_text("Результат относится к моменту проверки. После изменения файла проверьте его ещё раз.");
        }
        Some(VerificationStatus::Failed(error)) => {
            interface.colored_label(crate::ui_bits::RED, error);
        }
        None => {}
    }
    interface
        .small_button(if status.is_some() {
            "Проверить ещё раз"
        } else {
            "Проверить целостность"
        })
        .clicked()
}
impl TransferPhase {
    fn cancellable(&self) -> bool {
        matches!(self, Self::Waiting | Self::Receiving)
    }
    pub fn active(&self) -> bool {
        self.cancellable() || matches!(self, Self::Saving)
    }
    fn label(&self) -> &str {
        match self {
            Self::Waiting => "Подключаемся к отправителю…",
            Self::Receiving => "Скачивание",
            Self::Saving => "Сохраняем проверенный файл…",
            Self::Complete => "Файл скачан",
            Self::Cancelled => "Скачивание отменено",
            Self::Failed(error) => error,
        }
    }
}
struct TransferState {
    phase: TransferPhase,
    finished: Option<Instant>,
}
pub struct TransferProgress {
    total: u64,
    received: AtomicU64,
    started: Instant,
    state: Mutex<TransferState>,
    cancellation: tokio::sync::watch::Sender<bool>,
}
pub struct TransferSnapshot {
    pub phase: TransferPhase,
    pub received: u64,
    pub total: u64,
    pub bytes_per_second: f64,
}
#[derive(Debug)]
struct TransferCancelled;
impl std::fmt::Display for TransferCancelled {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Скачивание отменено")
    }
}
impl std::error::Error for TransferCancelled {}
pub fn cancellation_error() -> anyhow::Error {
    anyhow::Error::new(TransferCancelled)
}
impl TransferProgress {
    pub fn new(total: u64) -> Self {
        let (cancellation, _) = tokio::sync::watch::channel(false);
        Self {
            total,
            received: AtomicU64::new(0),
            started: Instant::now(),
            state: Mutex::new(TransferState {
                phase: TransferPhase::Waiting,
                finished: None,
            }),
            cancellation,
        }
    }
    pub fn snapshot(&self) -> TransferSnapshot {
        let state = self.state.lock().unwrap();
        let received = self.received.load(Ordering::Relaxed);
        let elapsed = state
            .finished
            .unwrap_or_else(Instant::now)
            .saturating_duration_since(self.started)
            .as_secs_f64();
        TransferSnapshot {
            phase: state.phase.clone(),
            received,
            total: self.total,
            bytes_per_second: if elapsed > 0.0 {
                received as f64 / elapsed
            } else {
                0.0
            },
        }
    }
    pub fn cancel(&self) {
        let state = self.state.lock().unwrap();
        if state.phase.cancellable() {
            self.cancellation.send_replace(true);
        }
    }
    pub async fn cancelled(&self) {
        let mut cancellation = self.cancellation.subscribe();
        let _ = cancellation.wait_for(|cancelled| *cancelled).await;
    }
    pub fn receiving(&self) {
        self.state.lock().unwrap().phase = TransferPhase::Receiving;
    }
    pub fn advance(&self, bytes: usize) {
        self.received.fetch_add(bytes as u64, Ordering::Relaxed);
    }
    pub fn begin_saving(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        if *self.cancellation.borrow() {
            return false;
        }
        state.phase = TransferPhase::Saving;
        true
    }
    pub fn complete(&self) {
        self.finish(TransferPhase::Complete);
    }
    pub fn fail(&self, error: &anyhow::Error) {
        let phase = if error.is::<TransferCancelled>() {
            TransferPhase::Cancelled
        } else {
            TransferPhase::Failed(format!("{error:#}"))
        };
        self.finish(phase);
    }
    fn finish(&self, phase: TransferPhase) {
        let mut state = self.state.lock().unwrap();
        state.phase = phase;
        state.finished = Some(Instant::now());
    }
}

pub fn download_button(
    interface: &mut eframe::egui::Ui,
    progress: Option<&std::sync::Arc<TransferProgress>>,
) -> bool {
    let Some(progress) = progress else {
        return interface.button("Скачать").clicked();
    };
    let snapshot = progress.snapshot();
    interface.label(snapshot.phase.label());
    if snapshot.phase.active() {
        let fraction = if snapshot.total > 0 {
            snapshot.received as f64 / snapshot.total as f64
        } else {
            0.0
        };
        interface.add(
            eframe::egui::ProgressBar::new(fraction.clamp(0.0, 1.0) as f32).text(format!(
                "{} / {}",
                format_bytes(snapshot.received),
                format_bytes(snapshot.total)
            )),
        );
        interface.small(format!(
            "Средняя скорость: {}/с",
            format_bytes(snapshot.bytes_per_second as u64)
        ));
        if snapshot.phase.cancellable() && interface.small_button("Отменить скачивание").clicked()
        {
            progress.cancel();
        }
        false
    } else {
        matches!(
            snapshot.phase,
            TransferPhase::Cancelled | TransferPhase::Failed(_)
        ) && interface.small_button("Повторить скачивание").clicked()
    }
}
fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.2} ГБ", bytes as f64 / 1_073_741_824.0)
    } else if bytes >= 1_048_576 {
        format!("{:.2} МБ", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.1} КБ", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} Б")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_cannot_report_a_committed_file_as_cancelled() {
        let cancelled = TransferProgress::new(10);
        cancelled.cancel();
        assert!(!cancelled.begin_saving());
        cancelled.fail(&cancellation_error());
        assert_eq!(cancelled.snapshot().phase, TransferPhase::Cancelled);
        cancelled.fail(&anyhow::anyhow!("Temporary file cleanup failed"));
        assert!(matches!(
            cancelled.snapshot().phase,
            TransferPhase::Failed(_)
        ));
        let saved = TransferProgress::new(10);
        saved.advance(10);
        assert!(saved.begin_saving());
        saved.cancel();
        assert!(!*saved.cancellation.borrow());
        saved.complete();
        saved.cancel();
        let first = saved.snapshot();
        let second = saved.snapshot();
        assert_eq!(first.phase, TransferPhase::Complete);
        assert_eq!(first.received, 10);
        assert_eq!(first.bytes_per_second, second.bytes_per_second);
    }
}
