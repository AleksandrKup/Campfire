use crate::contacts::{Friend, Profile, normalized_display_name};
use crate::friend_requests::FriendRequests;
use crate::localization::tr;
use campfire_application::chat::drafts::ChatDrafts;
use campfire_application::profile::preferences::{
    Appearance, ChatDensity, FriendFilter, GlobalShortcuts, InterfaceScale,
    NotificationPreferences, OverlayPreferences, PanelWidths, RoomFilter, TalkShortcut,
};
use campfire_application::room::layout::CallLayout;
use campfire_application::screen_share::EncoderMode;
use campfire_application::screen_share::ShareResolution;
use campfire_application::voice::settings::{NoiseSuppression, VoiceActivation};
use campfire_domain::{calls::missed::MissedCalls, chat::read_markers::ReadMarkers};
use campfire_infrastructure::{
    profile_avatar::ProfileAvatar,
    storage::{JsonSaveOutcome, save_json_with_outcome},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

pub(crate) const SETTINGS_SCHEMA_VERSION: u32 = 7;

pub(crate) use campfire_application::room::SavedRoom;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct StreamVolume {
    pub(crate) muted: bool,
    pub(crate) volume: f32,
}
impl Default for StreamVolume {
    fn default() -> Self {
        Self {
            muted: false,
            volume: 1.0,
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct BlockedContact {
    pub(crate) name: String,
    room_peer: String,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub(crate) network_mode: crate::networking::mode::NetworkMode,
    #[serde(alias = "bypass_happ", alias = "bypass_happ_over_wifi")]
    pub(crate) bypass_vpn: bool,
    pub(crate) vpn_adapter: Option<crate::networking::vpn_bypass::AdapterChoice>,
    #[cfg(windows)]
    pub(crate) check_github_updates_at_startup: bool,
    #[cfg(test)]
    pub(crate) approve_room_invites_automatically: bool,
    pub(crate) schema_version: u32,
    #[serde(flatten)]
    pub(crate) extra: HashMap<String, serde_json::Value>,
    pub(crate) close_to_tray: bool,
    pub(crate) reduced_motion: bool,
    pub(crate) interface_language: String,
    #[serde(rename = "interface_scale_percent")]
    pub(crate) interface_scale: InterfaceScale,
    pub(crate) appearance: Appearance,
    pub(crate) chat_density: ChatDensity,
    pub(crate) panel_widths: PanelWidths,
    pub(crate) notification_sounds: crate::notification_sounds::NotificationPreferences,
    pub(crate) desktop_notifications: NotificationPreferences,
    pub(crate) name: String,
    pub(crate) input_device: String,
    pub(crate) profile_presence: crate::profile_presence::ProfilePresence,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) avatar: Option<ProfileAvatar>,
    pub(crate) steam_avatar_dismissed: bool,
    pub(crate) game_activity: campfire_infrastructure::game_activity::Preferences,
    pub(crate) room_nicknames: HashMap<String, String>,
    pub(crate) output_device: String,
    pub(crate) microphone_gain_percent: u16,
    pub(crate) echo_cancellation: bool,
    pub(crate) noise_suppression: NoiseSuppression,
    pub(crate) automatic_gain: bool,
    pub(crate) voice_activation: VoiceActivation,
    pub(crate) push_to_talk: bool,
    pub(crate) talk_shortcut: TalkShortcut,
    pub(crate) global_shortcuts: GlobalShortcuts,
    pub(crate) game_overlay: OverlayPreferences,
    pub(crate) show_call_chat: bool,
    pub(crate) last_invite: String,
    pub(crate) pending_room_admission: Option<String>,
    pub(crate) screen_resolution: ShareResolution,
    pub(crate) screen_encoder: EncoderMode,
    #[serde(rename = "screen_fps")]
    pub(crate) screen_frames_per_second: u32,
    #[serde(rename = "screen_mbps")]
    pub(crate) screen_megabits_per_second: u32,
    pub(crate) screen_minimum_mbps: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) screen_automatic_bitrate: Option<bool>,
    pub(crate) share_audio: bool,
    pub(crate) share_audio_source: campfire_application::screen_share::ScreenAudioSelection,
    pub(crate) rooms: Vec<SavedRoom>,
    pub(crate) favorite_rooms: HashSet<String>,
    pub(crate) room_filter: RoomFilter,
    pub(crate) only_streams: bool,
    pub(crate) hide_own_stream: bool,
    pub(crate) call_layouts: HashMap<String, CallLayout>,
    pub(crate) show_members: bool,
    pub(crate) stream_volumes: HashMap<String, StreamVolume>,
    pub(crate) voice_volumes: HashMap<String, u16>,
    pub(crate) drafts: ChatDrafts,
    pub(crate) selected_text_channels: HashMap<String, crate::chat::channels::TextChannel>,
    pub(crate) selected_voice_channels: HashMap<String, crate::voice_channels::VoiceChannel>,
    pub(crate) favorite_friends: HashSet<String>,
    pub(crate) friend_filter: FriendFilter,
    pub(crate) friends: Vec<Friend>,
    pub(crate) friend_requests: FriendRequests,
    pub(crate) blocked_contacts: HashMap<String, BlockedContact>,
    pub(crate) missed_calls: MissedCalls,
    pub(crate) read_markers: ReadMarkers,
    pub(crate) pinned_messages: crate::chat::pins::PinnedMessages,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            network_mode: crate::networking::mode::NetworkMode::default(),
            bypass_vpn: false,
            vpn_adapter: None,
            #[cfg(windows)]
            check_github_updates_at_startup: true,
            #[cfg(test)]
            approve_room_invites_automatically: true,
            schema_version: SETTINGS_SCHEMA_VERSION,
            extra: HashMap::new(),
            close_to_tray: false,
            reduced_motion: false,
            interface_language: crate::localization::DEFAULT_LANGUAGE.into(),
            interface_scale: InterfaceScale::default(),
            appearance: Appearance::default(),
            chat_density: ChatDensity::default(),
            panel_widths: PanelWidths::default(),
            notification_sounds: crate::notification_sounds::NotificationPreferences::default(),
            desktop_notifications: Default::default(),
            name: String::new(),
            input_device: String::new(),
            profile_presence: crate::profile_presence::ProfilePresence::default(),
            avatar: None,
            steam_avatar_dismissed: false,
            game_activity: Default::default(),
            room_nicknames: HashMap::new(),
            output_device: String::new(),
            microphone_gain_percent: 100,
            echo_cancellation: false,
            noise_suppression: NoiseSuppression::Off,
            automatic_gain: false,
            voice_activation: VoiceActivation::default(),
            push_to_talk: false,
            talk_shortcut: TalkShortcut::default(),
            global_shortcuts: GlobalShortcuts::default(),
            game_overlay: Default::default(),
            show_call_chat: true,
            last_invite: String::new(),
            pending_room_admission: None,
            screen_resolution: ShareResolution::default(),
            screen_encoder: EncoderMode::default(),
            screen_frames_per_second: 60,
            screen_megabits_per_second: 40,
            screen_minimum_mbps: 40,
            screen_automatic_bitrate: None,
            share_audio: true,
            share_audio_source: Default::default(),
            rooms: vec![],
            favorite_rooms: HashSet::new(),
            room_filter: RoomFilter::All,
            only_streams: false,
            hide_own_stream: false,
            call_layouts: HashMap::new(),
            show_members: true,
            stream_volumes: HashMap::new(),
            voice_volumes: HashMap::new(),
            drafts: ChatDrafts::default(),
            selected_text_channels: HashMap::new(),
            selected_voice_channels: HashMap::new(),
            favorite_friends: HashSet::new(),
            friend_filter: FriendFilter::All,
            friends: vec![],
            friend_requests: FriendRequests::default(),
            blocked_contacts: HashMap::new(),
            missed_calls: MissedCalls::default(),
            read_markers: ReadMarkers::default(),
            pinned_messages: crate::chat::pins::PinnedMessages::default(),
        }
    }
}
impl Settings {
    pub(crate) fn fill_missing_steam_profile(
        &mut self,
        lookup: impl FnOnce(bool) -> Option<campfire_infrastructure::steam::SteamProfile>,
    ) -> bool {
        let needs_name = self.name.trim().is_empty();
        let needs_avatar = self.avatar.is_none() && !self.steam_avatar_dismissed;
        if !needs_name && !needs_avatar {
            return false;
        }
        let Some(profile) = lookup(needs_avatar) else {
            if needs_name {
                self.name = tr!(friend).into();
            }
            return false;
        };
        let imported_avatar = needs_avatar && profile.avatar.is_some();
        if imported_avatar {
            self.avatar = profile.avatar;
        }
        if needs_name {
            self.name = profile.nickname;
        }
        needs_name || imported_avatar
    }

    pub(crate) fn screen_bitrate_limit(&self) -> Option<u32> {
        (self.screen_automatic_bitrate == Some(false)).then_some(self.screen_megabits_per_second)
    }

    fn normalize_screen_bitrate(&mut self) {
        self.screen_megabits_per_second = self.screen_megabits_per_second.clamp(5, 100);
        // Preserve an existing profile's explicitly chosen manual ceiling below 40.
        self.screen_minimum_mbps = self
            .screen_minimum_mbps
            .min(self.screen_bitrate_limit().unwrap_or(100));
    }

    pub(crate) fn contact_profile(&self) -> Profile {
        let mut presence = self.profile_presence.normalized();
        presence.activity = None;
        Profile {
            name: self.name.clone(),
            presence,
            avatar: self.avatar.clone(),
        }
    }
    pub(crate) fn room_display_name(&self, room_id: Option<&str>) -> String {
        room_id
            .and_then(|room_id| self.room_nicknames.get(room_id))
            .and_then(|name| normalized_display_name(name))
            .or_else(|| normalized_display_name(&self.name))
            .unwrap_or_else(|| "Друг".into())
    }

    pub(crate) fn blocks_room_peer(&self, peer: &str) -> bool {
        self.blocked_contacts
            .values()
            .any(|blocked| blocked.room_peer == peer)
    }

    pub(crate) fn accepts_contact(&self, identity: &str) -> bool {
        !self.blocked_contacts.contains_key(identity)
            && self
                .friends
                .iter()
                .any(|friend| friend.address.id.to_string() == identity)
    }

    pub(crate) fn remove_contact(&mut self, identity: &str, block: bool) -> Option<Friend> {
        let index = self
            .friends
            .iter()
            .position(|friend| friend.address.id.to_string() == identity)?;
        let friend = self.friends.remove(index);
        self.favorite_friends.remove(identity);
        if block {
            self.blocked_contacts.insert(
                identity.to_owned(),
                BlockedContact {
                    name: friend.name.clone(),
                    room_peer: friend.room_peer.clone(),
                },
            );
        }
        Some(friend)
    }
}

pub(crate) fn load(directory: &Path) -> anyhow::Result<crate::storage::LoadedJson<Settings>> {
    // Check the version before decoding fields whose types a future release may
    // change. Otherwise an unsupported profile could be mistaken for corruption.
    let mut published_schema = None;
    for filename in ["settings.json", "settings.backup.json"] {
        if let Ok(bytes) = std::fs::read(directory.join(filename))
            && let Ok(header) = serde_json::from_slice::<serde_json::Value>(&bytes)
            && let Some(version) = header
                .get("schema_version")
                .and_then(|value| value.as_u64())
        {
            if filename == "settings.json" {
                published_schema = Some(version);
            }
            anyhow::ensure!(
                version <= u64::from(SETTINGS_SCHEMA_VERSION),
                "Профиль создан более новой версией Campfire. Обновите приложение; настройки сохранены без изменений."
            );
        }
    }
    let mut loaded = crate::storage::load_json_recover::<Settings>(
        &directory.join("settings.json"),
        |settings| {
            anyhow::ensure!(
                settings.schema_version <= SETTINGS_SCHEMA_VERSION,
                "Профиль создан более новой версией Campfire. Обновите приложение; настройки сохранены без изменений."
            );
            Ok(())
        },
    )?;
    loaded.value.schema_version = SETTINGS_SCHEMA_VERSION;
    loaded.value.missed_calls.truncate();
    loaded.value.friends.retain(|friend| {
        !loaded
            .value
            .blocked_contacts
            .contains_key(&friend.address.id.to_string())
    });
    // Publish compatibility protection before any network endpoint can start.
    // Recovery may have replaced a newer header with a legacy backup.
    if published_schema != Some(u64::from(SETTINGS_SCHEMA_VERSION)) || loaded.notice.is_some() {
        save(directory, &loaded.value)?;
    }
    loaded.value.normalize_screen_bitrate();
    Ok(loaded)
}

pub(crate) fn validate_import(json: &str) -> anyhow::Result<String> {
    let settings: Settings = serde_json::from_str(json)?;
    anyhow::ensure!(
        settings.schema_version <= SETTINGS_SCHEMA_VERSION,
        "Профиль создан более новой версией Campfire. Обновите приложение"
    );
    Ok(settings.name)
}

pub(crate) fn save(directory: &Path, settings: &Settings) -> anyhow::Result<()> {
    crate::storage::save_json(&directory.join("settings.json"), settings)
}

/// Update only the editor's fields while the caller exclusively owns the profile.
/// Return whether the committed name changed and needs to be republished.
pub(crate) fn save_preferences(
    directory: &Path,
    settings: &mut Settings,
    preferences: campfire_application::profile::Preferences,
) -> anyhow::Result<bool> {
    let name_changed = settings.name != preferences.name;
    let language = preferences.language.code();
    if !name_changed && settings.interface_language == language {
        return Ok(false);
    }

    let previous_name = std::mem::replace(&mut settings.name, preferences.name);
    let previous_language = std::mem::replace(&mut settings.interface_language, language.into());
    if let Err(error) = persist_preferences(directory, settings) {
        settings.name = previous_name;
        settings.interface_language = previous_language;
        return Err(error);
    }
    Ok(name_changed)
}

pub(crate) fn persist_preferences(directory: &Path, settings: &Settings) -> anyhow::Result<()> {
    match save_json_with_outcome(&directory.join("settings.json"), settings)? {
        JsonSaveOutcome::Saved => {}
        JsonSaveOutcome::BackupRefreshFailed(error) => {
            eprintln!("profile backup: {error:#}");
        }
    }
    Ok(())
}

#[derive(Clone)]
pub(crate) struct JsonProfileStore(pub(crate) std::path::PathBuf);

impl campfire_application::profile::Store for JsonProfileStore {
    fn save(
        &self,
        preferences: campfire_application::profile::Preferences,
    ) -> Result<(), campfire_application::profile::StoreError> {
        let write = || -> anyhow::Result<()> {
            let mut loaded = load(&self.0)?;
            save_preferences(&self.0, &mut loaded.value, preferences)?;
            Ok(())
        };
        write().map_err(|error| {
            eprintln!("profile settings: {error:#}");
            error.into_boxed_dyn_error()
        })
    }
}

#[cfg(test)]
#[path = "profile_settings/call_layout.rs"]
mod call_layout;
#[cfg(test)]
#[path = "profile_settings/missed_calls.rs"]
mod missed_calls;
#[cfg(test)]
#[path = "profile_settings/read_markers.rs"]
mod read_markers;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage;
    use campfire_application::profile::{Language, Preferences, Store};

    #[test]
    fn screen_bitrate_floor_preserves_legacy_manual_caps() -> anyhow::Result<()> {
        for (profile, floor, ceiling) in [
            (serde_json::json!({}), 40, None),
            (serde_json::json!({"screen_mbps": 12}), 40, None),
            (
                serde_json::json!({"screen_automatic_bitrate": false, "screen_mbps": 12}),
                12,
                Some(12),
            ),
            (serde_json::json!({"screen_minimum_mbps": 0}), 0, None),
            (serde_json::json!({"screen_minimum_mbps": 300}), 100, None),
        ] {
            let mut settings: Settings = serde_json::from_value(profile)?;
            settings.normalize_screen_bitrate();
            let restored: Settings = serde_json::from_value(serde_json::to_value(settings)?)?;
            assert_eq!(restored.screen_minimum_mbps, floor);
            assert_eq!(restored.screen_bitrate_limit(), ceiling);
        }
        Ok(())
    }

    #[test]
    fn iced_profile_save_preserves_other_preferences() -> anyhow::Result<()> {
        let directory = storage::initialize()?
            .settings
            .join("Diagnostics")
            .join(crate::identifiers::random_id());
        std::fs::create_dir_all(&directory)?;
        let mut settings = Settings {
            name: "Старое имя".into(),
            show_call_chat: false,
            ..Default::default()
        };
        save(&directory, &settings)?;
        JsonProfileStore(directory.clone())
            .save(Preferences {
                name: "Новое имя".into(),
                language: Language::English,
            })
            .map_err(anyhow::Error::from_boxed)?;
        settings.name = "Новое имя".into();
        settings.interface_language = "en".into();
        let saved = load(&directory)?;
        assert_eq!(
            serde_json::to_value(saved.value)?,
            serde_json::to_value(settings)?
        );
        Ok(())
    }

    #[test]
    fn profile_preferences_track_the_committed_primary_after_write_errors() -> anyhow::Result<()> {
        let directory = storage::initialize()?
            .settings
            .join("Diagnostics")
            .join(crate::identifiers::random_id());
        let primary_unavailable = directory.join("primary-unavailable");
        let backup_unavailable = directory.join("backup-unavailable");
        std::fs::create_dir_all(primary_unavailable.join("settings.json"))?;
        std::fs::create_dir_all(backup_unavailable.join("settings.backup.json"))?;

        let mut settings = Settings {
            name: "Old name".into(),
            interface_language: "ru".into(),
            ..Default::default()
        };
        let preferences = Preferences {
            name: "New name".into(),
            language: Language::English,
        };
        assert!(
            save_preferences(&primary_unavailable, &mut settings, preferences.clone()).is_err()
        );
        assert_eq!(settings.name, "Old name");
        assert_eq!(settings.interface_language, "ru");

        assert!(save_preferences(
            &backup_unavailable,
            &mut settings,
            preferences
        )?);
        let saved = load(&backup_unavailable)?.value;
        assert_eq!(saved.name, settings.name);
        assert_eq!(saved.interface_language, settings.interface_language);
        assert_eq!(settings.name, "New name");
        assert_eq!(settings.interface_language, "en");

        std::fs::remove_dir_all(directory)?;
        Ok(())
    }
}
