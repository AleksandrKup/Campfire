use super::{Frame, Path, Place, Point, SNOW, Size, Stroke, Vector, dot, tint};
use std::f32::consts::TAU;

fn opacity(size: Size, place: Place, point: Point) -> f32 {
    let edge = point.y.min(size.height - point.y);
    let fade = (edge / 28.).clamp(0., 1.);
    if place == Place::Rail {
        return fade;
    }
    // Reserve room for the localized title, explanation, button and fire.
    // Fade softly at the boundary, so no flake vanishes abruptly.
    let dx = (point.x - size.width * 0.5).abs() - 217.;
    let dy = (point.y - size.height * 0.5).abs() - 121.;
    fade * (dx.max(dy) / 48.).clamp(0., 1.)
}

pub(super) fn crystal(frame: &mut Frame, point: Point, radius: f32, angle: f32, alpha: f32) {
    let shape = Path::new(|path| {
        for arm in 0..6 {
            let (sin, cos) = (angle + arm as f32 * TAU / 6.).sin_cos();
            let axis = Vector::new(cos * radius, sin * radius);
            let across = Vector::new(-sin * radius, cos * radius);
            path.move_to(point);
            path.line_to(point + axis);
            for side in [-0.23, 0.23] {
                path.move_to(point + axis * 0.48);
                path.line_to(point + axis * 0.73 + across * side);
            }
        }
    });
    frame.stroke(
        &shape,
        Stroke::default()
            .with_width(0.92)
            .with_color(tint(SNOW, alpha)),
    );
}

pub(super) fn count(size: Size, place: Place) -> usize {
    match place {
        Place::Corner => 0,
        Place::Welcome => ((size.width * size.height / 3900.) as usize).clamp(32, 300),
        Place::Rail => ((size.height / 16.) as usize).min(60),
    }
}

pub(super) fn paint(frame: &mut Frame, place: Place, seconds: f32) {
    let size = frame.size();
    for index in 0..count(size, place) {
        let seed = index as f32 + 0.5;
        let depth = (seed * 0.618034).fract();
        let phase = seed * 2.731;
        let wind = (seconds * 0.73 + phase).sin() * (3. + depth * 10.);
        let speed = 14. + depth * depth * 41.;
        let left = (size.width * (seed * 0.75488).fract() + wind).rem_euclid(size.width);
        let top =
            (size.height * (seed * 0.56984).fract() + seconds * speed).rem_euclid(size.height);
        let point = Point::new(left, top);
        let alpha = opacity(size, place, point) * (0.26 + depth * 0.55);
        if alpha < 0.03 {
            continue;
        }
        if depth > 0.915 {
            crystal(
                frame,
                point,
                4. + (depth - 0.915) * 39.,
                seconds * 0.33 + phase,
                alpha * 0.83,
            );
        } else {
            dot(frame, point, 0.46 + depth * 1.25, SNOW, alpha);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snow_avoids_the_entire_welcome_action_at_each_window_size() {
        for size in [
            Size::new(340., 320.),
            Size::new(820., 720.),
            Size::new(3200., 2000.),
        ] {
            let center = Point::new(size.width * 0.5, size.height * 0.5);
            for x in [-215., 0., 215.] {
                for y in [-120., 0., 120.] {
                    assert_eq!(
                        opacity(size, Place::Welcome, center + Vector::new(x, y)),
                        0.
                    );
                }
            }
            assert!(opacity(size, Place::Welcome, Point::new(9., 32.)) > 0.);
        }
    }
}
