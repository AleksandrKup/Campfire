use iroh::{
    Endpoint, EndpointId,
    address_lookup::{
        AddressLookup, AddressLookupBuilder, AddressLookupBuilderError, EndpointData, Error, Item,
    },
};
use n0_future::{Stream, boxed::BoxStream};
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

// Leave room for staggered DNS requests and slow HTTP responses, while staying
// below the room's 15-second transport budget. A hung resolver must eventually
// release iroh's merged stream so the next dial can look up a changed address.
pub(crate) const RESOLVE_DEADLINE: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub(crate) struct BoundedLookupBuilder<Builder> {
    inner: Builder,
}

impl<Builder> BoundedLookupBuilder<Builder> {
    pub(crate) fn new(inner: Builder) -> Self {
        Self { inner }
    }
}

impl<Builder: AddressLookupBuilder> AddressLookupBuilder for BoundedLookupBuilder<Builder> {
    fn into_address_lookup(
        self,
        endpoint: &Endpoint,
    ) -> Result<impl AddressLookup, AddressLookupBuilderError> {
        Ok(BoundedLookup::new(
            self.inner.into_address_lookup(endpoint)?,
            RESOLVE_DEADLINE,
        ))
    }
}

#[derive(Debug)]
pub(crate) struct BoundedLookup<Lookup> {
    inner: Lookup,
    deadline: Duration,
}

impl<Lookup> BoundedLookup<Lookup> {
    pub(crate) fn new(inner: Lookup, deadline: Duration) -> Self {
        Self { inner, deadline }
    }
}

impl<Lookup: AddressLookup> AddressLookup for BoundedLookup<Lookup> {
    fn publish(&self, data: &EndpointData) {
        self.inner.publish(data);
    }

    fn resolve(&self, endpoint: EndpointId) -> Option<BoxStream<Result<Item, Error>>> {
        Some(Box::pin(ResolveStream {
            inner: Some(self.inner.resolve(endpoint)?),
            deadline: Box::pin(tokio::time::sleep(self.deadline)),
        }))
    }
}

struct ResolveStream {
    inner: Option<BoxStream<Result<Item, Error>>>,
    deadline: Pin<Box<tokio::time::Sleep>>,
}

impl Stream for ResolveStream {
    type Item = Result<Item, Error>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.inner.is_none() {
            return Poll::Ready(None);
        }
        if self.deadline.as_mut().poll(context).is_ready() {
            // Drop the pending HTTP/DNS work before emitting the terminal
            // error. Ending this service allows iroh's merged lookup to finish.
            self.inner.take();
            return Poll::Ready(Some(Err(Error::from_err(
                "campfire-lookup-deadline",
                std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "Address lookup service deadline elapsed",
                ),
            ))));
        }
        match self.inner.as_mut().unwrap().as_mut().poll_next(context) {
            Poll::Ready(None) => {
                self.inner.take();
                Poll::Ready(None)
            }
            result => result,
        }
    }
}

#[cfg(test)]
mod tests;
