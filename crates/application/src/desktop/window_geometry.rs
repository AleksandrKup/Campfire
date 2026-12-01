use serde::{Deserialize, Serialize};

/// Coordinates use the native normal window rectangle on Windows and logical
/// outer position plus inner size on Linux, matching the portable 0.1 profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Geometry {
    #[serde(deserialize_with = "validated_bounds")]
    pub normal_bounds: [i32; 4],
    pub maximized: bool,
}

impl Geometry {
    pub fn new(normal_bounds: [i32; 4], maximized: bool) -> Option<Self> {
        let [left, top, right, bottom] = normal_bounds.map(i64::from);
        (normal_bounds
            .iter()
            .all(|coordinate| coordinate.unsigned_abs() < 1_000_000)
            && (100..=32_768).contains(&(right - left))
            && (100..=32_768).contains(&(bottom - top)))
        .then_some(Self {
            normal_bounds,
            maximized,
        })
    }
}

fn validated_bounds<'de, D: serde::Deserializer<'de>>(source: D) -> Result<[i32; 4], D::Error> {
    let bounds = <[i32; 4]>::deserialize(source)?;
    Geometry::new(bounds, false)
        .map(|geometry| geometry.normal_bounds)
        .ok_or_else(|| serde::de::Error::custom("invalid window geometry"))
}

#[cfg(windows)]
pub trait NativePlacement: Send + Sync {
    fn restore(&self, handle: raw_window_handle::RawWindowHandle, geometry: Geometry);
    fn capture(&self, handle: raw_window_handle::RawWindowHandle) -> Option<Geometry>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_rectangle_supports_negative_monitor_coordinates_and_rejects_overflow() {
        let old_json = r#"{"normal_bounds":[-1400,30,-200,800],"maximized":true}"#;
        let restored: Geometry = serde_json::from_str(old_json).unwrap();
        assert_eq!(
            restored,
            Geometry::new([-1400, 30, -200, 800], true).unwrap()
        );
        assert!(
            serde_json::from_str::<Geometry>(
                r#"{"normal_bounds":[-2147483648,0,2147483647,0],"maximized":false}"#
            )
            .is_err()
        );
    }
}
