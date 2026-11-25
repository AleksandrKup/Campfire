use super::Campfire;
use crate::call_states::CallTarget;
use crate::file_drop::PendingFiles;
use crate::localization::tr;
use crate::networking::{contacts, room};
use eframe::egui;

pub(super) enum Message {
    Action(Action),
    Room(room::Event),
    Contact(contacts::Event),
    ConfirmFiles(PendingFiles),
}

impl Campfire {
    pub(super) fn update(&mut self, message: Message, context: &egui::Context) {
        match message {
            Message::Action(action) => {
                if let Err(error) = self.update_action(action, context) {
                    self.status = error.to_string();
                }
            }
            Message::Room(event) => self.update_room(event),
            Message::Contact(event) => self.update_contact(event),
            Message::ConfirmFiles(pending) => self.confirm_files(pending),
        }
    }

    fn confirm_files(&mut self, pending: PendingFiles) {
        if self.room.id.as_ref() == Some(&pending.room_id)
            && self.chat.channel == pending.channel()
            && let Some(handle) = &self.room.handle
        {
            let (queued, unsent) = pending.enqueue(handle);
            self.status = if unsent.is_some() {
                tr!(the_send_queue_is_unavailable_your_files_and_caption).into()
            } else {
                format!("Подготовка сообщения: файлов {queued}…")
            };
            self.file_drop.pending = unsent;
        } else {
            self.status = tr!(the_room_changed_files_were_not_sent).into();
        }
    }
}

pub(super) enum Action {
    PrepareOrganizerInvitation,
    SetAdmissionDelegation {
        room_id: String,
        member: iroh::PublicKey,
        may_admit: bool,
    },
    SetSharedPin {
        room_id: String,
        key: crate::chat::MessageKey,
        pinned: bool,
    },
    SetMemberAccess {
        member: iroh::PublicKey,
        revoked: bool,
    },
    ToggleGameOverlay,
    SetHistoryRetention(crate::history::retention::RetentionPeriod),
    RunHistoryCleanup,
    ExportDiagnostics,
    RefreshAudioDevices,
    InspectGraphicsAdapters,
    Create,
    Join,
    SelectRoom(usize),
    RemoveSavedRoom(String),
    LeaveRoom,
    JoinVoice,
    EndCall,
    ToggleMute,
    ToggleDeafen,
    ShowShare,
    PreviewShare,
    StartShare,
    StopShare,
    ToggleOwnStream,
    Watch(String),
    StopWatch(String),
    OpenStreamWindow(String),
    StreamMute(String),
    StreamVolume(String),
    VoiceVolume(String),
    ToggleFavorite(String),
    ToggleFavoriteRoom(String),
    Focus(String),
    ToggleFull,
    ToggleCallChat,
    Attach,
    #[cfg(windows)]
    PasteRoomImage,
    Send,
    MarkRoomRead(String),
    MarkChannelRead {
        room_id: String,
        channel: crate::chat::channels::TextChannel,
    },
    SelectTextChannel(crate::chat::channels::TextChannel),
    SelectVoiceChannel(crate::voice_channels::VoiceChannel),
    ReplyTo(crate::chat::replies::ReplyReference),
    Reveal(std::path::PathBuf),
    SteamName,
    AddFriend(String),
    AcceptFriend,
    DeclineFriend,
    ShowFriendRequest(String),
    CancelFriendRequest(String),
    ConfirmContactRemoval {
        id: String,
        block: bool,
    },
    RemoveContact {
        id: String,
        block: bool,
    },
    UnblockContact(String),
    CallRoom,
    StartSelectedCall {
        room_id: String,
        targets: Vec<CallTarget>,
    },
    CallFriend(String),
    PrivateCall(Vec<String>),
    CancelInvitation(CallTarget),
    DismissInvitation(CallTarget),
    JumpToMessage {
        room_id: String,
        message_key: crate::chat::MessageKey,
    },
    SetMessagePinned {
        room_id: String,
        key: crate::chat::MessageKey,
        pinned: bool,
    },
    SetReaction {
        room_id: String,
        change: crate::chat::reactions::ReactionChange,
    },
    AcceptCall,
    EditMessage {
        room_id: String,
        key: crate::chat::MessageKey,
    },
    DeleteMessage {
        room_id: String,
        key: crate::chat::MessageKey,
    },
    SubmitMessageChange {
        room_id: String,
        key: crate::chat::MessageKey,
        operation: crate::chat::revisions::MessageOperation,
    },
    DeclineCall,
}
