use crate::networking::files::progress::{TransferPhase, TransferProgress};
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
            let time = crate::ui::message_time::format_message_time(
                *checked_at,
                jiff::tz::TimeZone::system(),
            );
            interface.colored_label(crate::ui::theme::success_color(), format!("Хеш совпал · {time}"))
                .on_hover_text("Результат относится к моменту проверки. После изменения файла проверьте его ещё раз.");
        }
        Some(VerificationStatus::Failed(error)) => {
            interface.colored_label(crate::ui::theme::danger_color(), error);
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
        if snapshot.resumed > 0 {
            interface.small(format!(
                "Докачка: ранее сохранено {}",
                format_bytes(snapshot.resumed)
            ));
        }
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
        ) && interface.small_button("Повторить / докачать").on_hover_text("После обрыва сохранённая часть используется повторно. Явная отмена удаляет частичную копию; старый отправитель начнёт передачу заново.").clicked()
    }
}
pub(crate) fn format_bytes(bytes: u64) -> String {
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
