use crate::talk_shortcut::TalkShortcut;
use eframe::egui;
use serde::{Deserialize, Serialize};

#[cfg(windows)]
mod native;
#[cfg(target_os = "linux")]
#[path = "global_shortcuts/linux.rs"]
mod native;
pub(crate) use native::Registration;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Mute,
    Deafen,
    Fullscreen,
    Chat,
    Overlay,
}
impl Action {
    pub const ALL: [Self; 5] = [
        Self::Mute,
        Self::Deafen,
        Self::Fullscreen,
        Self::Chat,
        Self::Overlay,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Mute => "Микрофон",
            Self::Deafen => "Весь звук",
            Self::Fullscreen => "Полный экран",
            Self::Chat => "Чат во время звонка",
            Self::Overlay => "Игровой оверлей",
        }
    }
}

const ACTION_COUNT: usize = Action::ALL.len();

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Binding {
    pub virtual_key: u16,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
}
impl Default for Binding {
    fn default() -> Self {
        Self {
            virtual_key: 0x78,
            control: false,
            alt: false,
            shift: false,
        }
    }
}
impl Binding {
    fn valid(self) -> bool {
        let function = (0x70..=0x87).contains(&self.virtual_key) && self.virtual_key != 0x7b;
        let printable =
            (0x41..=0x5a).contains(&self.virtual_key) || (0x30..=0x39).contains(&self.virtual_key);
        (function || (printable && (self.control || self.alt)))
            && !(self.alt && self.virtual_key == 0x73)
    }
    fn conflicts_with_talk(self, talk: TalkShortcut) -> bool {
        let same_key = talk.virtual_key == self.virtual_key
            || (talk.virtual_key == 0xa3 && self.control)
            || (talk.virtual_key == 0xa5 && self.alt);
        same_key
            && (!talk.control || self.control)
            && (!talk.alt || self.alt)
            && (!talk.shift || self.shift)
    }
    fn egui_key(self) -> Option<egui::Key> {
        let name = if (0x70..=0x87).contains(&self.virtual_key) {
            format!("F{}", self.virtual_key - 0x6f)
        } else {
            char::from_u32(u32::from(self.virtual_key))?.to_string()
        };
        egui::Key::from_name(&name)
    }
    fn matches_event(self, event: &egui::Event) -> bool {
        matches!(event, egui::Event::Key {key, physical_key, modifiers, ..}
            if self.egui_key() == Some(physical_key.unwrap_or(*key))
                && modifiers.ctrl == self.control && modifiers.alt == self.alt
                && modifiers.shift == self.shift && !modifiers.mac_cmd)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Entry {
    pub enabled: bool,
    pub binding: Binding,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub entries: [Entry; 4],
    // A separate optional field preserves existing four-entry JSON arrays.
    pub overlay: Entry,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            entries: [0x78, 0x79, 0x7a, 0x76].map(|virtual_key| Entry {
                enabled: false,
                binding: Binding {
                    virtual_key,
                    ..Default::default()
                },
            }),
            overlay: Entry {
                enabled: false,
                binding: Binding {
                    virtual_key: 0x75,
                    ..Default::default()
                },
            },
        }
    }
}
impl Preferences {
    fn all_entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().chain(std::iter::once(&self.overlay))
    }
    fn validated(
        &self,
        talk: Option<TalkShortcut>,
    ) -> ([Option<Binding>; ACTION_COUNT], Vec<String>) {
        let mut active = [None; ACTION_COUNT];
        let mut errors = Vec::new();
        for (index, entry) in self.all_entries().enumerate() {
            if !entry.enabled {
                continue;
            }
            let reason = if !entry.binding.valid() {
                Some("недопустимое сочетание")
            } else if talk.is_some_and(|talk| entry.binding.conflicts_with_talk(talk)) {
                Some("занято Push-to-Talk")
            } else if self.all_entries().enumerate().any(|(other, candidate)| {
                other != index && candidate.enabled && candidate.binding == entry.binding
            }) {
                Some("совпадает с другим действием")
            } else {
                None
            };
            if let Some(reason) = reason {
                errors.push(format!("{}: {reason}", Action::ALL[index].label()));
            } else {
                active[index] = Some(entry.binding);
            }
        }
        (active, errors)
    }
}

pub(crate) fn show(
    interface: &mut egui::Ui,
    preferences: &mut Preferences,
    errors: &[String],
) -> bool {
    let previous = preferences.clone();
    crate::ui::settings::section(
        interface,
        "Глобальные сочетания",
        |interface| {
            #[cfg(windows)]
            interface.label("Работают и в игре, и в трее. По умолчанию выключены. Windows резервирует включённые сочетания до выхода из Campfire. Push-to-Talk имеет приоритет.");
            #[cfg(target_os = "linux")]
            interface.label("В Wayland глобальные сочетания требуют разрешения в системном диалоге. Если портал недоступен, клавиши работают в окне Campfire. Push-to-Talk имеет приоритет.");
            for (index, entry) in preferences
                .entries
                .iter_mut()
                .chain(std::iter::once(&mut preferences.overlay))
                .enumerate()
            {
                interface.push_id(index, |interface| {
                    interface.checkbox(&mut entry.enabled, Action::ALL[index].label());
                    interface.horizontal_wrapped(|interface| {
                        interface.checkbox(&mut entry.binding.control, "Ctrl");
                        interface.checkbox(&mut entry.binding.alt, "Alt");
                        interface.checkbox(&mut entry.binding.shift, "Shift");
                        egui::ComboBox::from_id_salt("key")
                            .selected_text(key_label(entry.binding.virtual_key))
                            .show_ui(interface, |interface| {
                                for key in (0x70..=0x87)
                                    .filter(|key| *key != 0x7b)
                                    .chain(0x41..=0x5a)
                                    .chain(0x30..=0x39)
                                {
                                    interface.selectable_value(
                                        &mut entry.binding.virtual_key,
                                        key,
                                        key_label(key),
                                    );
                                }
                            });
                    });
                });
            }
            interface.small("Для букв и цифр нужен Ctrl или Alt. F12 недоступна. Если сочетание занято другой программой, действие не регистрируется; изменение настройки или «Повторить» повторяет попытку.");
            for error in errors {
                interface.colored_label(crate::ui::theme::danger_color(), error);
            }
        },
    );
    previous != *preferences
}
fn key_label(key: u16) -> String {
    if (0x70..=0x87).contains(&key) {
        format!("F{}", key - 0x6f)
    } else {
        char::from_u32(u32::from(key)).unwrap_or('?').to_string()
    }
}
