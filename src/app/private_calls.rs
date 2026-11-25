use super::Campfire;
use crate::localization::tr;
use crate::{call_states::CallTarget, networking::room, voice_channels::VoiceChannel};
use anyhow::{Result, ensure};
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

impl Campfire {
    pub(super) fn send_pending_room_calls(&mut self) {
        if self.room.id.is_none()
            || matches!(
                self.room.router_mapping_status,
                Some(room::PortMappingStatus::Pending)
            )
        {
            return;
        }
        let friends = std::mem::take(&mut self.room.pending_private_friends);
        for friend in friends
            .into_iter()
            .chain(self.call.pending_friend_call.take())
        {
            if let Err(error) = self.send_friend_invitation(&friend) {
                self.status = error.to_string();
            }
        }
    }

    pub(super) fn start_private_call(&mut self, friend_ids: Vec<String>) -> Result<()> {
        let friend_ids: BTreeSet<_> = friend_ids.into_iter().collect();
        ensure!(!friend_ids.is_empty(), tr!(select_friends_to_call));
        let mut members = BTreeSet::new();
        let mut friends = Vec::new();
        for id in &friend_ids {
            let friend = self
                .settings
                .friends
                .iter()
                .find(|friend| friend.address.id.to_string() == *id)
                .ok_or_else(|| anyhow::anyhow!(tr!(friend_not_found)))?;
            ensure!(
                self.settings.accepts_contact(id) && self.friend_online.get(id) == Some(&true),
                tr!(friend_is_unavailable_for_a_call)
            );
            members.insert(friend.room_peer.parse::<iroh::PublicKey>()?);
            friends.push((id.clone(), friend.name.clone()));
        }
        self.leave_room();
        self.chat.clear_history();
        self.room.private_call = true;
        self.room.private_idle_since = Some(Instant::now());
        self.room.pending_name = Some(tr!(private_call).into());
        self.room.pending_private_friends = friend_ids.into_iter().collect();
        self.room.handle = Some(room::start_shared(
            self.paths.settings.clone(),
            self.settings.name.clone(),
            None,
            self.active_network_mode,
            Some(members),
            self.contacts
                .shared_endpoint
                .clone()
                .expect("App contacts own the shared UDP endpoint"),
            self.history_storage.clone(),
        ));
        self.call.pending_voice_channel = Some(VoiceChannel::General);
        for (id, name) in friends {
            self.call.outgoing_calls.start(
                CallTarget::Contact(id),
                name,
                room::random_id(),
                Instant::now(),
                None,
            );
        }
        self.status = tr!(preparing_private_call).into();
        self.friends_page = false;
        Ok(())
    }
    pub(super) fn poll_private_call(&mut self) {
        if !self.room.private_call {
            return;
        }
        if self.room.id.is_none() {
            if self
                .room
                .private_idle_since
                .is_some_and(|since| since.elapsed() >= Duration::from_secs(45))
            {
                self.leave_room();
                self.status = tr!(could_not_prepare_private_call).into();
            }
            return;
        }
        if empty_call_expired(
            &mut self.room.private_idle_since,
            self.room.members.len() > 1,
            Instant::now(),
        ) {
            self.leave_room();
            self.status = tr!(private_call_ended_because_everyone_else_left).into();
        }
    }
}

fn empty_call_expired(idle_since: &mut Option<Instant>, has_others: bool, now: Instant) -> bool {
    if has_others {
        *idle_since = None;
        return false;
    }
    now.saturating_duration_since(*idle_since.get_or_insert(now)) >= Duration::from_secs(30)
}
impl Campfire {
    pub(super) fn private_call_friend_ids(
        &self,
        targets: &BTreeSet<CallTarget>,
    ) -> Option<Vec<String>> {
        targets
            .iter()
            .map(|target| {
                let friend = self.settings.friends.iter().find(|friend| match target {
                    CallTarget::Contact(id) => friend.address.id.to_string() == *id,
                    CallTarget::RoomPeer(peer) => friend.room_peer == *peer,
                })?;
                let id = friend.address.id.to_string();
                (self.settings.accepts_contact(&id) && self.friend_online.get(&id) == Some(&true))
                    .then_some(id)
            })
            .collect()
    }
    pub(super) fn ensure_private_call_recipient(&self, friend_id: &str) -> Result<()> {
        if !self.room.private_call {
            return Ok(());
        }
        let invite = room::Invite::parse(&self.room.invite_output)?;
        let friend = self
            .settings
            .friends
            .iter()
            .find(|friend| friend.address.id.to_string() == friend_id)
            .ok_or_else(|| anyhow::anyhow!(tr!(friend_not_found)))?;
        let member = friend.room_peer.parse::<iroh::PublicKey>()?;
        ensure!(
            invite
                .private_call_members
                .as_ref()
                .is_some_and(|members| members.contains(&member)),
            tr!(start_a_new_private_call_to_invite_a_different)
        );
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_empty_call_waits_for_invites_and_reconnects_before_closing() {
        let now = Instant::now();
        let mut idle = None;
        assert!(!empty_call_expired(&mut idle, false, now));
        assert!(!empty_call_expired(
            &mut idle,
            false,
            now + Duration::from_secs(29)
        ));
        assert!(empty_call_expired(
            &mut idle,
            false,
            now + Duration::from_secs(30)
        ));
        assert!(!empty_call_expired(
            &mut idle,
            true,
            now + Duration::from_secs(31)
        ));
        assert!(idle.is_none());
        assert!(!empty_call_expired(
            &mut idle,
            false,
            now + Duration::from_secs(32)
        ));
        assert!(!empty_call_expired(
            &mut idle,
            false,
            now + Duration::from_secs(61)
        ));
        assert!(empty_call_expired(
            &mut idle,
            false,
            now + Duration::from_secs(62)
        ));
    }
    #[test]
    fn a_private_invitation_can_offer_a_voice_move_without_replacing_an_unanswered_call() {
        use super::super::calls::{CallState, IncomingCall};
        let mut state = CallState::new();
        state.in_voice = true;
        assert!(state.busy_for_incoming(false));
        assert!(!state.busy_for_incoming(true));
        let target = CallTarget::Contact("synthetic-friend".into());
        state.outgoing_calls.start(
            target,
            "Friend".into(),
            room::random_id(),
            Instant::now(),
            None,
        );
        assert!(state.busy_for_incoming(true));
        state.outgoing_calls.entries.clear();
        state.incoming_call = Some(IncomingCall {
            name: "Waiting friend".into(),
            voice_channel: VoiceChannel::General,
            invite: None,
            target: CallTarget::RoomPeer("synthetic-peer".into()),
            call_id: Some(room::random_id()),
            expires: Instant::now() + Duration::from_secs(30),
        });
        assert!(state.busy_for_incoming(true));
        state.incoming_call = None;
        assert!(!state.busy_for_incoming(true));
    }
}

#[cfg(test)]
mod ui_fixture;
