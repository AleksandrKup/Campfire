use super::super::motion::light;
use super::{GOLD, Place, Point, SNOW, Size, dot, forest, ornaments, scale, snow};
use crate::main_window::appearance::motion::{sprite, wave};
use campfire_application::live_video::motion::{Curve, Sprite, Transform};
use std::f32::consts::{FRAC_PI_2, TAU};

pub(super) fn sprites(place: Place, size: Size, seconds: f32) -> Vec<Sprite> {
    let mut sprites = Vec::new();
    if place == Place::Welcome {
        landscape(&mut sprites, size, seconds);
    }
    for index in 0..snow::count(size, place) {
        let seed = index as f32 + 0.5;
        let depth = (seed * 0.618034).fract();
        let phase = seed * 2.731;
        let speed = 14. + depth * depth * 41.;
        let x = size.width * (seed * 0.75488).fract();
        // The action and the welcome text are above the canvas. Keep
        // the entire swept footprint of a flake clear of this space.
        let (top, distance) = if place == Place::Welcome && (x - size.width * 0.5).abs() < 241. {
            let half = size.height * 0.5 - 134.;
            if half < 12. {
                continue;
            }
            (
                if index % 2 == 0 {
                    0.
                } else {
                    size.height - half
                },
                half,
            )
        } else {
            (0., size.height)
        };
        let period = distance / speed;
        let progress = (seed * 0.56984 + seconds / period).fract();
        let alpha = 0.26 + depth * 0.55;
        let large = depth > 0.915;
        let edge = if large { 9. } else { 2. };
        let center = Point::new(edge, edge);
        let mut flake = sprite(
            Size::new(edge * 2., edge * 2.),
            wave(x - edge, 3. + depth * 10., 0.73, seconds * 0.73 + phase),
            Curve::Loop {
                start: top - edge,
                distance,
                period,
                progress,
            },
            |frame| {
                if large {
                    snow::crystal(frame, center, 4. + (depth - 0.915) * 39., 0., alpha * 0.83);
                } else {
                    dot(frame, center, 0.46 + depth * 1.25, SNOW, alpha);
                }
            },
        );
        flake.opacity = wave(0.5, 0.5, TAU / period, TAU * progress - FRAC_PI_2);
        if large {
            flake.transform = Some(Transform::Rotate {
                pivot: [edge, edge],
                degrees: Curve::Loop {
                    start: 0.,
                    distance: 360.,
                    period: TAU / 0.33,
                    progress: ((seconds * 0.33 + phase) / TAU).fract(),
                },
            });
        }
        sprites.push(flake);
    }
    ornaments::placements(place, size, |anchor, length, radius, glass, phase| {
        let edge = radius + 3.;
        let mut toy = sprite(
            Size::new(edge * 2., length + edge + 1.),
            Curve::Fixed(anchor.x - edge),
            Curve::Fixed(anchor.y - 1.),
            |frame| ornaments::hang(frame, Point::new(edge, 1.), length, radius, glass, 0.),
        );
        toy.transform = Some(Transform::Rotate {
            pivot: [edge, 1.],
            degrees: wave(0., -0.052_f32.to_degrees(), 1.27, (seconds + phase) * 1.27),
        });
        sprites.push(toy);
    });
    if place == Place::Welcome {
        ornaments::lights(size, |center, radius, phase| {
            sprites.push(light(
                center,
                radius,
                GOLD,
                wave(0.48, 0.46, 2.15, seconds * 2.15 + phase + FRAC_PI_2),
            ));
        });
    }
    sprites
}

fn landscape(sprites: &mut Vec<Sprite>, size: Size, seconds: f32) {
    let scale = scale(size);
    if scale < 0.24 {
        return;
    }
    for (index, (fraction, top)) in forest::STARS.into_iter().enumerate() {
        let point = Point::new(size.width * fraction, top * scale);
        sprites.push(light(
            point,
            3.8 * scale,
            SNOW,
            wave(0.48, 0.47, 1.76, index as f32 * 1.93 + seconds * 1.76),
        ));
    }
    if scale < 0.58 {
        return;
    }
    let house = Point::new(size.width - 150. * scale, size.height - 33. * scale);
    for left in [-37., -9., 13., 29.] {
        let edge = (14. * scale).ceil();
        let mut glow = sprite(
            Size::new(edge * 2., edge * 2.),
            Curve::Fixed(house.x + left * scale - edge),
            Curve::Fixed(house.y - 13. * scale - edge),
            |frame| {
                for (size, weight) in [(7., 1.), (10., 0.55), (14., 0.25)] {
                    dot(
                        frame,
                        Point::new(edge, edge),
                        size * scale,
                        GOLD,
                        0.11 * weight,
                    );
                }
            },
        );
        glow.opacity = wave(0.76, 0.17, 2.8, seconds * 2.8 + left);
        sprites.push(glow);
    }
    let smoke = sprite(
        Size::new(72. * scale, 64. * scale),
        wave(house.x, 2. * scale, 0.84, seconds * 0.84),
        Curve::Fixed(house.y - 118. * scale),
        |frame| forest::smoke(frame, |x, y| Point::new(x * scale, (y + 118.) * scale), 0.),
    );
    sprites.push(smoke);
}
