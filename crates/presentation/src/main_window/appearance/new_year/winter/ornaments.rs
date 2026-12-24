use super::{
    Color, Frame, GOLD, Path, Place, Point, Rgb, SNOW, Size, Vector, dot, gradient, line, polygon,
    scale, shine, tint,
};
use std::f32::consts::{PI, TAU};

const RUBY: Rgb = [214, 53, 71];
const JADE: Rgb = [34, 181, 157];
const HONEY: Rgb = [235, 153, 51];

pub(super) fn branches(frame: &mut Frame, place: Place) {
    if place == Place::Corner {
        bough(frame, Point::new(67., -1.), Point::new(5., 9.), 10.);
        bough(frame, Point::new(66., 0.), Point::new(52., 27.), 8.);
        holly(frame, Point::new(46., 7.), 0.8);
        return;
    }
    if place == Place::Rail {
        if frame.height() > 125. {
            bough(frame, Point::new(-8., 7.), Point::new(54., 24.), 9.);
            holly(frame, Point::new(19., 11.), 0.7);
        }
        return;
    }
    let scale = scale(frame.size());
    if scale < 0.24 {
        return;
    }
    let width = frame.width();
    for (left, side) in [(0., 1.), (width, -1.)] {
        frame.with_save(|frame| {
            frame.translate(Vector::new(left, 0.));
            frame.scale_nonuniform(Vector::new(side * scale, scale));
            for (start, end, radius) in [
                ((-9., 0.), (34., 96.), 15.),
                ((93., -12.), (232., 7.), 16.),
                ((-14., 14.), (104., 57.), 18.),
                ((22., -14.), (158., 32.), 18.),
                ((-8., 0.), (76., 22.), 21.),
            ] {
                bough(
                    frame,
                    Point::new(start.0, start.1),
                    Point::new(end.0, end.1),
                    radius,
                );
            }
            holly(frame, Point::new(39., 27.), 1.);
            holly(frame, Point::new(122., 13.), 0.78);
            for (x, y) in [(12., 65.), (78., 38.), (101., 22.), (172., 9.), (22., 8.)] {
                dot(frame, Point::new(x, y), 2.1, [255, 237, 182], 1.);
                dot(frame, Point::new(x, y), 6., GOLD, 0.16);
            }
        });
    }
}

fn bough(frame: &mut Frame, root: Point, tip: Point, radius: f32) {
    let stem = tip - root;
    let along = stem * (1. / stem.x.hypot(stem.y));
    let across = Vector::new(-along.y, along.x);
    line(
        frame,
        root,
        tip,
        radius * 0.25,
        Color::from_rgb8(29, 66, 55),
    );
    for index in 0..18 {
        let t = index as f32 / 18.;
        let joint = root + stem * t;
        let length = radius * (1. - t * 0.56);
        for side in [-1., 1.] {
            let outer = joint + along * (length * 1.35) + across * (length * side);
            let edge = joint + along * (length * 0.68);
            let shade = if side > 0. {
                [18, 78, 66]
            } else {
                [24, 108, 83]
            };
            polygon(
                frame,
                &[(joint.x, joint.y), (outer.x, outer.y), (edge.x, edge.y)],
                tint(shade, 1.),
            );
            let needle = joint + along * (length * 0.4) + across * (length * 0.15 * side);
            line(
                frame,
                needle,
                outer,
                (length * 0.095).max(0.7),
                tint([79, 160, 119], 0.7),
            );
        }
    }
}

fn holly(frame: &mut Frame, anchor: Point, scale: f32) {
    for (x, y) in [(0., 0.), (8., -2.), (5., 6.)] {
        let center = anchor + Vector::new(x * scale, y * scale);
        dot(frame, center, 4.6 * scale, [135, 29, 53], 1.);
        dot(frame, center - Vector::new(0.7, 0.9), 3.7 * scale, RUBY, 1.);
        dot(
            frame,
            center - Vector::new(1.6, 1.8),
            1.2 * scale,
            [255, 184, 158],
            1.,
        );
    }
}

pub(super) fn placements(
    place: Place,
    size: Size,
    mut add: impl FnMut(Point, f32, f32, Option<Rgb>, f32),
) {
    match place {
        Place::Corner => {
            add(Point::new(17., 8.), 24., 7., Some(JADE), 0.9);
            add(Point::new(39., 7.), 34., 9., Some(RUBY), 0.);
        }
        Place::Rail if size.height > 125. => {
            add(Point::new(16., 15.), 49., 9., Some(RUBY), 0.);
            add(Point::new(43., 23.), 68., 8., None, 1.6);
        }
        _ => {}
    }
    if place != Place::Welcome {
        return;
    }
    let scale = scale(size);
    if scale < 0.24 {
        return;
    }
    let width = size.width;
    for (offset, side, phase, color) in [(0., 1., 0., RUBY), (width, -1., 2.6, JADE)] {
        let anchor = |x, y| Point::new(offset + side * x * scale, y * scale);
        for (x, y, length, radius, glass) in [
            (47., 39., 82., 18., Some(color)),
            (97., 38., 41., 10., Some(HONEY)),
            (146., 19., 76., 16., None),
            (196., 4., 45., 8., Some(if side > 0. { JADE } else { RUBY })),
        ] {
            add(
                anchor(x, y),
                length * scale,
                radius * scale,
                glass,
                phase + x * 0.12,
            );
        }
    }
}

pub(super) fn lights(size: Size, mut add: impl FnMut(Point, f32, f32)) {
    let scale = scale(size);
    if scale < 0.24 {
        return;
    }
    for (offset, side, phase) in [(0., 1., 0.), (size.width, -1., 2.6)] {
        let anchor = |x, y| Point::new(offset + side * x * scale, y * scale);
        for (x, y) in [(12., 65.), (78., 38.), (101., 22.), (172., 9.), (22., 8.)] {
            add(anchor(x, y), 5.6 * scale, phase + x * 0.13);
        }
    }
}

pub(super) fn hanging(frame: &mut Frame, place: Place, seconds: f32) {
    placements(
        place,
        frame.size(),
        |anchor, length, radius, glass, phase| {
            hang(frame, anchor, length, radius, glass, seconds + phase);
        },
    );
    if place == Place::Welcome {
        lights(frame.size(), |center, radius, phase| {
            shine(
                frame,
                center,
                GOLD,
                radius,
                0.48 + 0.46 * (seconds * 2.15 + phase).cos(),
            );
        });
    }
}
pub(super) fn hang(
    frame: &mut Frame,
    anchor: Point,
    length: f32,
    radius: f32,
    glass: Option<Rgb>,
    time: f32,
) {
    let angle = 0.052 * (time * 1.27).sin() + 0.014 * (time * 0.64).sin();
    let center = anchor + Vector::new(length * angle.sin(), length * angle.cos());
    line(frame, anchor, center, 1., tint([249, 207, 128], 0.73));
    if let Some(color) = glass {
        bauble(frame, center, radius, color, time);
    } else {
        dot(frame, center, radius * 1.18, GOLD, 0.025);
        let point = |i: usize| {
            let angle = i as f32 * TAU / 10. - PI * 0.5 + angle;
            let size = if i.is_multiple_of(2) {
                radius
            } else {
                radius * 0.48
            };
            center + Vector::new(size * angle.cos(), size * angle.sin())
        };
        for index in 0..10 {
            let (a, b) = (point(index), point(index + 1));
            let shade = if index % 2 == 0 {
                [255, 226, 151]
            } else {
                [215, 135, 49]
            };
            polygon(
                frame,
                &[(a.x, a.y), (b.x, b.y), (center.x, center.y)],
                tint(shade, 1.),
            );
        }
        shine(
            frame,
            center,
            GOLD,
            radius * 0.63,
            0.66 + 0.33 * (time * 1.37).sin(),
        );
    }
}

fn bauble(frame: &mut Frame, center: Point, radius: f32, color: Rgb, time: f32) {
    let at = |x, y| center + Vector::new(x * radius, y * radius);
    let gold = tint(GOLD, 1.);
    frame.fill_rectangle(
        at(-0.2, -1.22),
        Size::new(0.4 * radius, radius * 0.32),
        gold,
    );
    let glass = gradient::Linear::new(at(-0.62, -0.83), at(0.65, 0.84))
        .add_stop(0., tint(color.map(|c| c.saturating_add(46)), 1.))
        .add_stop(0.33, tint(color, 1.))
        .add_stop(0.78, tint(color.map(|c| c / 2), 1.))
        .add_stop(1., tint(color, 1.));
    frame.fill(&Path::circle(center, radius), glass);
    // Gold foil, with two fine reflections that travel over the glass.
    for index in 0..6 {
        let x = index as f32 * 0.3 - 0.75;
        let y = 0.12 - 0.17 * x * x;
        let (a, b, c, d) = (
            at(x - 0.13, y),
            at(x, y - 0.17),
            at(x + 0.13, y),
            at(x, y + 0.17),
        );
        polygon(
            frame,
            &[(a.x, a.y), (b.x, b.y), (c.x, c.y), (d.x, d.y)],
            tint([255, 226, 158], 0.94),
        );
    }
    let reflection = at(-0.38 + 0.1 * (time * 1.27).sin(), -0.51);
    dot(frame, reflection, radius * 0.23, SNOW, 0.32);
    shine(
        frame,
        reflection,
        SNOW,
        radius * 0.28,
        0.6 + 0.4 * (time * 1.7).cos(),
    );
    dot(frame, at(0.33, 0.63), radius * 0.08, SNOW, 0.8);
}
