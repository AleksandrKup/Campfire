use super::{Controller, DesktopRoomWorkspace, Intent, Settings};
use crate::profile_settings::persist_preferences;
use campfire_application::{
    network_settings::{Event, Preferences, Request, Workspace},
    room::RoomEvent,
    session::QueueUnavailable,
};
use campfire_networking::vpn_bypass;

impl Workspace for DesktopRoomWorkspace {
    fn request_network_settings(&mut self, request: Request) -> Result<(), QueueUnavailable> {
        self.queue(Intent::NetworkSettings(request))
    }
}

pub fn read(settings: &Settings) -> Preferences {
    Preferences {
        bypass_vpn: settings.bypass_vpn,
        adapter: settings.vpn_adapter.clone(),
    }
}

impl Controller {
    pub(super) fn apply_network_settings(&mut self, request: Request) {
        let event = match request {
            Request::Refresh => Event::Refreshed {
                adapters: vpn_bypass::adapters(),
                route: self.contacts.network_route(),
            },
            Request::Save(preferences)
                if preferences.bypass_vpn && preferences.adapter.is_none() =>
            {
                Event::SaveFailed
            }
            Request::Save(preferences) => {
                let previous = read(&self.settings);
                self.settings.bypass_vpn = preferences.bypass_vpn;
                self.settings.vpn_adapter.clone_from(&preferences.adapter);
                match persist_preferences(&self.paths.settings, &self.settings) {
                    Ok(()) => Event::Saved(preferences),
                    Err(error) => {
                        eprintln!("network settings: {error:#}");
                        self.settings.bypass_vpn = previous.bypass_vpn;
                        self.settings.vpn_adapter = previous.adapter;
                        Event::SaveFailed
                    }
                }
            }
        };
        self.output.send(RoomEvent::NetworkSettings(event));
    }
}
