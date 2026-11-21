//! Opt-in connectivity observation; never print the full report with addresses.
use anyhow::{Context, Result};
use iroh::{Endpoint, Watcher as _, endpoint::presets};
use std::time::Duration;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Uses public Iroh QAD probes; reports success flags without IP addresses"]
async fn first_endpoint_report_exports_only_connectivity_flags() -> Result<()> {
    // Use normal Internet transports. Relay-only would disable the UDP probes
    // whose availability we want to observe on the unchanged system network.
    let endpoint = Endpoint::builder(presets::N0).bind().await?;
    let mut reports = endpoint.net_report();
    let result = tokio::time::timeout(Duration::from_secs(30), reports.initialized()).await;
    endpoint.close().await;
    let report = result.context("First Iroh connectivity report timed out")?;
    // A failed QAD probe does not prove arbitrary UDP or direct WAN is blocked.
    // Avoid Debug/Display/serialization: the original report contains IPs.
    println!(
        "IROH_CONNECTIVITY_FLAGS qad_ipv4_succeeded={} qad_ipv6_succeeded={} mapping_varies_by_destination_ipv4={:?} mapping_varies_by_destination_ipv6={:?}; first report only; failed QAD is not proof of general UDP blocking or a VPN cause; not a WAN voice PASS",
        report.udp_v4,
        report.udp_v6,
        report.mapping_varies_by_dest_ipv4,
        report.mapping_varies_by_dest_ipv6,
    );
    Ok(())
}
