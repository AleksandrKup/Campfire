use super::Presence;
use iroh::EndpointId;

impl Presence {
    pub(super) fn update_stream_viewers(
        &mut self,
        subscribers: impl Iterator<Item = EndpointId>,
    ) -> bool {
        let mut current = if self.sharing {
            subscribers.collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        current.sort_unstable();
        if self.stream_viewers == current {
            return false;
        }
        self.stream_viewers = current;
        true
    }

    pub(super) fn normalize_stream_viewers(&mut self, publisher: EndpointId) {
        if self.sharing {
            self.stream_viewers.retain(|viewer| *viewer != publisher);
            self.stream_viewers.sort_unstable();
            self.stream_viewers.dedup();
        } else {
            self.stream_viewers.clear();
        }
    }
}

#[cfg(test)]
mod tests;
