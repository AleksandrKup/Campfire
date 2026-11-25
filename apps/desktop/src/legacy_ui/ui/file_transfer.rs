use crate::localization::tr;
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
                interface.small(tr!(checking_sha_256));
            });
            return false;
        }
        Some(VerificationStatus::Valid { checked_at }) => {
            let time = crate::ui::message_time::format_message_time(
                *checked_at,
                jiff::tz::TimeZone::system(),
            );
            interface
                .colored_label(
                    crate::ui::theme::success_color(),
                    tr!(hash_matched, time = time),
                )
                .on_hover_text(tr!(the_result_applies_at_the_time_of_verification_verify));
        }
        Some(VerificationStatus::Failed(error)) => {
            interface.colored_label(crate::ui::theme::danger_color(), error);
        }
        None => {}
    }
    interface
        .small_button(if status.is_some() {
            tr!(verify_again)
        } else {
            tr!(verify_integrity)
        })
        .clicked()
}
impl TransferPhase {
    fn label(&self, uploading: bool) -> &str {
        match self {
            Self::Waiting if uploading => tr!(preparing_file_for_transfer),
            Self::Waiting => tr!(connecting_to_sender),
            Self::Receiving => tr!(downloading),
            Self::Saving => tr!(saving_verified_file),
            Self::Sending => tr!(sending_file),
            Self::Confirming => tr!(waiting_for_transfer_confirmation),
            Self::Complete if uploading => tr!(data_sent),
            Self::Complete => tr!(file_downloaded),
            Self::Cancelled if uploading => tr!(upload_canceled),
            Self::Cancelled => tr!(download_canceled),
            Self::Failed(error) => error,
        }
    }
}
pub fn download_button(
    interface: &mut eframe::egui::Ui,
    progress: Option<&std::sync::Arc<TransferProgress>>,
) -> bool {
    let Some(progress) = progress else {
        return interface.button(tr!(download)).clicked();
    };
    let snapshot = progress.snapshot();
    interface.label(snapshot.phase.label(false));
    if snapshot.phase.active() {
        if snapshot.resumed > 0 {
            interface.small(tr!(resuming_already_saved, format_bytes(snapshot.resumed)));
        }
        draw_progress(interface, &snapshot);
        if snapshot.phase.cancellable() && interface.small_button(tr!(cancel_download)).clicked() {
            progress.cancel();
        }
        false
    } else {
        matches!(
            snapshot.phase,
            TransferPhase::Cancelled | TransferPhase::Failed(_)
        ) && interface
            .small_button(tr!(retry_or_resume))
            .on_hover_text(tr!(
                interrupted_downloads_can_resume_from_the_saved_part_canceling
            ))
            .clicked()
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
            .map_or(tr!(member_left), |member| member.name.as_str());
        let snapshot = upload.progress.snapshot();
        interface.push_id(std::sync::Arc::as_ptr(&upload.progress), |interface| {
            interface.small(format!("{peer_name} · {}", snapshot.phase.label(true)));
            if snapshot.phase.active() {
                draw_progress(interface, &snapshot);
                if snapshot.phase.cancellable()
                    && interface.small_button(tr!(cancel_upload)).clicked()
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
    interface.small(tr!(
        average_speed_s,
        format_bytes(snapshot.bytes_per_second as u64)
    ));
}
pub(crate) fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        tr!(gb, bytes as f64 / 1_073_741_824.0)
    } else if bytes >= 1_048_576 {
        tr!(mb, bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        tr!(kb, bytes as f64 / 1024.0)
    } else {
        tr!(b_2, bytes = bytes)
    }
}
