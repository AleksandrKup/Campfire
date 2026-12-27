pub use crate::pins::PinnedMessages;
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
use campfire_networking::contact_model::{Friend, Profile, normalized_display_name};
use campfire_networking::contact_requests::FriendRequests;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

// Noise suppression changed from a level string to an algorithm/strength object.
// Older clients must reject the new schema instead of treating it as corruption.
pub const SETTINGS_SCHEMA_VERSION: u32 = 8;

pub use campfire_application::room::SavedRoom;

#[derive(Clone, Serialize, Deserialize)]
pub struct StreamVolume {
    pub muted: bool,
    pub volume: f32,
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
pub struct BlockedContact {
    pub name: String,
    room_peer: String,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub network_mode: campfire_networking::mode::NetworkMode,
    #[serde(alias = "bypass_happ", alias = "bypass_happ_over_wifi")]
    pub bypass_vpn: bool,
    pub vpn_adapter: Option<campfire_networking::vpn_bypass::AdapterChoice>,
    #[cfg(windows)]
    pub check_github_updates_at_startup: bool,
    #[cfg(windows)]
    pub github_update_checks: campfire_application::updates::BackgroundChecks,
    #[cfg(feature = "test-support")]
    pub approve_room_invites_automatically: bool,
    pub schema_version: u32,
    #[serde(flatten)]
    pub extra: HashMap<String, serde_json::Value>,
    pub close_to_tray: bool,
    pub reduced_motion: bool,
    pub interface_language: String,
    #[serde(rename = "interface_scale_percent")]
    pub interface_scale: InterfaceScale,
    pub appearance: Appearance,
    pub chat_density: ChatDensity,
    pub panel_widths: PanelWidths,
    pub notification_sounds: campfire_application::notifications::Sounds,
    pub desktop_notifications: NotificationPreferences,
    pub name: String,
    pub input_device: String,
    pub profile_presence: campfire_application::profile::status::ProfilePresence,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<ProfileAvatar>,
    pub steam_avatar_dismissed: bool,
    pub game_activity: campfire_infrastructure::game_activity::Preferences,
    pub room_nicknames: HashMap<String, String>,
    pub output_device: String,
    pub microphone_gain_percent: u16,
    pub echo_cancellation: bool,
    pub noise_suppression: NoiseSuppression,
    pub automatic_gain: bool,
    pub voice_activation: VoiceActivation,
    pub push_to_talk: bool,
    pub talk_shortcut: TalkShortcut,
    pub global_shortcuts: GlobalShortcuts,
    pub game_overlay: OverlayPreferences,
    pub show_call_chat: bool,
    pub last_invite: String,
    pub pending_room_admission: Option<String>,
    pub screen_resolution: ShareResolution,
    pub screen_encoder: EncoderMode,
    #[serde(rename = "screen_fps")]
    pub screen_frames_per_second: u32,
    #[serde(rename = "screen_mbps")]
    pub screen_megabits_per_second: u32,
    #[serde(default = "legacy_screen_minimum_mbps")]
    pub screen_minimum_mbps: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen_automatic_bitrate: Option<bool>,
    pub share_audio: bool,
    pub share_audio_source: campfire_application::screen_share::ScreenAudioSelection,
    pub rooms: Vec<SavedRoom>,
    pub favorite_rooms: HashSet<String>,
    pub room_filter: RoomFilter,
    pub only_streams: bool,
    pub hide_own_stream: bool,
    pub call_layouts: HashMap<String, CallLayout>,
    pub show_members: bool,
    pub stream_volumes: HashMap<String, StreamVolume>,
    pub voice_volumes: HashMap<String, u16>,
    pub drafts: ChatDrafts,
    pub selected_text_channels: HashMap<String, campfire_domain::chat::channels::TextChannel>,
    pub selected_voice_channels: HashMap<String, campfire_domain::voice_channels::VoiceChannel>,
    pub favorite_friends: HashSet<String>,
    pub friend_filter: FriendFilter,
    pub friends: Vec<Friend>,
    pub friend_requests: FriendRequests,
    pub blocked_contacts: HashMap<String, BlockedContact>,
    pub missed_calls: MissedCalls,
    pub read_markers: ReadMarkers,
    pub pinned_messages: crate::pins::PinnedMessages,
}

// Old profiles without a saved floor used 40 Mbps, including on manual paths
// where normalize_screen_bitrate clamps it to the saved ceiling. A brand new
// profile must let auto bitrate leave room for every viewer's audio.
fn legacy_screen_minimum_mbps() -> u32 {
    40
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            network_mode: campfire_networking::mode::NetworkMode::default(),
            bypass_vpn: false,
            vpn_adapter: None,
            #[cfg(windows)]
            check_github_updates_at_startup: true,
            #[cfg(windows)]
            github_update_checks: Default::default(),
            #[cfg(feature = "test-support")]
            approve_room_invites_automatically: true,
            schema_version: SETTINGS_SCHEMA_VERSION,
            extra: HashMap::new(),
            close_to_tray: false,
            reduced_motion: false,
            interface_language: campfire_application::profile::Language::Russian
                .code()
                .into(),
            interface_scale: InterfaceScale::default(),
            appearance: Appearance::default(),
            chat_density: ChatDensity::default(),
            panel_widths: PanelWidths::default(),
            notification_sounds: campfire_application::notifications::Sounds::default(),
            desktop_notifications: Default::default(),
            name: String::new(),
            input_device: String::new(),
            profile_presence: campfire_application::profile::status::ProfilePresence::default(),
            avatar: None,
            steam_avatar_dismissed: false,
            game_activity: Default::default(),
            room_nicknames: HashMap::new(),
            output_device: String::new(),
            microphone_gain_percent: 100,
            echo_cancellation: false,
            noise_suppression: NoiseSuppression::default(),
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
            screen_minimum_mbps: 0,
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
            pinned_messages: crate::pins::PinnedMessages::default(),
        }
    }
}
impl Settings {
    pub fn identity_preferences(&self) -> campfire_application::profile::Preferences {
        use campfire_application::profile::{Language, Preferences};
        Preferences {
            name: self.name.clone(),
            language: match self.interface_language.as_str() {
                "en" => Language::English,
                _ => Language::Russian,
            },
        }
    }

    pub fn fill_missing_steam_profile(
        &mut self,
        default_name: &str,
        lookup: impl FnOnce(bool) -> Option<campfire_infrastructure::steam::SteamProfile>,
    ) -> bool {
        let needs_name = self.name.trim().is_empty();
        let needs_avatar = self.avatar.is_none() && !self.steam_avatar_dismissed;
        if !needs_name && !needs_avatar {
            return false;
        }
        let Some(profile) = lookup(needs_avatar) else {
            if needs_name {
                self.name = default_name.into();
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

    pub fn screen_bitrate_limit(&self) -> Option<u32> {
        (self.screen_automatic_bitrate == Some(false)).then_some(self.screen_megabits_per_second)
    }

    fn normalize_screen_bitrate(&mut self) {
        self.screen_megabits_per_second = self.screen_megabits_per_second.clamp(5, 100);
        // Preserve an existing profile's explicitly chosen manual ceiling below 40.
        self.screen_minimum_mbps = self
            .screen_minimum_mbps
            .min(self.screen_bitrate_limit().unwrap_or(100));
    }

    pub fn contact_profile(&self) -> Profile {
        let mut presence = self.profile_presence.normalized();
        presence.activity = None;
        Profile {
            name: self.name.clone(),
            presence,
            avatar: self.avatar.clone(),
        }
    }
    pub fn room_display_name(&self, room_id: Option<&str>) -> String {
        room_id
            .and_then(|room_id| self.room_nicknames.get(room_id))
            .and_then(|name| normalized_display_name(name))
            .or_else(|| normalized_display_name(&self.name))
            .unwrap_or_else(|| "Друг".into())
    }

    pub fn blocks_room_peer(&self, peer: &str) -> bool {
        self.blocked_contacts
            .values()
            .any(|blocked| blocked.room_peer == peer)
    }

    pub fn accepts_contact(&self, identity: &str) -> bool {
        !self.blocked_contacts.contains_key(identity)
            && self
                .friends
                .iter()
                .any(|friend| friend.address.id.to_string() == identity)
    }

    pub fn remove_contact(&mut self, identity: &str, block: bool) -> Option<Friend> {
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

/// Resume identity and profile journals under the instance lock before the network starts.
pub fn open_on_startup(
    directory: &Path,
) -> anyhow::Result<(
    crate::storage::LoadedJson<Settings>,
    crate::profile_import::ImportOutcome,
)> {
    crate::profile_keys::resume(directory)?;
    crate::handoff::activate(directory)?;
    let restore = crate::profile_import::apply_pending(directory)?;
    Ok((load(directory)?, restore))
}

/// Read the saved language for an error dialog when normal profile loading fails.
/// Does not resume journals, recover files, or require acquiring the profile lock.
pub fn startup_language(directory: &Path) -> Option<campfire_application::profile::Language> {
    use campfire_application::profile::Language;

    #[derive(Deserialize)]
    struct Header {
        #[serde(default)]
        interface_language: String,
    }

    ["settings.json", "settings.backup.json"]
        .into_iter()
        .find_map(|filename| {
            let bytes = crate::profile_keys::read_secret_file(
                &directory.join(filename),
                campfire_infrastructure::profile_backup::MAX_PROFILE_PLAINTEXT_BYTES as usize,
            )
            .ok()??;
            let header = serde_json::from_slice::<Header>(&bytes).ok()?;
            Some(match header.interface_language.as_str() {
                "en" => Language::English,
                _ => Language::Russian,
            })
        })
}

#[derive(Debug)]
pub struct NewerProfile;

impl std::fmt::Display for NewerProfile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("profile schema requires a newer version of Campfire")
    }
}

impl std::error::Error for NewerProfile {}

pub fn load(directory: &Path) -> anyhow::Result<crate::storage::LoadedJson<Settings>> {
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
            anyhow::ensure!(version <= u64::from(SETTINGS_SCHEMA_VERSION), NewerProfile);
        }
    }
    let mut loaded = crate::storage::load_json_recover::<Settings>(
        &directory.join("settings.json"),
        |settings| {
            anyhow::ensure!(
                settings.schema_version <= SETTINGS_SCHEMA_VERSION,
                NewerProfile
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

pub fn validate_import(json: &str) -> anyhow::Result<String> {
    let settings: Settings = serde_json::from_str(json)?;
    anyhow::ensure!(
        settings.schema_version <= SETTINGS_SCHEMA_VERSION,
        NewerProfile
    );
    Ok(settings.name)
}

pub fn save(directory: &Path, settings: &Settings) -> anyhow::Result<()> {
    crate::storage::save_json(&directory.join("settings.json"), settings)
}

/// Update only the editor's fields while the caller exclusively owns the profile.
/// Return whether the committed name changed and needs to be republished.
pub fn save_preferences(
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

pub fn persist_preferences(directory: &Path, settings: &Settings) -> anyhow::Result<()> {
    match save_json_with_outcome(&directory.join("settings.json"), settings)? {
        JsonSaveOutcome::Saved => {}
        JsonSaveOutcome::BackupRefreshFailed(error) => {
            eprintln!("profile backup: {error:#}");
        }
    }
    Ok(())
}

#[derive(Clone)]
pub struct JsonProfileStore(pub std::path::PathBuf);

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
