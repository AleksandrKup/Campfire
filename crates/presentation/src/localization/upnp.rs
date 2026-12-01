use super::{settings_copy::adapter_failure, tr};
use campfire_application::network_settings::upnp::{MappingFailure, MappingReason, RequestFailure};
use std::borrow::Cow;

pub(super) fn failure(failure: &MappingFailure) -> Cow<'static, str> {
    match failure {
        MappingFailure::Open(reason) => detail(reason),
        MappingFailure::Renew(reason) => tr!(iced_upnp_renewal_failed, detail(reason)).into(),
    }
}

fn detail(reason: &MappingReason) -> Cow<'static, str> {
    match reason {
        MappingReason::NoIpv4Socket => tr!(iced_upnp_no_ipv4_socket),
        MappingReason::Adapter(failure) => return adapter_failure(failure).into(),
        MappingReason::DefaultRouteUnavailable => tr!(iced_upnp_default_route_unavailable),
        MappingReason::UnsupportedRoute => tr!(iced_upnp_unsupported_route),
        MappingReason::NoGatewayIpv4 => tr!(iced_upnp_no_gateway_ipv4),
        MappingReason::NoAdapterIpv4 => tr!(iced_upnp_no_adapter_ipv4),
        MappingReason::DiscoveryTimedOut => tr!(iced_upnp_discovery_timed_out),
        MappingReason::DiscoveryFailed => tr!(iced_upnp_discovery_failed),
        MappingReason::NoWanService => tr!(iced_upnp_no_wan_service),
        MappingReason::TemporaryLeaseUnsupported => tr!(iced_upnp_temporary_lease_unsupported),
        MappingReason::ExternalIp(failure) => match failure {
            RequestFailure::TimedOut => tr!(iced_upnp_external_ip_timed_out),
            RequestFailure::NotAuthorized => tr!(iced_upnp_external_ip_not_authorized),
            RequestFailure::InvalidResponse => tr!(iced_upnp_external_ip_invalid_response),
            RequestFailure::RequestRejected(code) => {
                return tr!(iced_upnp_external_ip_request_rejected, code).into();
            }
            RequestFailure::UnsupportedAction => tr!(iced_upnp_external_ip_unsupported_action),
            RequestFailure::RequestFailed => tr!(iced_upnp_external_ip_request_failed),
        },
        MappingReason::ExternalIpv4Unavailable => tr!(iced_upnp_external_ipv4_unavailable),
        MappingReason::ExternalIpv4NotPublic => tr!(iced_upnp_external_ipv4_not_public),
        MappingReason::NoPortsAvailable => tr!(iced_upnp_no_ports_available),
        MappingReason::PortInUse => tr!(iced_upnp_port_in_use),
        MappingReason::SamePortRequired => tr!(iced_upnp_same_port_required),
        MappingReason::ZeroExternalPort => tr!(iced_upnp_zero_external_port),
        MappingReason::PortRequest(failure) => match failure {
            RequestFailure::TimedOut => tr!(iced_upnp_request_timed_out),
            RequestFailure::NotAuthorized => tr!(iced_upnp_not_authorized),
            RequestFailure::InvalidResponse => tr!(iced_upnp_invalid_response),
            RequestFailure::RequestRejected(code) => {
                return tr!(iced_upnp_request_rejected, code).into();
            }
            RequestFailure::UnsupportedAction => tr!(iced_upnp_unsupported_action),
            RequestFailure::RequestFailed => tr!(iced_upnp_request_failed),
        },
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::profile::Language;

    #[test]
    fn upnp_notices_keep_open_and_renewal_reasons_in_each_language() {
        let cases = [
            (
                MappingFailure::Open(MappingReason::NoWanService),
                [
                    "The router did not advertise a suitable UPnP WAN service.",
                    "Роутер не объявил подходящий WAN-сервис UPnP.",
                ],
            ),
            (
                MappingFailure::Open(MappingReason::ExternalIp(RequestFailure::NotAuthorized)),
                [
                    "The router denied access to its external IP address over UPnP.",
                    "Роутер запретил чтение внешнего IP-адреса через UPnP.",
                ],
            ),
            (
                MappingFailure::Open(MappingReason::DiscoveryTimedOut),
                [
                    "The router did not respond to UPnP discovery.",
                    "Роутер не ответил на поиск UPnP.",
                ],
            ),
            (
                MappingFailure::Renew(MappingReason::PortRequest(RequestFailure::RequestRejected(
                    713,
                ))),
                [
                    "Could not renew the UDP port lease. The router rejected the UPnP request (code 713).",
                    "Не удалось продлить аренду UDP-порта. Роутер отклонил запрос UPnP (код 713).",
                ],
            ),
        ];
        for (index, (language, summary)) in [
            (Language::English, "Could not open a temporary UDP port"),
            (Language::Russian, "Не удалось открыть временный UDP-порт"),
        ]
        .into_iter()
        .enumerate()
        {
            let copy = crate::localization::main_window_copy(language)
                .settings
                .network;
            assert_eq!(copy.mapping_unavailable, summary);
            for (failure, expected) in &cases {
                assert_eq!(
                    (copy.mapping_failure)(failure),
                    expected[index],
                    "{failure:?}"
                );
            }
        }
    }
}
