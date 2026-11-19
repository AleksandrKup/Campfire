use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelWidths {
    pub channels: f32,
    pub members: f32,
}
impl Default for PanelWidths {
    fn default() -> Self {
        Self {
            channels: 250.0,
            members: 205.0,
        }
    }
}
impl PanelWidths {
    pub fn normalize(&mut self) {
        self.channels = if self.channels.is_finite() {
            self.channels.clamp(190.0, 420.0)
        } else {
            250.0
        };
        self.members = if self.members.is_finite() {
            self.members.clamp(160.0, 360.0)
        } else {
            205.0
        };
    }
    pub fn channel_maximum(&self, available: f32, show_members: bool) -> f32 {
        let reserved_members = if show_members { self.members } else { 0.0 };
        (available - reserved_members - 400.0).clamp(190.0, 420.0)
    }
    pub fn member_maximum(available: f32) -> f32 {
        (available - 400.0).clamp(160.0, 360.0)
    }
}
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
