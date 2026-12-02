use super::{Controller, DesktopRoomWorkspace, EVENTS_PER_TICK, Intent};
use campfire_application::{
    contacts::{ContactId, Error, Event, Friend, Message, Request, Workspace},
    room::RoomEvent,
    session::{EventSource, QueueUnavailable},
};
use campfire_networking::contacts as actor;
use campfire_networking::identity::EndpointId;

impl Workspace for DesktopRoomWorkspace {
    fn try_contact_request(&mut self, request: Request) -> Result<(), QueueUnavailable> {
        self.queue(Intent::Contact(request))
    }

    fn poll_contact_event(&mut self) -> Option<Event> {
        self.worker.contact_event()
    }
}

impl Controller {
    pub(super) fn send_contacts_snapshot(&self) {
        self.contact_output.send(Event::VoiceGains(
            self.settings
                .voice_volumes
                .iter()
                .map(|(peer, percent)| (peer.clone(), *percent))
                .collect(),
        ));
        self.contact_output.send(Event::Friends(
            self.settings
                .friends
                .iter()
                .filter(|friend| {
                    !self
                        .settings
                        .blocked_contacts
                        .contains_key(&friend.address.id.to_string())
                })
                .map(|friend| Friend {
                    room_peer: friend.room_peer.clone(),
                    avatar: self.friend_avatars.get(friend.address.id).cloned(),
                    id: *friend.address.id.as_bytes(),
                    name: friend.name.clone(),
                })
                .collect(),
        ));
    }

    pub(super) fn contact_request(&mut self, request: Request) {
        match request {
            Request::Manage(request) => self.manage_friend(request),
            Request::SetVoiceGain(gain) => {
                let result = self.save_friend_voice_gain(gain);
                self.contact_output.send(Event::VoiceGain(result));
            }
            Request::ReadHistory(contact) => {
                let result = self
                    .send_contact_command(contact, |id| Ok(actor::Command::ReadDirectHistory(id)));
                if let Err(error) = result {
                    self.contact_output.send(Event::History {
                        contact,
                        entries: Err(error),
                    });
                }
            }
            Request::Send { contact, text } => {
                let message = Message::new(
                    &text,
                    campfire_infrastructure::random_id(),
                    crate::clock::timestamp(),
                );
                self.send_direct(contact, message.map_err(|_| Error::InvalidMessage));
            }
            Request::Retry { contact, message } => {
                self.send_direct(
                    contact,
                    message
                        .validate()
                        .map(|()| message)
                        .map_err(|_| Error::InvalidMessage),
                );
            }
        }
    }

    fn send_direct(&self, contact: ContactId, message: Result<Message, Error>) {
        let result = self.send_contact_command(contact, |id| {
            Ok(actor::Command::SendDirectText {
                contact: id,
                message: message?,
            })
        });
        if let Err(error) = result {
            self.contact_output.send(Event::Sent {
                contact,
                entry: Err(error),
            });
        }
    }

    fn send_contact_command(
        &self,
        contact: ContactId,
        command: impl FnOnce(EndpointId) -> Result<actor::Command, Error>,
    ) -> Result<(), Error> {
        let id = EndpointId::from_bytes(&contact).map_err(|_| Error::ContactUnavailable)?;
        if !self.settings.accepts_contact(&id.to_string()) {
            return Err(Error::ContactUnavailable);
        }
        self.contacts
            .commands()
            .try_send(command(id)?)
            .map_err(Error::Queue)
    }

    pub(super) fn forward_contact_event(&mut self, event: actor::Event) {
        let event = match event {
            actor::Event::Online {
                id,
                online,
                presence,
                advertised,
            } if self.settings.accepts_contact(&id) => {
                let Ok(contact) = id.parse::<EndpointId>() else {
                    return;
                };
                if let Some(profile) = advertised.filter(|profile| profile.address.id == contact) {
                    self.refresh_friend_profile(profile);
                }
                if presence.mode == campfire_application::profile::status::Mode::Invisible {
                    self.invisible_contacts.insert(contact);
                } else {
                    self.invisible_contacts.remove(&contact);
                }
                let online = presence.visible_to_friends(online);
                self.contact_call_presence(&id, online);
                Event::Online {
                    contact: *contact.as_bytes(),
                    online,
                    presence: if online {
                        presence.for_contacts()
                    } else {
                        campfire_application::profile::status::ProfilePresence {
                            mode: presence.mode,
                            ..Default::default()
                        }
                    },
                }
            }
            actor::Event::Avatar { id, avatar } if self.settings.accepts_contact(&id) => {
                if self.friend_avatars.receive(&id, avatar) {
                    self.send_contacts_snapshot();
                }
                return;
            }
            actor::Event::Direct(event) => {
                let contact = match &event {
                    actor::DirectEvent::History { contact, .. }
                    | actor::DirectEvent::Received { contact, .. }
                    | actor::DirectEvent::Sent { contact, .. } => contact,
                };
                if !self.settings.accepts_contact(&contact.to_string()) {
                    return;
                }
                let contact = *contact.as_bytes();
                match event {
                    actor::DirectEvent::History { entries, .. } => Event::History {
                        contact,
                        entries: entries.map_err(|error| {
                            eprintln!("read direct message history: {error:#}");
                            Error::ReadHistory
                        }),
                    },
                    actor::DirectEvent::Received { entry, .. } => {
                        if let Some(friend) = self
                            .settings
                            .friends
                            .iter()
                            .find(|friend| friend.address.id.as_bytes() == &contact)
                        {
                            self.notify_direct(contact, &friend.name, &entry.message.text);
                        }
                        Event::Received { contact, entry }
                    }
                    actor::DirectEvent::Sent { entry, .. } => Event::Sent {
                        contact,
                        entry: entry.map_err(|error| {
                            eprintln!("send direct message: {error:#}");
                            Error::Send
                        }),
                    },
                }
            }
            actor::Event::Call {
                id,
                name,
                call_id,
                invite,
                channel,
            } => {
                self.receive_call(
                    campfire_domain::calls::CallTarget::Contact(id),
                    name,
                    call_id,
                    Some(invite),
                    channel,
                );
                return;
            }
            actor::Event::Answer {
                id,
                accepted,
                signal,
            } if self.settings.accepts_contact(&id) => {
                self.call_answered(
                    campfire_domain::calls::CallTarget::Contact(id),
                    signal,
                    accepted,
                );
                return;
            }
            actor::Event::CallDelivered {
                id,
                call_id,
                structured,
            } => {
                self.contact_call_delivered(id, &call_id, structured);
                return;
            }
            actor::Event::CallFailed { id, call_id } => {
                self.contact_call_failed(id, &call_id);
                return;
            }
            _ => return,
        };
        self.contact_output.send(event);
    }

    pub(super) fn poll_contacts(&mut self) {
        self.publish_pending_friends();
        if self.contact_profile_pending {
            let activity = self.public_game();
            self.contact_profile_pending = matches!(
                self.contacts.commands().try_send_with(&mut || {
                    let mut profile = self.settings.contact_profile();
                    profile.presence.activity = activity.clone();
                    actor::Command::Profile(profile)
                }),
                Err(QueueUnavailable::Full)
            );
        }
        let mut route_changed = false;
        for _ in 0..EVENTS_PER_TICK {
            match self.contacts.try_event() {
                Some(actor::Event::Ready(address)) => {
                    route_changed = true;
                    if let Some(session) = &self.room {
                        session.connection.publish_contact(address.clone());
                    }
                    self.contact_address = Some(address);
                    self.send_management_snapshot();
                }
                Some(actor::Event::RouterMappingChanged) => route_changed = true,
                Some(actor::Event::Status(status)) => self.output.send(RoomEvent::Status(status)),
                Some(event) => self.forward_contact_event(event),
                None => break,
            }
        }
        if route_changed {
            self.output.send(RoomEvent::NetworkSettings(
                campfire_application::network_settings::Event::RouteChanged(
                    self.contacts.network_route(),
                ),
            ));
        }
    }

    pub(super) fn public_game(&self) -> Option<String> {
        self.game_activity.public_name(
            &self.settings.game_activity,
            self.settings.profile_presence.mode
                != campfire_application::profile::status::Mode::Invisible,
        )
    }
}
