//! Hardware- and renderer-independent settings shared by the profile adapters.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatDensity {
    #[default]
    Comfortable,
    Compact,
}

impl ChatDensity {
    pub fn message_gap(self) -> f32 {
        match self {
            Self::Comfortable => 6.0,
            Self::Compact => 1.0,
        }
    }

    pub fn message_margin(self) -> i8 {
        match self {
            Self::Comfortable => 4,
            Self::Compact => 2,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum RoomFilter {
    #[default]
    All,
    Favorites,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FriendFilter {
    Online,
    Favorites,
    #[default]
    #[serde(other)]
    All,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayPreferences {
    pub enabled: bool,
    pub position: Option<[f32; 2]>,
    pub font_size: f32,
    pub opacity_percent: u8,
    pub visible_members: u8,
}

impl Default for OverlayPreferences {
    fn default() -> Self {
        Self {
            enabled: false,
            position: None,
            font_size: 14.0,
            opacity_percent: 85,
            visible_members: 8,
        }
    }
}

impl OverlayPreferences {
    pub fn normalized(&self) -> Self {
        Self {
            enabled: self.enabled,
            position: self.position.filter(|position| {
                position
                    .iter()
                    .all(|coordinate| coordinate.is_finite() && coordinate.abs() < 1_000_000.0)
            }),
            font_size: if self.font_size.is_finite() {
                self.font_size.clamp(10.0, 24.0)
            } else {
                14.0
            },
            opacity_percent: self.opacity_percent.clamp(30, 100),
            visible_members: self.visible_members.clamp(1, 20),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationPreferences {
    pub enabled: bool,
    pub messages: bool,
    pub mentions_only: bool,
    pub calls: bool,
    pub show_content: bool,
    pub friends_online: bool,
}

impl Default for NotificationPreferences {
    fn default() -> Self {
        Self {
            enabled: false,
            messages: true,
            mentions_only: false,
            calls: true,
            show_content: false,
            friends_online: false,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelWidths {
    pub channels: f32,
    pub members: f32,
}
impl Default for PanelWidths {
    fn default() -> Self {
        Self {
            channels: 250.0,
            members: 205.0,
        }
    }
}
impl PanelWidths {
    pub fn normalize(&mut self) {
        self.channels = if self.channels.is_finite() {
            self.channels.clamp(190.0, 420.0)
        } else {
            250.0
        };
        self.members = if self.members.is_finite() {
            self.members.clamp(160.0, 360.0)
        } else {
            205.0
        };
    }
    pub fn channel_maximum(&self, available: f32, show_members: bool) -> f32 {
        let reserved_members = if show_members { self.members } else { 0.0 };
        (available - reserved_members - 400.0).clamp(190.0, 420.0)
    }
    pub fn member_maximum(available: f32) -> f32 {
        (available - 400.0).clamp(160.0, 360.0)
    }
}

const MIN_PERCENT: u16 = 80;
const MAX_PERCENT: u16 = 125;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct InterfaceScale(u16);

impl Default for InterfaceScale {
    fn default() -> Self {
        Self(100)
    }
}

impl InterfaceScale {
    pub const fn percent(self) -> u16 {
        self.0
    }

    /// UI zoom relative to the operating system's display scale.
    pub fn factor(self) -> f32 {
        f32::from(self.0) / 100.0
    }

    pub fn normalize(&mut self) {
        self.0 = self.0.clamp(MIN_PERCENT, MAX_PERCENT);
    }

    pub const PRESETS: [Self; 6] = [
        Self(MIN_PERCENT),
        Self(90),
        Self(100),
        Self(110),
        Self(120),
        Self(MAX_PERCENT),
    ];

    pub fn increased(self) -> Self {
        Self::PRESETS
            .into_iter()
            .find(|preset| preset.0 > self.0)
            .unwrap_or(self)
    }

    pub fn decreased(self) -> Self {
        Self::PRESETS
            .into_iter()
            .rev()
            .find(|preset| preset.0 < self.0)
            .unwrap_or(self)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    Black,
    Slate,
    #[default]
    #[serde(other)]
    Classic,
}

impl ThemeChoice {
    pub const ALL: [Self; 3] = [Self::Classic, Self::Black, Self::Slate];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccentChoice {
    Blue,
    Purple,
    Green,
    Pink,
    #[default]
    #[serde(other)]
    Campfire,
}

impl AccentChoice {
    pub const ALL: [Self; 5] = [
        Self::Campfire,
        Self::Blue,
        Self::Purple,
        Self::Green,
        Self::Pink,
    ];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: ThemeChoice,
    pub accent: AccentChoice,
}

/// Appearance choices edited together in the interface settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InterfacePreferences {
    pub appearance: Appearance,
    pub scale: InterfaceScale,
    pub chat_density: ChatDensity,
    pub close_to_tray: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct TalkShortcut {
    pub virtual_key: u16,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub release_delay_milliseconds: u16,
}
impl TalkShortcut {
    pub fn normalize(&mut self) {
        if !matches!(self.virtual_key, 0x05|0x06|0x20|0x30..=0x39|0x41..=0x5a|0x70..=0x79|0x7b|0xa3|0xa5)
            || self.alt && matches!(self.virtual_key, 0x73 | 0x20)
        {
            self.virtual_key = Self::default().virtual_key;
        }
        self.release_delay_milliseconds = self.release_delay_milliseconds.min(500);
    }
}
impl Default for TalkShortcut {
    fn default() -> Self {
        Self {
            virtual_key: 0x77,
            control: false,
            alt: false,
            shift: false,
            release_delay_milliseconds: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutBinding {
    pub virtual_key: u16,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
}
impl Default for ShortcutBinding {
    fn default() -> Self {
        Self {
            virtual_key: 0x78,
            control: false,
            alt: false,
            shift: false,
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutEntry {
    pub enabled: bool,
    pub binding: ShortcutBinding,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlobalShortcuts {
    pub entries: [ShortcutEntry; 4],
    // A separate optional field preserves existing four-entry JSON arrays.
    pub overlay: ShortcutEntry,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutAction {
    Mute,
    Deafen,
    Fullscreen,
    Chat,
    Overlay,
}

impl ShortcutAction {
    pub const ALL: [Self; 5] = [
        Self::Mute,
        Self::Deafen,
        Self::Fullscreen,
        Self::Chat,
        Self::Overlay,
    ];
}

impl GlobalShortcuts {
    pub fn entry(&self, action: ShortcutAction) -> ShortcutEntry {
        if action == ShortcutAction::Overlay {
            self.overlay
        } else {
            self.entries[action as usize]
        }
    }

    pub fn set_entry(&mut self, action: ShortcutAction, entry: ShortcutEntry) {
        if action == ShortcutAction::Overlay {
            self.overlay = entry;
        } else {
            self.entries[action as usize] = entry;
        }
    }
}

/// Full snapshot of the controls saved by the profile worker.
pub struct CallControlsPreferences {
    pub overlay: OverlayPreferences,
    pub shortcuts: GlobalShortcuts,
    pub show_call_chat: bool,
}

impl Default for GlobalShortcuts {
    fn default() -> Self {
        Self {
            entries: [0x78, 0x79, 0x7a, 0x76].map(|virtual_key| ShortcutEntry {
                enabled: false,
                binding: ShortcutBinding {
                    virtual_key,
                    ..Default::default()
                },
            }),
            overlay: ShortcutEntry {
                enabled: false,
                binding: ShortcutBinding {
                    virtual_key: 0x75,
                    ..Default::default()
                },
            },
        }
    }
}
