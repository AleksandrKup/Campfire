use campfire_application::{
    profile::StartupNotice,
    room::{RoomError, notice::Notice},
};

/// Localized labels used by the room banner and the room-entry dialog.
#[derive(Clone, Copy)]
pub struct RoomStatusCopy {
    pub notice: fn(&Notice) -> Option<String>,
    pub error: fn(&RoomError) -> String,
}

/// Keep the cause while the banner or dialog is visible. Render once per event or language change.
pub(super) enum Status {
    Startup(StartupNotice),
    Text(String),
    Notice(Notice, String),
    Error(RoomError, String),
}

impl Status {
    pub(super) fn notice(notice: Notice, copy: RoomStatusCopy) -> Option<Self> {
        let label = (copy.notice)(&notice)?;
        Some(Self::Notice(notice, label))
    }

    pub(super) fn error(error: RoomError, copy: RoomStatusCopy) -> Self {
        let label = (copy.error)(&error);
        Self::Error(error, label)
    }

    pub(super) fn text(&self) -> &str {
        match self {
            Self::Startup(notice) => crate::localization::startup_notice(*notice),
            Self::Text(label) | Self::Notice(_, label) | Self::Error(_, label) => label,
        }
    }

    pub(super) fn translate(self, copy: RoomStatusCopy) -> Option<Self> {
        match self {
            Self::Notice(notice, _) => Self::notice(notice, copy),
            Self::Error(error, _) => Some(Self::error(error, copy)),
            fixed => Some(fixed),
        }
    }
}

impl From<&str> for Status {
    fn from(label: &str) -> Self {
        Self::Text(label.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::room::admission::AdmissionFailure;

    #[test]
    fn changing_language_refreshes_the_visible_reason_and_clear_removes_it() {
        let initial = RoomStatusCopy {
            notice: |_| Some("old banner".into()),
            error: |_| "old dialog".into(),
        };
        let changed = RoomStatusCopy {
            notice: |notice| match notice {
                Notice::Admission(AdmissionFailure::InvitationExpired) => Some("new banner".into()),
                Notice::Clear => None,
                other => panic!("unexpected notice {other:?}"),
            },
            error: |error| match error {
                RoomError::InvalidInvitation(AdmissionFailure::InvitationSignatureInvalid) => {
                    "new dialog".into()
                }
                other => panic!("unexpected error {other:?}"),
            },
        };
        let banner = Status::notice(
            Notice::Admission(AdmissionFailure::InvitationExpired),
            initial,
        )
        .unwrap();
        let dialog = Status::error(
            RoomError::InvalidInvitation(AdmissionFailure::InvitationSignatureInvalid),
            initial,
        );
        assert_eq!(banner.text(), "old banner");
        assert_eq!(dialog.text(), "old dialog");
        assert_eq!(banner.translate(changed).unwrap().text(), "new banner");
        assert_eq!(dialog.translate(changed).unwrap().text(), "new dialog");
        assert!(Status::notice(Notice::Clear, changed).is_none());
    }

    #[test]
    fn startup_notice_uses_the_selected_language_of_each_window() {
        use crate::localization::{select, startup_notice_in_language};
        use campfire_application::profile::Language;

        select(Language::Russian.code());
        let notice = Status::Startup(StartupNotice::SettingsRecovered);
        assert_eq!(notice.text(), "Настройки восстановлены из резервной копии.");
        assert_eq!(
            startup_notice_in_language(StartupNotice::SettingsRecovered, Language::English),
            "Settings were restored from backup."
        );
        assert_eq!(notice.text(), "Настройки восстановлены из резервной копии.");
        select(Language::English.code());
        assert_eq!(notice.text(), "Settings were restored from backup.");
    }
}
