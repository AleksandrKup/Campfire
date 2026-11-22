use super::{binding::ServiceKind, mode::EndpointMode};
use anyhow::{Context, Result, bail};
use iroh::{
    Endpoint, RelayMode, RelayUrl,
    defaults::prod,
    endpoint::{Builder, default_relay_mode},
};
use std::sync::OnceLock;

static GUI_ROOM_RELAY: OnceLock<RelaySelection> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RelaySelection {
    Auto,
    Europe,
    NorthAmericaEast,
}

impl RelaySelection {
    pub(super) fn from_environment() -> Result<Self> {
        match std::env::var("CAMPFIRE_TEST_RELAY_REGION") {
            Ok(value) => Self::parse(&value),
            Err(std::env::VarError::NotPresent) => Ok(Self::Auto),
            Err(error) => Err(error).context("Invalid CAMPFIRE_TEST_RELAY_REGION"),
        }
    }

    fn parse(value: &str) -> Result<Self> {
        match value {
            "auto" => Ok(Self::Auto),
            "eu" => Ok(Self::Europe),
            "na_east" => Ok(Self::NorthAmericaEast),
            _ => bail!("CAMPFIRE_TEST_RELAY_REGION must be auto, eu or na_east"),
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Europe => "eu",
            Self::NorthAmericaEast => "na_east",
        }
    }

    pub(super) fn mode(self) -> RelayMode {
        match self {
            Self::Auto => default_relay_mode(),
            Self::Europe => RelayMode::Custom(prod::default_eu_relay().into()),
            Self::NorthAmericaEast => RelayMode::Custom(prod::default_na_east_relay().into()),
        }
    }

    fn room_override(self, mode: EndpointMode, service: ServiceKind) -> Option<RelayMode> {
        (self != Self::Auto
            && mode == EndpointMode::Internet
            && matches!(service, ServiceKind::Room))
        .then(|| self.mode())
    }
}

pub(crate) fn initialize_isolated_gui() -> Result<()> {
    let selection = RelaySelection::from_environment()?;
    if selection != RelaySelection::Auto {
        GUI_ROOM_RELAY
            .set(selection)
            .map_err(|_| anyhow::anyhow!("GUI room relay region was already initialized"))?;
    }
    Ok(())
}

pub(super) fn configure_gui_room(
    builder: Builder,
    mode: EndpointMode,
    service: ServiceKind,
) -> Builder {
    match GUI_ROOM_RELAY
        .get()
        .and_then(|selection| selection.room_override(mode, service))
    {
        Some(relay) => builder.relay_mode(relay),
        None => builder,
    }
}

pub(super) fn report_gui_room_home_relay(endpoint: &Endpoint) {
    if let Some(selection) = GUI_ROOM_RELAY.get() {
        eprintln!(
            "GUI_ROOM_RELAY requested={} observed={}",
            selection.label(),
            home_relay_region(endpoint)
        );
    }
}

pub(super) fn relay_region(relay: &RelayUrl) -> &'static str {
    let host = relay.host_str().map(|host| host.trim_end_matches('.'));
    [
        (prod::EU_RELAY_HOSTNAME, "eu"),
        (prod::NA_EAST_RELAY_HOSTNAME, "na_east"),
        (prod::NA_WEST_RELAY_HOSTNAME, "na_west"),
        (prod::AP_RELAY_HOSTNAME, "asia_pacific"),
    ]
    .into_iter()
    .find_map(|(hostname, region)| (host == Some(hostname.trim_end_matches('.'))).then_some(region))
    .unwrap_or("none_or_other")
}

pub(super) fn home_relay_region(endpoint: &Endpoint) -> &'static str {
    endpoint
        .addr()
        .relay_urls()
        .map(relay_region)
        .find(|region| *region != "none_or_other")
        .unwrap_or("none_or_other")
}

#[test]
fn relay_selection_uses_only_the_requested_official_region() -> Result<()> {
    assert_eq!(RelaySelection::parse("auto")?, RelaySelection::Auto);
    for region in ["eu", "na_east"] {
        let selection = RelaySelection::parse(region)?;
        let relays: Vec<_> = selection.mode().relay_map().urls();
        assert_eq!(relays.len(), 1);
        assert_eq!(relay_region(&relays[0]), region);
    }
    assert!(RelaySelection::parse("").is_err());
    assert!(RelaySelection::parse("https://example.com").is_err());
    Ok(())
}

#[test]
fn gui_override_applies_only_to_an_explicit_internet_room() {
    for selection in [RelaySelection::Europe, RelaySelection::NorthAmericaEast] {
        assert!(
            selection
                .room_override(EndpointMode::Internet, ServiceKind::Room)
                .is_some()
        );
        assert!(
            selection
                .room_override(EndpointMode::Internet, ServiceKind::Contacts)
                .is_none()
        );
        for mode in [EndpointMode::Loopback, EndpointMode::LocalNetwork] {
            assert!(selection.room_override(mode, ServiceKind::Room).is_none());
        }
    }
    assert!(
        RelaySelection::Auto
            .room_override(EndpointMode::Internet, ServiceKind::Room)
            .is_none()
    );
}
