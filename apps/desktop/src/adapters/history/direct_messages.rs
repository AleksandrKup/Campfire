mod tests {
    use crate::chat::direct_messages::{Delivery, Entry, compose_message};
    use anyhow::{Error, Result};
    use campfire_application::chat::direct_messages::History;
    use campfire_infrastructure::history::JsonHistory;

    #[test]
    fn receipts_survive_reload_and_incoming_and_outgoing_ids_are_independent() -> Result<()> {
        let root = crate::storage::initialize()?
            .settings
            .join("Diagnostics")
            .join(crate::identifiers::random_id());
        let history = JsonHistory::new(root.clone());
        let contact_key = campfire_networking::identity::SecretKey::generate().public();
        let contact = contact_key.as_bytes();
        let message = compose_message("Проверка")?;
        let pending = Entry {
            message: message.clone(),
            delivery: Delivery::Pending,
        };
        assert!(
            history
                .record(contact, pending.clone())
                .map_err(Error::from_boxed)?
                .1
        );
        assert!(root.join(format!("{contact_key}.json")).is_file());
        let delivered = Entry {
            message: message.clone(),
            delivery: Delivery::Delivered,
        };
        assert!(
            history
                .record(contact, delivered.clone())
                .map_err(Error::from_boxed)?
                .1
        );
        let received = Entry {
            message,
            delivery: Delivery::Received,
        };
        assert!(
            history
                .record(contact, received.clone())
                .map_err(Error::from_boxed)?
                .1
        );
        let reopened = JsonHistory::new(root);
        assert_eq!(
            reopened
                .record(contact, pending)
                .map_err(Error::from_boxed)?,
            (delivered.clone(), false)
        );
        assert_eq!(
            reopened
                .record(contact, received.clone())
                .map_err(Error::from_boxed)?,
            (received.clone(), false)
        );
        assert_eq!(
            reopened.load(contact).map_err(Error::from_boxed)?,
            [delivered, received.clone()]
        );
        let mut conflicting = received;
        conflicting.message.text = "Другое содержание".into();
        assert!(reopened.record(contact, conflicting).is_err());
        Ok(())
    }
}
