use crate::localization::tr;
use eframe::egui::{self, Color32};

pub(crate) fn frame() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_rgb(67, 49, 35))
        .inner_margin(8)
}

pub(crate) fn right_aligned_row<R>(
    interface: &mut egui::Ui,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    interface
        .horizontal(|interface| {
            interface
                .with_layout(egui::Layout::right_to_left(egui::Align::Center), content)
                .inner
        })
        .inner
}

pub(crate) fn show(interface: &mut egui::Ui, status: &str) -> bool {
    frame()
        .show(interface, |interface| {
            right_aligned_row(interface, |interface| {
                let close = interface.small_button(tr!(close)).clicked();
                interface.add(egui::Label::new(status).wrap());
                close
            })
        })
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_status_and_update_banners_share_the_same_height_and_right_alignment() {
        let context = egui::Context::default();
        let mut output = context.run_ui(egui::RawInput::default(), |interface| {
            interface.set_width(650.0);
            let top = interface.cursor().min.y;
            assert!(!show(interface, "Друг добавлен"));
            let second_top = interface.cursor().min.y;
            frame().show(interface, |interface| {
                interface.set_width(interface.available_width());
                let right = interface.max_rect().right();
                right_aligned_row(interface, |interface| {
                    let close = interface.small_button(tr!(close));
                    let link = interface.link("Обновить и перезапустить");
                    let label = interface.add(egui::Label::new("Доступен выпуск №32.").wrap());
                    assert!((close.rect.right() - right).abs() <= 1.0);
                    assert!(link.rect.right() <= close.rect.left());
                    assert!(label.rect.right() <= link.rect.left());
                });
            });
            let height = interface.cursor().min.y - second_top;
            assert!((height - (second_top - top)).abs() <= 1.0);
            assert!(height < 55.0, "Unexpected banner height: {height}");
        });
        output.textures_delta.clear();
    }

    #[test]
    fn long_notices_fit_a_narrow_panel_without_taking_its_remaining_height() {
        let context = egui::Context::default();
        let mut output = context.run_ui(egui::RawInput::default(), |interface| {
            interface.set_width(300.0);
            let top = interface.cursor().min.y;
            assert!(!show(interface, "Входящее соединение: срок приглашения истёк. Попросите создателя выдать новое приглашение."));
            let height = interface.cursor().min.y - top;
            assert!(height > 30.0 && height < 140.0, "Unexpected banner height: {height}");
            assert!(interface.min_rect().width() <= 301.0);
        });
        output.textures_delta.clear();
    }
}
