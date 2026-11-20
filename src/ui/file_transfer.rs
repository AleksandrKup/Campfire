use crate::networking::{
    files::{
        progress::{TransferPhase, TransferProgress, TransferSnapshot},
        uploads::Upload,
    },
    room::Member,
};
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
    fn label(&self, uploading: bool) -> &str {
        match self {
            Self::Waiting if uploading => "Готовим файл к передаче…",
            Self::Waiting => "Подключаемся к отправителю…",
            Self::Receiving => "Скачивание",
            Self::Saving => "Сохраняем проверенный файл…",
            Self::Sending => "Передаём файл",
            Self::Confirming => "Ждём подтверждения передачи…",
            Self::Complete if uploading => "Данные переданы",
            Self::Complete => "Файл скачан",
            Self::Cancelled if uploading => "Отправка отменена",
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
    interface.label(snapshot.phase.label(false));
    if snapshot.phase.active() {
        if snapshot.resumed > 0 {
            interface.small(format!(
                "Докачка: ранее сохранено {}",
                format_bytes(snapshot.resumed)
            ));
        }
        draw_progress(interface, &snapshot);
        if snapshot.phase.cancellable() && interface.small_button("Отменить скачивание").clicked()
        {
            progress.cancel();
        }
        false
    } else {
        matches!(
            snapshot.phase,
            TransferPhase::Cancelled | TransferPhase::Failed(_)
        ) && interface.small_button("Повторить / докачать").on_hover_text("После обрыва сохранённая часть используется повторно. Явная отмена удаляет частичную копию.").clicked()
    }
}

pub(crate) fn show_uploads(
    interface: &mut eframe::egui::Ui,
    uploads: &[Upload],
    members: &[Member],
) {
    for upload in uploads {
        let peer_name = members
            .iter()
            .find(|member| member.address.id.to_string() == upload.peer_id)
            .map_or("Участник вышел", |member| member.name.as_str());
        let snapshot = upload.progress.snapshot();
        interface.push_id(std::sync::Arc::as_ptr(&upload.progress), |interface| {
            interface.small(format!("{peer_name} · {}", snapshot.phase.label(true)));
            if snapshot.phase.active() {
                draw_progress(interface, &snapshot);
                if snapshot.phase.cancellable()
                    && interface.small_button("Отменить отправку").clicked()
                {
                    upload.progress.cancel();
                }
            }
        });
    }
}

fn draw_progress(interface: &mut eframe::egui::Ui, snapshot: &TransferSnapshot) {
    let fraction = if snapshot.total == 0 {
        0.0
    } else {
        snapshot.transferred as f64 / snapshot.total as f64
    };
    interface.add(
        eframe::egui::ProgressBar::new(fraction.clamp(0.0, 1.0) as f32).text(format!(
            "{} / {}",
            format_bytes(snapshot.transferred),
            format_bytes(snapshot.total)
        )),
    );
    interface.small(format!(
        "Средняя скорость: {}/с",
        format_bytes(snapshot.bytes_per_second as u64)
    ));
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
