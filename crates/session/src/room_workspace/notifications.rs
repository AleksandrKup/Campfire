use super::{Controller, DesktopRoomWorkspace, Intent, Settings};
use crate::{chat::ChatMessage, profile_settings::persist_preferences};
use campfire_application::{
    chat::mentions,
    notifications::{
        Attention, Event, Kind, Origin, Preferences, Request, Sender, Sound, Workspace,
    },
    room::RoomEvent,
    session::QueueUnavailable,
};
use campfire_audio::Audio;
use campfire_networking::contact_model::Friend;
use std::collections::HashSet;
use std::time::{Duration, Instant};

impl Workspace for DesktopRoomWorkspace {
    fn request_notifications(&mut self, request: Request) -> Result<(), QueueUnavailable> {
        self.queue(Intent::Notifications(request))
    }
}

pub(super) struct Playing {
    audio: Audio,
    until: Instant,
}

pub fn read(settings: &Settings) -> Preferences {
    Preferences {
        desktop: settings.desktop_notifications,
        sounds: settings.notification_sounds,
    }
}

pub(super) fn message_attention(
    copy: &dyn campfire_application::session::DesktopCopy,
    settings: &Settings,
    own_id: &str,
    message: &ChatMessage,
    mention_names: impl FnOnce() -> std::collections::HashMap<String, String>,
    avatar: impl FnOnce() -> Option<campfire_application::profile::Avatar>,
) -> Option<Attention> {
    let preferences = settings.desktop_notifications;
    if !preferences.enabled
        || !preferences.messages
        || !settings.profile_presence.mode.allows_ringtone()
        || message.author == own_id
        || message.is_deleted()
        || crate::clock::timestamp().saturating_sub(message.timestamp) > 60
        || (message.text.trim().is_empty() && !message.has_files() && message.media.is_none())
    {
        return None;
    }
    let mentioned = mentions::addresses(&message.text, own_id);
    if preferences.mentions_only && !mentioned {
        return None;
    }
    let preview = preferences.show_content.then(|| {
        let text = if !message.text.trim().is_empty() {
            message
                .media
                .as_ref()
                .and_then(|media| {
                    copy.chat_media_caption(&message.text, media.kind(), media.name())
                })
                .unwrap_or_else(|| {
                    if message.text.contains("<@") {
                        mentions::display_text(&message.text, &mention_names())
                            .chars()
                            .take(180)
                            .collect()
                    } else {
                        message.text.chars().take(180).collect()
                    }
                })
        } else if message.has_files() {
            copy.files_caption(message.files().count())
        } else {
            copy.image_caption()
        };
        if mentioned {
            copy.mention_caption(&text)
        } else {
            text
        }
    });
    Some(Attention {
        kind: if mentioned {
            Kind::Mention
        } else {
            Kind::Message
        },
        origin: Origin::Room(message.channel),
        sender: preferences.show_content.then(|| Sender {
            name: message.name.clone(),
            avatar: avatar(),
        }),
        preview,
    })
}

impl Controller {
    pub(super) fn apply_notifications(&mut self, request: Request) {
        let event = match request {
            Request::Save(mut preferences) => {
                preferences.sounds.volume_percent = preferences.sounds.volume_percent.min(100);
                let previous = read(&self.settings);
                self.settings.desktop_notifications = preferences.desktop;
                self.settings.notification_sounds = preferences.sounds;
                match persist_preferences(&self.paths.settings, &self.settings) {
                    Ok(()) => {
                        if let Some(session) = &self.room {
                            session.voice.configure_notifications(preferences.sounds);
                        }
                        if let Some(preview) = &self.notification_audio {
                            preview
                                .audio
                                .configure_notification_sounds(preferences.sounds);
                        }
                        Some(Event::Saved(preferences))
                    }
                    Err(error) => {
                        eprintln!("notification preferences: {error:#}");
                        self.settings.desktop_notifications = previous.desktop;
                        self.settings.notification_sounds = previous.sounds;
                        Some(Event::SaveFailed)
                    }
                }
            }
            Request::Preview {
                sound,
                volume_percent,
            } => self
                .play_attention_sound(sound, volume_percent)
                .err()
                .map(|_| Event::PreviewFailed),
        };
        if let Some(event) = event {
            self.output.send(RoomEvent::NotificationsChanged(event));
        }
    }

    pub(super) fn poll_attention_sound(&mut self) {
        if self
            .notification_audio
            .as_ref()
            .is_some_and(|sound| Instant::now() >= sound.until)
        {
            self.notification_audio = None;
        }
    }

    fn play_attention_sound(&mut self, sound: Sound, volume_percent: u16) -> anyhow::Result<()> {
        if volume_percent == 0 {
            return Ok(());
        }
        if self
            .room
            .as_ref()
            .is_some_and(|session| session.voice.play_attention_sound(sound, volume_percent))
        {
            return Ok(());
        }

        let until = Instant::now() + Duration::from_secs(2);
        if let Some(playing) = &mut self.notification_audio {
            playing.audio.change_output(&self.settings.output_device)?;
            playing.until = until;
            playing.audio.play_attention_sound(sound, volume_percent);
        } else {
            let audio = Audio::open(&self.settings.output_device)?;
            audio.play_attention_sound(sound, volume_percent);
            self.notification_audio = Some(Playing { audio, until });
        }
        Ok(())
    }

    pub(super) fn notify_direct(
        &self,
        contact: campfire_application::contacts::ContactId,
        sender: &str,
        text: &str,
    ) {
        let settings = self.settings.desktop_notifications;
        if settings.enabled
            && settings.messages
            && !settings.mentions_only
            && self.settings.profile_presence.mode.allows_ringtone()
        {
            self.output.send(RoomEvent::Attention(Attention {
                kind: Kind::Message,
                origin: Origin::Direct(contact),
                preview: settings
                    .show_content
                    .then(|| text.chars().take(180).collect()),
                sender: settings.show_content.then(|| Sender {
                    name: sender.to_owned(),
                    avatar: campfire_networking::identity::EndpointId::from_bytes(&contact)
                        .ok()
                        .and_then(|id| self.friend_avatars.get(id))
                        .cloned(),
                }),
            }));
        }
    }

    pub(super) fn notify_incoming_call(
        &self,
        target: &campfire_domain::calls::CallTarget,
        sender: &str,
    ) {
        if !self.settings.profile_presence.mode.allows_ringtone() {
            return;
        }
        let settings = self.settings.desktop_notifications;
        if settings.enabled && settings.calls {
            use campfire_domain::calls::CallTarget;
            let preview = settings
                .show_content
                .then(|| self.copy.incoming_call_caption());
            let sender = settings.show_content.then(|| {
                let avatar = match target {
                    CallTarget::Contact(id) => id
                        .parse()
                        .ok()
                        .and_then(|contact| self.friend_avatars.get(contact)),
                    CallTarget::RoomPeer(id) => self
                        .room
                        .as_ref()
                        .and_then(|room| room.avatars.get(id.parse().ok()?))
                        .or_else(|| {
                            self.settings
                                .friends
                                .iter()
                                .find(|friend| &friend.room_peer == id)
                                .and_then(|friend| self.friend_avatars.get(friend.address.id))
                        }),
                };
                Sender {
                    name: sender.to_owned(),
                    avatar: avatar.cloned(),
                }
            });
            self.output.send(RoomEvent::Attention(Attention {
                kind: Kind::Call,
                origin: Origin::Call,
                sender,
                preview,
            }));
        }
    }

    pub(super) fn visible_friend_peers(&self) -> impl Iterator<Item = String> + '_ {
        use campfire_application::profile::status::Mode;

        self.room.iter().flat_map(|room| {
            room.members
                .iter()
                .filter(|member| member.presence.profile.mode != Mode::Invisible)
                .map(|member| member.address.id.to_string())
                .filter(|id| id != &room.own_id)
        })
    }

    pub(super) fn friend_is_online(
        &self,
        friend: &Friend,
        visible_members: &HashSet<String>,
    ) -> bool {
        let id = friend.address.id;
        self.calls.online(&id.to_string())
            || (!self.invisible_contacts.contains(&id)
                && visible_members.contains(&friend.room_peer))
    }

    pub(super) fn poll_friend_notifications(&mut self) {
        let now = Instant::now();
        if !self
            .friend_notifications
            .begin_poll(self.settings.desktop_notifications.friends_online, now)
        {
            return;
        }
        let friends = &self.settings.friends;
        let known: std::collections::HashSet<_> =
            friends.iter().map(|friend| friend.address.id).collect();
        self.friend_notifications.retain(|id| known.contains(&id));
        self.invisible_contacts.retain(|id| known.contains(id));
        let visible_members: HashSet<_> = self.visible_friend_peers().collect();
        let silent =
            self.calls.has_incoming() || !self.settings.profile_presence.mode.allows_ringtone();
        for friend in friends {
            let id = friend.address.id;
            let online = self.friend_is_online(friend, &visible_members);
            if self.friend_notifications.observe(id, online, silent, now) {
                self.output.send(RoomEvent::Attention(Attention {
                    kind: Kind::FriendOnline,
                    origin: Origin::FriendOnline,
                    sender: Some(Sender {
                        name: friend.name.clone(),
                        avatar: self.friend_avatars.get(id).cloned(),
                    }),
                    preview: None,
                }));
            }
        }
    }

    pub(super) fn poll_call_ringtone(&mut self, incoming: bool, now: Instant) {
        let sounds = self.settings.notification_sounds;
        if !incoming
            || !sounds.ringtone
            || sounds.volume_percent == 0
            || !self.settings.profile_presence.mode.allows_ringtone()
        {
            self.stop_call_ringtone();
        } else if self
            .last_ringtone
            .is_none_or(|last| now.saturating_duration_since(last) >= Duration::from_secs(3))
        {
            self.last_ringtone = Some(now);
            if let Err(error) = self.play_attention_sound(Sound::Ringtone, sounds.volume_percent) {
                eprintln!("ringtone: {error:#}");
            }
        }
    }

    pub(super) fn stop_call_ringtone(&mut self) {
        if self.last_ringtone.take().is_none() {
            return;
        }
        if let Some(session) = &self.room {
            session.voice.stop_ringtone();
        }
        if let Some(playing) = &self.notification_audio {
            playing.audio.stop_ringtone();
        }
    }
}
