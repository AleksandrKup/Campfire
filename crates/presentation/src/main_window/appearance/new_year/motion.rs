use super::super::motion::{sprite, wave};
use super::{
    GOLD, LIGHTS, Rgb, SNOW,
    animation::{Scene, dot, shine},
    bulbs,
};
use campfire_application::live_video::motion::{Curve, Sprite};
use iced::{Point, Size};
use std::f32::consts::{FRAC_PI_2, TAU};
pub(super) fn light(point: Point, radius: f32, color: Rgb, opacity: Curve) -> Sprite {
    let edge = (radius * 1.7).ceil();
    let mut visual = sprite(
        Size::new(edge * 2., edge * 2.),
        Curve::Fixed(point.x - edge),
        Curve::Fixed(point.y - edge),
        |frame| shine(frame, Point::new(edge, edge), color, radius, 1.),
    );
    visual.opacity = opacity;
    visual
}

pub(super) fn lights(scene: Scene, size: Size, seconds: f32) -> Vec<Sprite> {
    let mut pieces = Vec::new();
    match scene {
        Scene::Lights { .. } => {
            for (index, (left, top, color)) in bulbs().enumerate() {
                let center = Point::new(size.width * left / 240., top);
                let phase = seconds * 2.4 - index as f32 * 0.74 + FRAC_PI_2;
                let mut shade = sprite(
                    Size::new(8., 8.),
                    Curve::Fixed(center.x - 4.),
                    Curve::Fixed(top - 4.),
                    |frame| dot(frame, Point::new(4., 4.), 3.8, [9, 29, 33], 0.64),
                );
                shade.opacity = wave(0.5, -0.5, 2.4, phase);
                pieces.push(shade);
                pieces.push(light(center, 3.4, color, wave(0.5, 0.5, 2.4, phase)));
            }
        }
        Scene::Spruce | Scene::Clearing => {
            let count = if scene == Scene::Spruce { 17 } else { 38 };
            for index in 0..count {
                let seed = index as f32;
                let depth = (seed * 0.618).fract();
                let speed = 0.075 + depth * 0.12;
                let progress = (seed * 0.381 + seconds * speed).fract();
                let x = size.width * (seed * 0.7549 + 0.24).fract();
                let mut flake = sprite(
                    Size::new(4., 4.),
                    wave(x - 2., 3. + depth * 5., 0.82, seconds * 0.82 + seed * 1.83),
                    Curve::Loop {
                        start: -2.,
                        distance: size.height,
                        period: 1. / speed,
                        progress,
                    },
                    |frame| {
                        dot(
                            frame,
                            Point::new(2., 2.),
                            0.55 + depth * 0.95,
                            SNOW,
                            0.32 + depth * 0.52,
                        )
                    },
                );
                flake.opacity = wave(0.5, 0.5, TAU * speed, TAU * progress - FRAC_PI_2);
                pieces.push(flake);
            }
            if scene == Scene::Clearing {
                for (left, top, phase) in [(52., 19., 0.), (230., 23., 2.4)] {
                    pieces.push(light(
                        Point::new(left, top),
                        8.,
                        GOLD,
                        wave(0.55, 0.45, 2., seconds * 2. + phase),
                    ));
                }
                return pieces;
            }
            pieces.push(light(
                Point::new(32., 41.),
                9.,
                GOLD,
                wave(0.6, 0.4, 2., seconds * 2. + FRAC_PI_2),
            ));
            for (index, (x, y)) in super::animation::TREE_LIGHTS.into_iter().enumerate() {
                pieces.push(light(
                    Point::new(x, y),
                    4.,
                    LIGHTS[index % 4],
                    wave(0.5, 0.5, 2.7, seconds * 2.7 + index as f32 * 1.63),
                ));
            }
        }
    }
    pieces
}
