use super::super::{
    InternalRoomEvent,
    admission::Admission,
    connections::{Handshake, establish_connection},
};
use crate::shared_endpoint::IncomingConnection;
use campfire_application::room::notice::{Notice, Operation};
use std::{sync::Arc, time::Duration};
use tokio::sync::{OwnedSemaphorePermit, mpsc};

const INCOMING_ROOM_TRANSPORT_TIMEOUT: Duration = Duration::from_secs(12);

pub(super) fn spawn(
    incoming_connection: IncomingConnection,
    permit: OwnedSemaphorePermit,
    hello: Handshake,
    sender: mpsc::Sender<InternalRoomEvent>,
    admission: Arc<Admission>,
    #[cfg(feature = "test-support")] mut incoming_trace: Option<
        crate::reconnect_fixture::IncomingHandshake<'static>,
    >,
    #[cfg(feature = "test-support")] fixture_sample: super::super::fixture_activity::IncomingSample,
) {
    tokio::spawn(async move {
        let _permit = permit;
        let lifetime = Duration::from_secs(140);
        match tokio::time::timeout(lifetime, async {
            #[cfg(feature = "test-support")]
            let observation = super::super::fixture_activity::handshakes::Attempt::start(false);
            let handshake = tokio::time::timeout(
                INCOMING_ROOM_TRANSPORT_TIMEOUT,
                incoming_connection.finish(),
            )
            .await?;
            #[cfg(feature = "test-support")]
            if let Some(trace) = incoming_trace.take() {
                match &handshake {
                    Ok(connection) => trace.connected(connection),
                    Err(error) => {
                        trace.failed(super::super::fixture_activity::handshakes::incoming(error).0)
                    }
                }
            }
            #[cfg(feature = "test-support")]
            if let Some(observation) = observation {
                observation.finish(
                    handshake
                        .as_ref()
                        .err()
                        .map(super::super::fixture_activity::handshakes::incoming),
                );
            }
            #[cfg(feature = "test-support")]
            fixture_sample.handshake(handshake.is_ok());
            let connection = handshake?;
            establish_connection(connection, false, hello, sender.clone(), admission).await
        })
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                let _ = sender
                    .send(InternalRoomEvent::Failed(Notice::Connection(
                        Operation::Incoming,
                        crate::errors::cause(&error),
                    )))
                    .await;
            }
            Err(_) =>
            {
                #[cfg(feature = "test-support")]
                if let Some(trace) = incoming_trace.take() {
                    trace.failed("campfire-incoming-deadline");
                }
            }
        }
    });
}
