pub(crate) use campfire_application::profile::preferences::PanelWidths;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narrow_window_reserves_chat_space_without_changing_saved_preferences() {
        let mut widths = PanelWidths {
            channels: 420.0,
            members: 360.0,
        };
        widths.normalize();
        let available = 1000.0 - 64.0;
        let channels = widths.channels.min(widths.channel_maximum(available, true));
        let members = widths
            .members
            .min(PanelWidths::member_maximum(available - channels));
        assert!(available - channels - members >= 400.0);
        assert_eq!(widths.channels, 420.0);
        let restored: PanelWidths =
            serde_json::from_slice(&serde_json::to_vec(&widths).unwrap()).unwrap();
        assert_eq!(restored.members, 360.0);
    }
}
