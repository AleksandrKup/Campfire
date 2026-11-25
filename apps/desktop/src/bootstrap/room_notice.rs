use crate::localization::tr;
use campfire_application::room::notice::{
    ConnectionCause, ConnectionFailure, Delivery, Notice, Operation,
};

pub(super) fn text(notice: Notice) -> Option<String> {
    let label = match notice {
        Notice::Clear => return None,
        Notice::Reported(text) => return Some(text),
        Notice::ReactionsSkipped(count) => {
            return Some(tr!(corrupt_reaction_entries_skipped, count));
        }
        Notice::Connection(operation, cause) => {
            let detail = match &cause {
                ConnectionCause::Transport(failure) => transport(*failure),
                ConnectionCause::Reported(text) => text,
            };
            return Some(match operation {
                Operation::Room => tr!(iced_connection_room, detail),
                Operation::Contacts => tr!(iced_connection_contacts, detail),
                Operation::Call => tr!(iced_connection_call, detail),
                Operation::Dial => tr!(iced_connection_dial, detail),
                Operation::Incoming => tr!(iced_connection_incoming, detail),
            });
        }
        Notice::QueueFull(delivery) => match delivery {
            Delivery::Message => tr!(iced_queue_full_message),
            Delivery::Revision => tr!(iced_queue_full_revision),
            Delivery::Reaction => tr!(iced_queue_full_reaction),
            Delivery::Files => tr!(iced_queue_full_files),
        },
        Notice::Connecting => tr!(connecting_to_room),
        Notice::SettingsSaveFailed => tr!(could_not_save_settings),
        Notice::InvitationEncodeFailed => tr!(could_not_create_an_invite_try_again),
        Notice::HistoryReadFailed => tr!(could_not_read_message_history),
        Notice::RevisionFailed => tr!(iced_chat_change_failed),
        Notice::WaitingForMembers => tr!(room_saved_waiting_for_members),
        Notice::MessageTooLong => tr!(message_too_long_shorten_it_or_send_it_as),
        Notice::DownloadCancelled => tr!(download_canceled),
        Notice::DownloadFailed => tr!(iced_file_download_failed),
        Notice::CreatorUnavailable => tr!(iced_room_creator_unavailable),
        Notice::RouteCacheUnreadable => tr!(iced_room_route_cache_unreadable),
        Notice::Reconnecting => tr!(iced_room_reconnecting),
        Notice::AwaitingAdmission => tr!(iced_room_awaiting_admission),
        Notice::InvalidRevision => tr!(iced_room_invalid_revision),
        Notice::InvalidReaction => tr!(iced_room_invalid_reaction),
        Notice::FilesNotSent => tr!(iced_room_files_not_sent),
        Notice::SenderOffline => tr!(iced_room_sender_offline),
        Notice::RingFailed => tr!(iced_room_ring_failed),
        Notice::RecipientsUnavailable => tr!(iced_room_recipients_unavailable),
        Notice::NoOtherMembers => tr!(iced_room_no_other_members),
        Notice::EveryoneInCall => tr!(iced_room_everyone_in_call),
        Notice::HistoryWritePending => tr!(iced_room_history_write_pending),
    };
    Some(label.into())
}

fn transport(failure: ConnectionFailure) -> &'static str {
    match failure {
        ConnectionFailure::IncompatibleVersion => tr!(iced_transport_incompatible_version),
        ConnectionFailure::TimedOut => tr!(iced_transport_timed_out),
        ConnectionFailure::NoRoute => tr!(iced_transport_no_route),
        ConnectionFailure::Closed => tr!(iced_transport_closed),
        ConnectionFailure::Refused => tr!(iced_transport_refused),
        ConnectionFailure::LocalSessionClosed => tr!(iced_transport_local_session_closed),
        ConnectionFailure::SelfConnection => tr!(iced_transport_self_connection),
        ConnectionFailure::Authentication => tr!(iced_transport_authentication),
        ConnectionFailure::Protocol => tr!(iced_transport_protocol),
        ConnectionFailure::LocalNetworkUnavailable => tr!(iced_transport_local_network_unavailable),
        ConnectionFailure::PermissionDenied => tr!(iced_transport_permission_denied),
        ConnectionFailure::OperationFailed => tr!(iced_transport_operation_failed),
        ConnectionFailure::Unavailable => tr!(iced_transport_unavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_protocol_failure_follows_the_interface_language() {
        let failed = Notice::Connection(
            Operation::Call,
            ConnectionCause::Transport(ConnectionFailure::IncompatibleVersion),
        );
        crate::localization::select("en");
        assert!(
            text(failed.clone())
                .unwrap()
                .starts_with("Could not start the call: The protocol versions are incompatible.")
        );
        crate::localization::select("ru");
        assert!(
            text(failed)
                .unwrap()
                .starts_with("Звонок не начался: Несовместимая версия протокола.")
        );
        assert_eq!(text(Notice::Clear), None);
    }
}
