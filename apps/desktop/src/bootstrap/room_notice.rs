use crate::localization::tr;
use campfire_application::network_settings::binding::{
    BindingReason, ProfileBindingFailure, ServiceKind,
};
use campfire_application::room::admission::AdmissionFailure;
use campfire_application::room::notice::{
    ConnectionCause, ConnectionFailure, Delivery, Notice, Operation,
};

pub(super) fn text(notice: &Notice) -> Option<String> {
    let label = match notice {
        Notice::Clear => return None,
        Notice::Admission(failure) => admission(*failure),
        Notice::ReactionsSkipped(count) => {
            return Some(tr!(corrupt_reaction_entries_skipped, count));
        }
        Notice::Connection(operation, cause) => return Some(connection(*operation, cause)),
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

pub(super) fn connection(operation: Operation, cause: &ConnectionCause) -> String {
    let detail: &str = match cause {
        ConnectionCause::Transport(failure) => transport(*failure),
        ConnectionCause::Admission(failure) => admission(*failure),
        ConnectionCause::Binding(failure) => &binding(failure),
    };
    match operation {
        Operation::Room => tr!(iced_connection_room, detail),
        Operation::Contacts => tr!(iced_connection_contacts, detail),
        Operation::Call => tr!(iced_connection_call, detail),
        Operation::Dial => tr!(iced_connection_dial, detail),
        Operation::Incoming => tr!(iced_connection_incoming, detail),
    }
}

pub(super) fn admission(failure: AdmissionFailure) -> &'static str {
    match failure {
        AdmissionFailure::Rejected => tr!(iced_admission_rejected),
        AdmissionFailure::AwaitingApproval => tr!(iced_admission_awaiting_approval),
        AdmissionFailure::AccessRevoked => tr!(the_room_owner_revoked_access_for_this_key),
        AdmissionFailure::StaleAccessDecision => tr!(iced_admission_stale_access),
        AdmissionFailure::CannotPrepareInvitation => tr!(iced_admission_cannot_prepare_invitation),
        AdmissionFailure::InvitationExpired => tr!(iced_admission_invitation_expired),
        AdmissionFailure::InvitationFromFuture => tr!(iced_admission_invitation_from_future),
        AdmissionFailure::InvitationInvalid => tr!(iced_admission_invitation_invalid),
        AdmissionFailure::InvitationPrefix => tr!(iced_admission_invitation_prefix),
        AdmissionFailure::InvitationIncomplete => tr!(iced_admission_invitation_incomplete),
        AdmissionFailure::InvitationTooLong => tr!(iced_admission_invitation_too_long),
        AdmissionFailure::InvitationSignatureInvalid => tr!(iced_admission_invitation_signature),
        AdmissionFailure::InvitationIndirectRoute => tr!(iced_admission_invitation_indirect_route),
        AdmissionFailure::InvitationWrongRoom => tr!(iced_admission_invitation_wrong_room),
        AdmissionFailure::InvitationSuperseded => tr!(iced_admission_invitation_superseded),
        AdmissionFailure::InvitationCreatorOnly => tr!(iced_admission_invitation_creator_only),
        AdmissionFailure::PrivateCallNotInvited => tr!(iced_admission_private_call_not_invited),
        AdmissionFailure::PermitInvalid => tr!(iced_admission_permit_invalid),
        AdmissionFailure::PermitExpired => tr!(iced_admission_permit_expired),
        AdmissionFailure::AuthorityUnavailable => tr!(iced_admission_authority_unavailable),
        AdmissionFailure::AuthorityChanged => tr!(iced_admission_authority_changed),
        AdmissionFailure::AuthorityExpired => tr!(iced_admission_authority_expired),
        AdmissionFailure::AuthorityRevoked => tr!(iced_admission_authority_revoked),
        AdmissionFailure::PrivateCallDelegation => tr!(iced_admission_private_call_delegation),
        AdmissionFailure::AccessCreatorOnly => tr!(iced_admission_access_creator_only),
        AdmissionFailure::CreatorCannotRevokeSelf => tr!(iced_admission_creator_cannot_revoke_self),
        AdmissionFailure::DelegationCreatorOnly => {
            tr!(the_current_shared_room_s_owner_manages_permissions)
        }
        AdmissionFailure::PinsCreatorOnly => tr!(the_current_room_s_owner_manages_shared_pins),
        AdmissionFailure::ProtocolMismatch => tr!(iced_admission_protocol_mismatch),
        AdmissionFailure::IdentityMismatch => tr!(iced_admission_identity_mismatch),
        AdmissionFailure::LocalPolicyUnreadable => tr!(iced_admission_local_policy_unreadable),
        AdmissionFailure::LocalPolicyInvalid => tr!(iced_admission_local_policy_invalid),
        AdmissionFailure::LocalPolicyNewerVersion => tr!(iced_admission_local_policy_version),
        AdmissionFailure::InvalidPolicy => tr!(iced_admission_invalid_policy),
        AdmissionFailure::ClosedBeforeApproval => tr!(iced_admission_closed_before_approval),
    }
}

pub(super) fn binding(failure: &ProfileBindingFailure) -> String {
    let detail: &str = match &failure.reason {
        BindingReason::Adapter(reason) => &super::settings_copy::adapter_failure(reason),
        BindingReason::StartFailed => tr!(iced_binding_start_failed),
        BindingReason::AdapterQuicUnavailable => tr!(iced_binding_adapter_quic),
        BindingReason::SavedPortsUnreadable => tr!(iced_binding_read_ports),
        BindingReason::AdapterPortsUnavailable => tr!(iced_binding_adapter_ports),
        BindingReason::SavedPortsUnavailable => tr!(iced_binding_saved_ports),
        BindingReason::SavePortsFailed => tr!(iced_binding_save_ports),
        BindingReason::SharedPortUnavailable => tr!(the_shared_udp_port_is_unavailable),
    };
    match failure.service {
        ServiceKind::Room => tr!(iced_binding_room, detail),
        ServiceKind::Contacts => tr!(iced_binding_contacts, detail),
    }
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
    use campfire_application::network_settings::binding::AdapterFailure;

    #[test]
    fn call_protocol_failure_follows_the_interface_language() {
        let failed = Notice::Connection(
            Operation::Call,
            ConnectionCause::Transport(ConnectionFailure::IncompatibleVersion),
        );
        crate::localization::select("en");
        assert!(
            text(&failed)
                .unwrap()
                .starts_with("Could not start the call: The protocol versions are incompatible.")
        );
        crate::localization::select("ru");
        assert!(
            text(&failed)
                .unwrap()
                .starts_with("Звонок не начался: Несовместимая версия протокола.")
        );
        assert_eq!(text(&Notice::Clear), None);
    }

    #[test]
    fn admission_notices_keep_the_recovery_action_in_both_languages() {
        let rejected = Notice::Admission(AdmissionFailure::Rejected);
        let expired = Notice::Connection(
            Operation::Incoming,
            ConnectionCause::Admission(AdmissionFailure::InvitationExpired),
        );
        for (language, retry, renew) in [
            (
                "ru",
                "Вход не подтверждён. Чтобы отправить новый запрос, выйдите из комнаты и подключитесь снова.",
                "Входящее соединение: Срок приглашения истёк. Попросите создателя комнаты выдать новое приглашение.",
            ),
            (
                "en",
                "Entry was not approved. Leave the room and reconnect to send a new request.",
                "Incoming connection: The invite has expired. Ask the room owner for a new invite.",
            ),
        ] {
            crate::localization::select(language);
            assert_eq!(text(&rejected).as_deref(), Some(retry));
            assert_eq!(text(&expired).as_deref(), Some(renew));
        }
    }

    #[test]
    fn binding_notices_keep_the_service_and_the_selected_adapter_in_both_languages() {
        let room = Notice::Connection(
            Operation::Room,
            ConnectionCause::Binding(ProfileBindingFailure {
                service: ServiceKind::Room,
                reason: BindingReason::SavedPortsUnreadable,
            }),
        );
        let call = Notice::Connection(
            Operation::Call,
            ConnectionCause::Binding(ProfileBindingFailure {
                service: ServiceKind::Contacts,
                reason: BindingReason::Adapter(AdapterFailure::Unavailable("Wi-Fi".into())),
            }),
        );
        for (language, port_error, adapter_error) in [
            (
                "en",
                "Network error: Room network service. Could not read the saved UDP ports. The settings file is unchanged.",
                "Could not start the call: Friends network service. The adapter “Wi-Fi” is unavailable. Connect it or choose another one and restart Campfire.",
            ),
            (
                "ru",
                "Ошибка сети: Сетевая служба комнаты. Не удалось прочитать сохранённые UDP-порты. Файл настроек сохранён без изменений.",
                "Звонок не начался: Сетевая служба списка друзей. Адаптер «Wi-Fi» недоступен. Подключите его или выберите другой и перезапустите Campfire.",
            ),
        ] {
            crate::localization::select(language);
            assert_eq!(text(&room).as_deref(), Some(port_error));
            assert_eq!(text(&call).as_deref(), Some(adapter_error));
        }
    }
}
