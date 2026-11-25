use crate::profile_presence::ProfilePresence;
use campfire_infrastructure::profile_avatar::ProfileAvatar;
use iroh::EndpointAddr;
use serde::{Deserialize, Serialize};

#[derive(Clone)]
pub struct Profile {
    pub name: String,
    pub(crate) presence: ProfilePresence,
    pub(crate) avatar: Option<ProfileAvatar>,
}
impl From<&str> for Profile {
    fn from(name: &str) -> Self {
        Self {
            name: name.into(),
            presence: ProfilePresence::default(),
            avatar: None,
        }
    }
}
impl Profile {
    pub(crate) fn normalized(&self) -> Self {
        Self {
            name: normalized_display_name(&self.name).unwrap_or_else(|| "Друг".into()),
            presence: self.presence.normalized(),
            avatar: self.avatar.clone(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Friend {
    pub name: String,
    #[serde(rename = "addr")]
    pub address: EndpointAddr,
    pub room_peer: String,
    pub token: String,
}

pub(crate) fn normalized_display_name(value: &str) -> Option<String> {
    let visible: String = value
        .chars()
        .filter(|character| !character.is_control())
        .take(40)
        .collect();
    let trimmed = visible.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}
