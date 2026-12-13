use super::{account, available, device_key, is_away, profile_keys, remove_if_present};
use crate::{
    clock::timestamp,
    profile_backup, profile_import,
    profile_settings::{self, Settings},
    storage::DataPaths,
};
use anyhow::{Result, ensure};
use campfire_application::{
    profile::handoff::Failure,
    room::{VoiceChannel, VoiceState},
};
use campfire_infrastructure::profile_backup::MAX_PROFILE_PLAINTEXT_BYTES;
use campfire_networking::{
    handoff::Payload,
    identity::{PublicKey, peer_id},
    room::{Invite, Membership, ProfilePolicies},
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::{collections::BTreeSet, path::Path};
use zeroize::Zeroizing;

// Positive list on both sides: platform settings, adapter selection, hardware,
// local files, drafts, notification history and unknown future fields stay local.
const ACCOUNT_FIELDS: &[&str] = &[
    "name",
    "avatar",
    "steam_avatar_dismissed",
    "profile_presence",
    "room_nicknames",
    "last_invite",
    "pending_room_admission",
    "rooms",
    "favorite_rooms",
    "call_layouts",
    "stream_volumes",
    "voice_volumes",
    "selected_text_channels",
    "selected_voice_channels",
    "favorite_friends",
    "friends",
    "friend_requests",
    "blocked_contacts",
];

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Continuation {
    pub room_id: String,
    pub private_invitation: Option<String>,
    /// Identities on authenticated connections, never the invitation's
    /// address book or all friends. Used only during the initial reconnection.
    pub participants: BTreeSet<PublicKey>,
    pub channel: Option<VoiceChannel>,
    pub muted: bool,
    pub deafened: bool,
}

impl Continuation {
    pub(crate) fn new(
        invite: &Invite,
        voice: VoiceState,
        participants: BTreeSet<PublicKey>,
    ) -> Result<Self> {
        Ok(Self {
            participants,
            room_id: invite.room_id(),
            private_invitation: invite
                .is_private_call()
                .then(|| invite.encode())
                .transpose()?,
            channel: voice.channel,
            muted: voice.muted,
            deafened: voice.deafened,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<'a> {
    version: u8,
    source: PublicKey,
    destination: PublicKey,
    #[serde(borrow)]
    profile: &'a RawValue,
    memberships: Vec<Membership>,
    active: Option<Continuation>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Staged<'a> {
    #[serde(borrow)]
    envelope: Envelope<'a>,
    accepted_at: u64,
}

#[derive(Serialize, Deserialize)]
struct Resume {
    account: PublicKey,
    accepted_at: u64,
    active: Continuation,
}

fn invitations(settings: &Settings, active: Option<&Continuation>) -> Result<Vec<Invite>> {
    let mut ids = BTreeSet::new();
    let mut invites = Vec::new();
    for room in &settings.rooms {
        let invite = Invite::parse(&room.invite)?;
        ensure!(
            room.id == invite.room_id() && !invite.is_private_call() && ids.insert(&room.id),
            "Invalid saved room"
        );
        invites.push(invite);
    }
    if let Some(active) = active {
        if let Some(code) = &active.private_invitation {
            let invite = Invite::parse(code)?;
            ensure!(
                invite.is_private_call() && invite.room_id() == active.room_id,
                "Invalid private call"
            );
            invites.push(invite);
        } else {
            ensure!(ids.contains(&active.room_id), "Active room not saved");
        }
    }
    Ok(invites)
}

fn account_json(settings: &Settings) -> Result<Zeroizing<String>> {
    let mut value = serde_json::to_value(settings)?;
    value
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("Profile object required"))?
        .retain(|key, _| ACCOUNT_FIELDS.contains(&key.as_str()));
    Ok(Zeroizing::new(serde_json::to_string(&value)?))
}

fn merged_json(local: &Settings, incoming: &str) -> Result<Payload> {
    let mut merged = serde_json::to_value(local)?;
    let fields = merged
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("Profile object required"))?;
    let mut account: serde_json::Map<String, serde_json::Value> = serde_json::from_str(incoming)?;
    for key in ACCOUNT_FIELDS {
        fields.remove(*key);
        if let Some(value) = account.remove(*key) {
            fields.insert(key.to_string(), value);
        }
    }
    ensure!(account.is_empty(), "Unexpected device preferences");
    fields.insert(
        "schema_version".into(),
        profile_settings::SETTINGS_SCHEMA_VERSION.into(),
    );
    let bytes = Zeroizing::new(serde_json::to_vec(&merged)?);
    profile_settings::validate_import(std::str::from_utf8(&bytes)?)?;
    Ok(bytes)
}

pub(crate) fn export(
    paths: &DataPaths,
    settings: &Settings,
    destination: PublicKey,
    active: Option<Continuation>,
    connected: &[campfire_networking::room::Member],
) -> Result<Payload> {
    let directory = &paths.settings;
    available(directory)?;
    ensure!(!is_away(directory)?, "Account is inactive");
    let source = device_key(directory)?.public();
    let owner = account(directory)?.ok_or_else(|| anyhow::anyhow!("Missing account"))?;
    ensure!(source != destination, "Same device");
    let memberships = invitations(settings, active.as_ref())?
        .iter()
        .map(|invite| {
            let members = if active
                .as_ref()
                .is_some_and(|room| room.room_id == invite.room_id())
            {
                connected
            } else {
                &[]
            };
            Membership::collect(directory, invite, owner, members)
        })
        .collect::<Result<Vec<_>>>()?;
    let settings_json = account_json(settings)?;
    profile_backup::with_profile(paths, &settings_json, |profile| {
        let profile_json = Zeroizing::new(serde_json::to_string(profile)?);
        let envelope = Envelope {
            version: 1,
            source,
            destination,
            profile: serde_json::from_str(&profile_json)?,
            memberships,
            active,
        };
        let payload = Zeroizing::new(serde_json::to_vec(&envelope)?);
        ensure!(
            payload.len() as u64 <= MAX_PROFILE_PLAINTEXT_BYTES,
            "Profile too large"
        );
        Ok(payload)
    })
}

struct Validated<'a> {
    profile: profile_import::Payload<'a>,
    invites: Vec<Invite>,
    owner: PublicKey,
    policies: ProfilePolicies,
}

impl<'a> Envelope<'a> {
    fn validate(&self, directory: &Path) -> Result<Validated<'a>> {
        ensure!(
            self.version == 1
                && self.source != self.destination
                && self.destination == device_key(directory)?.public(),
            "Invalid device binding"
        );
        let profile = profile_import::decode(self.profile.get())?;
        let owner = peer_id(&profile.room_key);
        let settings: Settings = serde_json::from_str(profile.settings.get())?;
        let invites = invitations(&settings, self.active.as_ref())?;
        ensure!(
            invites.len() == self.memberships.len(),
            "Incomplete membership records"
        );
        for (membership, invite) in self.memberships.iter().zip(&invites) {
            membership.validate(directory, invite, owner)?;
        }
        let policies = ProfilePolicies::prepare(
            directory,
            &profile.access_decisions,
            &profile.admission_delegations,
        )?;
        Ok(Validated {
            profile,
            invites,
            owner,
            policies,
        })
    }
}

pub(crate) fn can_receive(
    directory: &Path,
    local: &Settings,
    owner: PublicKey,
) -> std::result::Result<(), Failure> {
    let same = account(directory).map_err(|_| Failure::Storage)? == Some(owner);
    if !same
        && (is_away(directory).map_err(|_| Failure::Storage)?
            || !local.rooms.is_empty()
            || !local.friends.is_empty()
            || !local.blocked_contacts.is_empty()
            || !local.friend_requests.0.is_empty()
            || !local.last_invite.is_empty()
            || !local.room_nicknames.is_empty()
            || !local.voice_volumes.is_empty()
            || !local.stream_volumes.is_empty())
    {
        return Err(Failure::DifferentProfile);
    }
    Ok(())
}

pub(crate) fn stage(
    directory: &Path,
    local: &Settings,
    payload: Payload,
    source: PublicKey,
    owner: PublicKey,
    allow_microphone: bool,
) -> std::result::Result<(), Failure> {
    available(directory).map_err(|_| Failure::Busy)?;
    can_receive(directory, local, owner)?;
    let mut envelope: Envelope<'_> =
        serde_json::from_slice(&payload).map_err(|_| Failure::InvalidProfile)?;
    let validated = envelope
        .validate(directory)
        .map_err(|_| Failure::InvalidProfile)?;
    if envelope.source != source || validated.owner != owner {
        return Err(Failure::InvalidProfile);
    }
    if let Some(active) = envelope.active.as_mut() {
        active.muted |= !allow_microphone;
    }
    let merged = merged_json(local, validated.profile.settings.get())
        .map_err(|_| Failure::InvalidProfile)?;
    let profile = campfire_infrastructure::profile_backup::ExportProfile::new(
        serde_json::from_slice(&merged).map_err(|_| Failure::InvalidProfile)?,
        &validated.profile.room_key,
        &validated.profile.contacts_key,
        &validated.profile.access_decisions,
        &validated.profile.admission_delegations,
    );
    let combined =
        Zeroizing::new(serde_json::to_string(&profile).map_err(|_| Failure::InvalidProfile)?);
    let staged = Staged {
        envelope: Envelope {
            profile: serde_json::from_str(&combined).map_err(|_| Failure::InvalidProfile)?,
            ..envelope
        },
        accepted_at: timestamp(),
    };
    let bytes = Zeroizing::new(serde_json::to_vec(&staged).map_err(|_| Failure::InvalidProfile)?);
    if bytes.len() as u64 > MAX_PROFILE_PLAINTEXT_BYTES {
        return Err(Failure::InvalidProfile);
    }
    profile_keys::write_secret_file(
        directory,
        &directory.join(profile_keys::STAGED_HANDOFF),
        &bytes,
    )
    .map_err(|_| Failure::Storage)
}

pub(super) fn install(directory: &Path, bytes: &[u8]) -> Result<()> {
    let staged: Staged<'_> = serde_json::from_slice(bytes)?;
    let validated = staged.envelope.validate(directory)?;
    let settings = validated.profile.settings.get();
    profile_settings::validate_import(settings)?;
    // First activation only. Returning to a parked copy of the same identity
    // must not accumulate recovery folders on every round trip.
    if account(directory)? != Some(validated.owner) {
        profile_import::preserve_current(directory)?;
    }
    validated.policies.write()?;
    for (membership, invite) in staged.envelope.memberships.iter().zip(&validated.invites) {
        membership.apply(directory, invite, validated.owner)?;
    }
    profile_import::install(directory, &validated.profile, settings.as_bytes())?;
    let path = directory.join(profile_keys::SESSION_RESUME);
    if let Some(active) = staged.envelope.active {
        let resume = Resume {
            account: validated.owner,
            accepted_at: staged.accepted_at,
            active,
        };
        profile_keys::write_secret_file(
            directory,
            &path,
            &Zeroizing::new(serde_json::to_vec(&resume)?),
        )?;
    } else {
        remove_if_present(&path)?;
    }
    Ok(())
}

pub(super) fn resume(directory: &Path, bytes: &[u8]) -> Result<Option<Continuation>> {
    let resume: Resume = serde_json::from_slice(bytes)?;
    if account(directory)? != Some(resume.account) || timestamp().abs_diff(resume.accepted_at) > 120
    {
        return Ok(None);
    }
    Ok(Some(resume.active))
}
