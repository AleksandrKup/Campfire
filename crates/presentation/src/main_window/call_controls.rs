use super::{MainWindow, Status};
use campfire_application::{
    calls as call_workspace, calls::Request as CallRequest, room::RoomWorkspace,
    room::VoiceRequest, room::VoiceState,
};

impl<Workspace: RoomWorkspace, Exporter> MainWindow<Workspace, Exporter> {
    pub(super) fn request_call(&mut self, request: CallRequest) -> bool {
        let switching_room = matches!(
            request,
            CallRequest::CallContacts(_)
                | CallRequest::CallFriend(_)
                | CallRequest::Answer { accept: true, .. }
        );
        let result = if switching_room {
            self.drafts
                .flush(&mut self.workspace, true)
                .and_then(|()| self.workspace.call(request))
        } else {
            self.workspace.call(request)
        };
        if let Err(error) = result {
            self.report_call_error(call_workspace::Error::Queue(error));
            return false;
        }
        true
    }

    pub(super) fn report_call_error(&mut self, error: call_workspace::Error) {
        self.status = Some((self.copy.call.error)(error).into());
    }

    pub(super) fn request_call_layout(
        &mut self,
        request: campfire_application::room::layout::Request,
    ) {
        if self.call_panel.layout_pending {
            return;
        }
        match self.workspace.call(CallRequest::Layout(request)) {
            Ok(()) => self.call_panel.layout_pending = true,
            Err(error) => self
                .report_call_layout_error(campfire_application::room::layout::Error::Queue(error)),
        }
    }

    pub(super) fn report_call_layout_error(
        &mut self,
        error: campfire_application::room::layout::Error,
    ) {
        self.status = Some((self.copy.call.layout_error)(error).into());
    }

    pub(super) fn set_confirmed_voice(&mut self, voice: VoiceState) {
        self.voice = voice;
        if let Some(local) = self
            .members
            .for_voice_update()
            .iter_mut()
            .find(|member| member.local)
        {
            local.sync_local_voice(voice);
        }
    }

    pub(super) fn reset_room_call_state(&mut self) {
        self.voice.channel = None;
        self.voice_pending = false;
        self.call_panel.selection = None;
        self.call_panel.reset_stage();
        self.screen_share.reset();
        self.participant_voice.close();
    }

    pub(super) fn call_stage_active(&self) -> bool {
        self.room.is_some()
            && (self.call_panel.voice_page
                || self.voice.channel.is_some()
                || self.screen_share.is_sharing()
                || self.screen_share.has_watchers()
                || self
                    .members
                    .iter()
                    .any(|member| member.sharing || member.voice_channel.is_some()))
    }

    pub(super) fn selected_voice_channel(&self) -> campfire_application::room::VoiceChannel {
        self.voice.channel.unwrap_or_else(|| {
            self.room
                .as_ref()
                .map_or_else(Default::default, |room| room.selected_voice_channel)
        })
    }

    pub(super) fn request_voice(&mut self, request: VoiceRequest) {
        if matches!(request, VoiceRequest::Join(channel) if self.voice.channel == Some(channel)) {
            self.call_panel.voice_page = true;
            return;
        }
        match self.workspace.voice(request) {
            Ok(()) => self.voice_pending = true,
            Err(error) => self.status = Some(Status::error(error, self.copy.room_status)),
        }
    }
}
