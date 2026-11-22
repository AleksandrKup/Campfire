use super::*;
use n0_future::StreamExt;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Debug)]
struct PendingLookup(Arc<AtomicBool>);

struct PendingStream(Arc<AtomicBool>);

impl Drop for PendingStream {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl Stream for PendingStream {
    type Item = Result<Item, Error>;
    fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Pending
    }
}

impl AddressLookup for PendingLookup {
    fn resolve(&self, _: EndpointId) -> Option<BoxStream<Result<Item, Error>>> {
        Some(Box::pin(PendingStream(self.0.clone())))
    }
}

#[tokio::test]
async fn a_stuck_lookup_is_cancelled_and_its_error_is_followed_by_end_of_stream() {
    let cancelled = Arc::new(AtomicBool::new(false));
    let lookup = BoundedLookup::new(PendingLookup(cancelled.clone()), Duration::from_millis(20));
    let mut stream = lookup
        .resolve(iroh::SecretKey::generate().public())
        .unwrap();
    let result = tokio::time::timeout(Duration::from_secs(1), stream.next())
        .await
        .unwrap();
    assert!(result.unwrap().is_err());
    assert!(
        cancelled.load(Ordering::SeqCst),
        "Pending service work was retained after timeout"
    );
    assert!(stream.next().await.is_none());
    assert!(stream.next().await.is_none());
}

#[tokio::test]
async fn dropping_a_pending_resolution_cancels_the_underlying_service() {
    let cancelled = Arc::new(AtomicBool::new(false));
    let lookup = BoundedLookup::new(PendingLookup(cancelled.clone()), Duration::from_secs(5));
    let stream = lookup
        .resolve(iroh::SecretKey::generate().public())
        .unwrap();
    drop(stream);
    assert!(cancelled.load(Ordering::SeqCst));
}

#[derive(Debug)]
struct ReadyLookup(Vec<Result<Item, Error>>);

impl AddressLookup for ReadyLookup {
    fn resolve(&self, _: EndpointId) -> Option<BoxStream<Result<Item, Error>>> {
        Some(n0_future::stream::iter(self.0.clone()).boxed())
    }
}

#[tokio::test]
async fn a_healthy_lookup_preserves_all_results_errors_and_immediate_completion() {
    let endpoint = iroh::SecretKey::generate().public();
    let first = Item::new(iroh::EndpointAddr::new(endpoint).into(), "first", None);
    let second = Item::new(iroh::EndpointAddr::new(endpoint).into(), "second", None);
    let failure = Error::from_err(
        "test-service",
        std::io::Error::other("Synthetic lookup failure"),
    );
    let expected_error = failure.to_string();
    let lookup = BoundedLookup::new(
        ReadyLookup(vec![Ok(first.clone()), Err(failure), Ok(second.clone())]),
        Duration::from_secs(5),
    );
    let mut stream = lookup.resolve(endpoint).unwrap();
    assert_eq!(stream.next().await.unwrap().unwrap(), first);
    assert_eq!(
        stream.next().await.unwrap().unwrap_err().to_string(),
        expected_error
    );
    assert_eq!(stream.next().await.unwrap().unwrap(), second);
    assert!(stream.next().await.is_none());
}
