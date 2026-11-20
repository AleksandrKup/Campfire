use super::Campfire;
impl Campfire {
    pub(super) fn poll_network_resume(&mut self) {
        if let Some(monitor) = &self.resume_monitor {
            crate::network_resume::forward_pending(
                monitor,
                &self.contacts.commands,
                self.room.handle.as_ref().map(|room| &room.commands),
            );
        }
    }
}
