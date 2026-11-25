use super::theme::accent_color;
use eframe::egui;

pub(crate) mod menu;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Panel {
    Rooms,
    Channels,
    Content,
    Members,
}

#[derive(Clone, Copy)]
pub(crate) enum Direction {
    Next,
    Previous,
}

impl Panel {
    fn anchor_id(self) -> egui::Id {
        egui::Id::new(("keyboard_panel", self))
    }

    pub(crate) fn anchor(self, response: &egui::Response) {
        response
            .ctx
            .data_mut(|data| data.insert_temp(self.anchor_id(), response.id));
    }

    pub(crate) fn heading(self, interface: &mut egui::Ui, title: egui::RichText) -> egui::Response {
        let response = interface.add(
            egui::Label::new(title)
                .truncate()
                .selectable(false)
                .sense(egui::Sense::focusable_noninteractive()),
        );
        self.anchor(&response);
        focus_outline(interface, &response, 4.0, accent_color());
        response
    }
}

pub(crate) fn cycle_panels(
    context: &egui::Context,
    direction: Direction,
    visible_panels: &[(Panel, egui::Rect)],
) {
    let anchors: Vec<_> = visible_panels
        .iter()
        .filter_map(|(panel, bounds)| {
            let anchor = context.data_mut(|data| data.get_temp::<egui::Id>(panel.anchor_id()))?;
            let response = context.read_response(anchor)?;
            response.enabled().then_some((response, bounds))
        })
        .collect();
    let count = anchors.len();
    if count == 0 {
        return;
    }
    let focused = context
        .memory(|memory| memory.focused())
        .and_then(|id| context.read_response(id));
    let current = focused.and_then(|response| {
        anchors
            .iter()
            .position(|(anchor, _)| anchor.id == response.id)
            .or_else(|| {
                anchors.iter().position(|(anchor, bounds)| {
                    anchor.layer_id == response.layer_id
                        && bounds.contains(response.interact_rect.center())
                })
            })
    });
    let next = match (current, direction) {
        (Some(index), Direction::Next) => (index + 1) % count,
        (Some(index), Direction::Previous) => (index + count - 1) % count,
        (None, Direction::Next) => 0,
        (None, Direction::Previous) => count - 1,
    };
    anchors[next].0.request_focus();
    context.request_repaint();
}

pub(crate) fn focus_outline(
    interface: &egui::Ui,
    response: &egui::Response,
    radius: f32,
    color: egui::Color32,
) {
    if response.has_focus() {
        interface.painter().rect_stroke(
            response.rect,
            radius,
            egui::Stroke::new(2.0, color),
            egui::StrokeKind::Inside,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_cycle_uses_the_current_widget_and_skips_hidden_panels() {
        let context = egui::Context::default();
        let draw = |direction, members_visible: bool, focus_channels_control: bool| {
            let mut focused_panel = None;
            let mut output = context.run_ui(egui::RawInput::default(), |interface| {
                let mut panels = Vec::new();
                let mut anchors = Vec::new();
                interface.horizontal(|interface| {
                    for panel in [
                        Panel::Rooms,
                        Panel::Channels,
                        Panel::Content,
                        Panel::Members,
                    ] {
                        if panel == Panel::Members && !members_visible {
                            continue;
                        }
                        let region = interface.vertical(|interface| {
                            let heading = panel.heading(interface, format!("{panel:?}").into());
                            let control = interface.button("Действие");
                            if panel == Panel::Channels && focus_channels_control {
                                control.request_focus();
                            }
                            heading.id
                        });
                        anchors.push((panel, region.inner));
                        panels.push((panel, region.response.rect));
                    }
                });
                cycle_panels(interface.ctx(), direction, &panels);
                let focused = interface.memory(|memory| memory.focused());
                focused_panel = anchors
                    .into_iter()
                    .find_map(|(panel, id)| (Some(id) == focused).then_some(panel));
            });
            output.textures_delta.clear();
            focused_panel
        };
        assert_eq!(draw(Direction::Next, true, false), Some(Panel::Rooms));
        assert_eq!(draw(Direction::Previous, true, false), Some(Panel::Members));
        assert_eq!(draw(Direction::Next, true, false), Some(Panel::Rooms));
        assert_eq!(draw(Direction::Next, false, true), Some(Panel::Content));
        assert_eq!(draw(Direction::Next, false, false), Some(Panel::Rooms));
    }
}
