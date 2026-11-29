use crate::localization::tr;
use eframe::egui::{self, Color32};

pub(crate) fn frame() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_rgb(67, 49, 35))
        .inner_margin(8)
}

pub(crate) fn show(interface: &mut egui::Ui, status: &str) -> bool {
    frame()
        .show(interface, |interface| {
            interface
                .horizontal(|interface| {
                    interface
                        .with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |interface| {
                                let close = interface.small_button(tr!(close)).clicked();
                                interface.add(egui::Label::new(status).wrap());
                                close
                            },
                        )
                        .inner
                })
                .inner
        })
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;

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
