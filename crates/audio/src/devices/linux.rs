use std::{ffi::CStr, os::unix::net::UnixStream, time::Duration};

use anyhow::Result;
use campfire_application::devices::{AudioDevice, AudioDevices};
use cpal::{DeviceId, HostId};
use futures_executor::block_on;
use pulseaudio::{
    Client,
    protocol::port_info::{PortAvailable, PortInfo},
};

pub(super) fn devices() -> Result<AudioDevices> {
    let Some(client) = connect() else {
        let host = cpal::host_from_id(HostId::Alsa)?;
        return super::cpal_devices(&host, alsa_hardware);
    };

    // PulseAudio and pipewire-pulse expose the same endpoint IDs used by CPAL streams.
    let inputs = block_on(client.list_sources())?
        .into_iter()
        .filter(|source| {
            source.monitor_of_sink_index.is_none() && has_available_port(&source.ports)
        })
        .map(|source| pulse_device(&source.name, source.description.as_deref()))
        .collect();
    let outputs = block_on(client.list_sinks())?
        .into_iter()
        .filter(|sink| has_available_port(&sink.ports))
        .map(|sink| pulse_device(&sink.name, sink.description.as_deref()))
        .collect();
    Ok(AudioDevices { inputs, outputs })
}

fn connect() -> Option<Client> {
    let socket = UnixStream::connect(pulseaudio::socket_path_from_env()?).ok()?;
    // The native protocol client starts with a blocking handshake.
    let timeout = Some(Duration::from_secs(2));
    socket.set_read_timeout(timeout).ok()?;
    socket.set_write_timeout(timeout).ok()?;
    let cookie = pulseaudio::cookie_path_from_env().and_then(|path| std::fs::read(path).ok());
    Client::new_unix(c"Campfire device scan", socket, cookie).ok()
}

fn has_available_port(ports: &[PortInfo]) -> bool {
    ports.is_empty() || ports.iter().any(|port| port.available != PortAvailable::No)
}

fn pulse_device(name: &CStr, description: Option<&CStr>) -> AudioDevice {
    AudioDevice {
        id: DeviceId::new(HostId::PulseAudio, name.to_string_lossy()).to_string(),
        name: description.unwrap_or(name).to_string_lossy().into_owned(),
    }
}

fn alsa_hardware(id: &DeviceId) -> bool {
    // CPAL adds one numeric plughw entry per physical PCM with the probed direction.
    // Named hints also expose aliases and often don't declare a direction.
    id.id()
        .strip_prefix("plughw:CARD=")
        .and_then(|address| address.split_once(",DEV="))
        .is_some_and(|(card, device)| card.parse::<u32>().is_ok() && device.parse::<u32>().is_ok())
}
