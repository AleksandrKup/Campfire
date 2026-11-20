use crate::{
    call_states::CallTarget,
    ui::{controls, message_time, theme},
};
use eframe::egui::{self, RichText};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

const MAX_MISSED_CALLS: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissedReason {
    Expired,
    CallerEnded,
    Disconnected,
}

impl MissedReason {
    fn label(self) -> &'static str {
        match self {
            Self::Expired => "Время ожидания истекло",
            Self::CallerEnded => "Собеседник завершил звонок",
            Self::Disconnected => "Соединение прервалось",
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct MissedCall {
    target: CallTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    call_id: Option<String>,
    name: String,
    timestamp: u64,
    reason: MissedReason,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MissedCalls(VecDeque<MissedCall>);

impl MissedCalls {
    pub fn truncate(&mut self) {
        self.0.truncate(MAX_MISSED_CALLS);
    }

    pub fn contains(&self, target: &CallTarget, call_id: &str) -> bool {
        self.0
            .iter()
            .any(|call| &call.target == target && call.call_id.as_deref() == Some(call_id))
    }

    pub fn record(
        &mut self,
        target: &CallTarget,
        call_id: Option<&str>,
        name: &str,
        timestamp: u64,
        reason: MissedReason,
    ) -> bool {
        if call_id.is_some_and(|call_id| self.contains(target, call_id)) {
            return false;
        }
        self.0.push_front(MissedCall {
            target: target.clone(),
            call_id: call_id.map(ToOwned::to_owned),
            name: name
                .trim()
                .chars()
                .filter(|character| !character.is_control())
                .take(40)
                .collect(),
            timestamp,
            reason,
        });
        self.truncate();
        true
    }

    pub fn show(&self, context: &egui::Context) -> bool {
        let width = (context.content_rect().width() - 80.0).clamp(250.0, 490.0);
        let time_zone = jiff::tz::TimeZone::system();
        let modal = egui::Modal::new(egui::Id::new("missed_calls"))
            .frame(
                egui::Frame::new()
                    .fill(theme::background_color())
                    .corner_radius(14)
                    .inner_margin(20),
            )
            .show(context, |interface| {
                interface.set_width(width);
                interface.heading("Пропущенные звонки");
                if self.0.is_empty() {
                    interface.label(
                        RichText::new("Пропущенных звонков пока нет")
                            .color(theme::muted_text_color()),
                    );
                } else {
                    egui::ScrollArea::vertical()
                        .max_height(350.0)
                        .show(interface, |interface| {
                            for call in &self.0 {
                                let name = if call.name.is_empty() {
                                    "Участник"
                                } else {
                                    &call.name
                                };
                                interface.horizontal_wrapped(|interface| {
                                    interface.label(RichText::new(name).strong());
                                    interface.label(
                                        RichText::new(message_time::format_local_date_time(
                                            call.timestamp,
                                            time_zone.clone(),
                                        ))
                                        .size(12.0)
                                        .color(theme::muted_text_color()),
                                    );
                                });
                                let source = match call.target {
                                    CallTarget::Contact(_) => "Список друзей",
                                    CallTarget::RoomPeer(_) => "Комната",
                                };
                                interface.label(
                                    RichText::new(format!("{source} · {}", call.reason.label()))
                                        .size(12.0)
                                        .color(theme::muted_text_color()),
                                );
                                interface.add_space(8.0);
                            }
                        });
                }
                interface
                    .with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |interface| interface.add(controls::primary_button("Готово")).clicked(),
                    )
                    .inner
            });
        modal.inner || modal.should_close()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persistence_deduplicates_an_invitation_by_the_authenticated_target() {
        let first = CallTarget::Contact("first".into());
        let second = CallTarget::Contact("second".into());
        let mut calls = MissedCalls::default();
        assert!(calls.record(&first, Some("same-id"), "Тёзка", 1, MissedReason::Expired));
        assert!(!calls.record(
            &first,
            Some("same-id"),
            "Тёзка",
            2,
            MissedReason::CallerEnded
        ));
        assert!(calls.record(
            &second,
            Some("same-id"),
            "Тёзка",
            3,
            MissedReason::Disconnected
        ));
        let json = serde_json::to_vec(&calls).unwrap();
        let restored: MissedCalls = serde_json::from_slice(&json).unwrap();
        assert_eq!(restored.0, calls.0);
        assert_eq!(restored.0.len(), 2);
        assert_eq!(restored.0[0].target, second);
        assert!(restored.contains(&first, "same-id"));
    }

    #[test]
    fn keeps_only_the_latest_fifty_calls_including_legacy_calls() {
        let target = CallTarget::RoomPeer("peer".into());
        let mut calls = MissedCalls::default();
        for timestamp in 0..70 {
            assert!(calls.record(&target, None, "Друг", timestamp, MissedReason::Expired));
        }
        assert_eq!(calls.0.len(), MAX_MISSED_CALLS);
        assert_eq!(calls.0.front().unwrap().timestamp, 69);
        assert_eq!(calls.0.back().unwrap().timestamp, 20);
    }
}
