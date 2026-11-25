use super::{Controller, DesktopRoomWorkspace, Intent};
use crate::{chat::direct_messages::compose_message, networking::contacts as actor};
use campfire_application::{
    contacts::{ContactId, Error, Event, Friend, Request, Workspace},
    session::QueueUnavailable,
};
use iroh::EndpointId;

impl Workspace for DesktopRoomWorkspace {
    fn try_contact_request(&mut self, request: Request) -> Result<(), QueueUnavailable> {
        self.queue(Intent::Contact(request))
    }

    fn poll_contact_event(&mut self) -> Option<Event> {
        self.contact_events.try_recv().ok()
    }
}

impl Controller {
    pub(super) fn send_contacts_snapshot(&self) {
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
                    id: *friend.address.id.as_bytes(),
                    name: friend.name.clone(),
                })
                .collect(),
        ));
    }

    pub(super) fn contact_request(&mut self, request: Request) {
        match request {
            Request::Manage(request) => self.manage_friend(request),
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
                self.send_direct(
                    contact,
                    compose_message(&text).map_err(|_| Error::InvalidMessage),
                );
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

    fn send_direct(
        &self,
        contact: ContactId,
        message: Result<campfire_application::contacts::Message, Error>,
    ) {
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
                Event::Online {
                    contact: *contact.as_bytes(),
                    online: presence.visible_to_friends(online),
                }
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
                        entries: entries.map_err(|_| Error::ReadHistory),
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
                        entry: entry.map_err(|_| Error::Send),
                    },
                }
            }
            actor::Event::Call { id, name, .. } if self.settings.accepts_contact(&id) => {
                self.notify_incoming_call(&name);
                return;
            }
            _ => return,
        };
        self.contact_output.send(event);
    }
}
