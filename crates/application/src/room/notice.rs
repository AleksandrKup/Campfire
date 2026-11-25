//! Room notices carry causes and operation context to the presentation boundary.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Clear,
    Connecting,
    SettingsSaveFailed,
    InvitationEncodeFailed,
    HistoryReadFailed,
    ReactionsSkipped(u64),
    RevisionFailed,
    CreatorUnavailable,
    Connection(Operation, ConnectionCause),
    RouteCacheUnreadable,
    WaitingForMembers,
    Reconnecting,
    AwaitingAdmission,
    MessageTooLong,
    InvalidRevision,
    InvalidReaction,
    QueueFull(Delivery),
    FilesNotSent,
    DownloadCancelled,
    DownloadFailed,
    SenderOffline,
    RingFailed,
    RecipientsUnavailable,
    NoOtherMembers,
    EveryoneInCall,
    HistoryWritePending,
    /// Explicit detail from older admission and profile validation APIs.
    Reported(String),
}

impl Notice {
    pub fn reported(&self) -> Option<&str> {
        match self {
            Self::Reported(detail) | Self::Connection(_, ConnectionCause::Reported(detail)) => {
                Some(detail)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Message,
    Revision,
    Reaction,
    Files,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Room,
    Contacts,
    Call,
    Dial,
    Incoming,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionCause {
    Transport(ConnectionFailure),
    Reported(String),
}

/// Classified transport failures exclude endpoint addresses and remote reason strings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionFailure {
    IncompatibleVersion,
    TimedOut,
    NoRoute,
    Closed,
    Refused,
    LocalSessionClosed,
    SelfConnection,
    Authentication,
    Protocol,
    LocalNetworkUnavailable,
    PermissionDenied,
    OperationFailed,
    Unavailable,
}
