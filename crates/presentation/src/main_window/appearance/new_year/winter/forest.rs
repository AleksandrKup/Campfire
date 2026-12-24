use super::{
    Color, Frame, GOLD, Path, Point, SNOW, Size, Vector, dot, gradient, polygon, scale, shine, tint,
};

pub(super) fn landscape(frame: &mut Frame) {
    let size = frame.size();
    let (width, height) = (size.width, size.height);
    let scale = scale(size);
    let sky = gradient::Linear::new(Point::ORIGIN, Point::new(0., height))
        .add_stop(0., Color::from_rgb8(7, 22, 34))
        .add_stop(0.32, Color::from_rgb8(12, 43, 50))
        .add_stop(0.64, Color::from_rgb8(15, 34, 37))
        .add_stop(1., Color::from_rgb8(28, 66, 73));
    frame.fill_rectangle(Point::ORIGIN, size, sky);
    if scale < 0.24 {
        return;
    }
    moon(frame, scale);
    // Air perspective. Far ridges are cooler and lighter than the foreground.
    for (depth, shade, step) in [
        (0., [39, 82, 91], 18.),
        (1., [20, 58, 66], 32.),
        (2., [11, 38, 47], 57.),
    ] {
        let spans = (width / (step * scale)).ceil().min(160.);
        for index in 0..=spans as usize {
            let fraction = index as f32 / spans;
            let x = fraction * width;
            let drift = 0.5 + 0.5 * (fraction * 7.3 + depth * 2.7).cos();
            let base = height - scale * (53. - depth * 26. + 23. * drift);
            let variation = (index as f32 * 0.6723 + depth * 0.35).fract();
            let tree_height = scale * (18. + variation * 31. + depth * (11. + 24. * variation));
            pine(frame, Point::new(x, base), tree_height, tint(shade, 1.));
        }
        let hill = Path::new(|path| {
            path.move_to(Point::new(0., height + 1.));
            for index in 0..=40 {
                let fraction = index as f32 / 40.;
                let drift = 0.5 + 0.5 * (fraction * 7.3 + depth * 2.7).cos();
                path.line_to(Point::new(
                    fraction * width,
                    height - scale * (57. - depth * 26. + 23. * drift),
                ));
            }
            path.line_to(Point::new(width, height + 1.));
            path.close();
        });
        frame.fill(&hill, tint(shade, 1.));
    }
    let snow = Path::new(|path| {
        path.move_to(Point::new(0., height));
        path.line_to(Point::new(0., height - 34. * scale));
        path.bezier_curve_to(
            Point::new(width * 0.39, height + 39. * scale),
            Point::new(width * 0.60, height - 58. * scale),
            Point::new(width, height - 28. * scale),
        );
        path.line_to(Point::new(width, height));
        path.close();
    });
    frame.fill(
        &snow,
        gradient::Linear::new(Point::new(0., height - 38. * scale), Point::new(0., height))
            .add_stop(0., tint([103, 157, 166], 1.))
            .add_stop(1., tint([41, 84, 97], 1.)),
    );
    if scale >= 0.58 {
        frame.with_save(|frame| {
            frame.translate(Vector::new(width - 150. * scale, height - 33. * scale));
            frame.scale(scale);
            cabin(frame);
        });
    }
    for (x, y, tree_height) in [
        (22., 3., 130.),
        (64., -6., 93.),
        (97., -11., 52.),
        (width / scale - 21., 7., 144.),
        (width / scale - 51., -2., 88.),
    ] {
        pine(
            frame,
            Point::new(x * scale, height + y * scale),
            tree_height * scale,
            tint([5, 26, 34], 1.),
        );
    }
}

fn moon(frame: &mut Frame, scale: f32) {
    let center = Point::new(frame.width() * 0.58, 112. * scale);
    // Fine, low-contrast layers keep the diffuse light smooth on both
    // linear GPU and sRGB software renderers. Only the still layer pays for it.
    for ring in 0..28 {
        let t = ring as f32 / 28.;
        dot(
            frame,
            center,
            (18. + t * 55.) * scale,
            [158, 182, 193],
            (1. - t).powi(2) * 0.024,
        );
    }
    let at = |x, y| center + Vector::new(x * scale, y * scale);
    let crescent = Path::new(|path| {
        path.move_to(at(6., -16.));
        path.bezier_curve_to(at(-22., -23.), at(-27., 12.), at(-5., 17.));
        path.quadratic_curve_to(at(8., 20.), at(16., 7.));
        path.bezier_curve_to(at(-5., 16.), at(-11., -12.), at(6., -16.));
        path.close();
    });
    frame.fill(&crescent, tint([255, 237, 192], 0.97));
}

fn pine(frame: &mut Frame, base: Point, height: f32, color: Color) {
    let at = |x, y| base + Vector::new(x * height, y * height);
    let silhouette = Path::new(|path| {
        path.move_to(at(0., -1.));
        for (x, y) in [
            (0.16, -0.64),
            (0.084, -0.66),
            (0.23, -0.39),
            (0.146, -0.41),
            (0.31, -0.1),
            (0.035, -0.15),
            (0.035, 0.),
            (-0.035, 0.),
            (-0.035, -0.15),
            (-0.31, -0.1),
            (-0.146, -0.41),
            (-0.23, -0.39),
            (-0.084, -0.66),
            (-0.16, -0.64),
        ] {
            path.line_to(at(x, y));
        }
        path.close();
    });
    frame.fill(&silhouette, color);
}

fn cabin(frame: &mut Frame) {
    let wall = Color::from_rgb8(48, 40, 47);
    frame.fill_rectangle(Point::new(14., -55.), Size::new(8., 25.), wall);
    frame.fill_rectangle(Point::new(12., -56.), Size::new(12., 4.), tint(SNOW, 1.));
    polygon(
        frame,
        &[
            (-45., 0.),
            (-45., -26.),
            (-21., -49.),
            (38., -23.),
            (38., 0.),
        ],
        wall,
    );
    frame.fill_rectangle(
        Point::new(3., -25.),
        Size::new(36., 25.),
        Color::from_rgb8(68, 52, 54),
    );
    polygon(
        frame,
        &[(-21., -50.), (27., -50.), (49., -23.), (2., -23.)],
        Color::from_rgb8(128, 176, 185),
    );
    polygon(
        frame,
        &[
            (-54., -23.),
            (-23., -54.),
            (27., -54.),
            (50., -26.),
            (45., -26.),
            (24., -48.),
            (-20., -48.),
            (-48., -23.),
        ],
        tint(SNOW, 0.96),
    );
    // A red door. Lintels and snow on the window sills read at a small size.
    frame.fill_rectangle(
        Point::new(-29., -20.),
        Size::new(12., 20.),
        tint([148, 50, 45], 1.),
    );
    frame.fill_rectangle(
        Point::new(-28., -19.),
        Size::new(10., 4.),
        tint([248, 187, 94], 1.),
    );
    frame.fill_rectangle(
        Point::new(-31., -2.),
        Size::new(16., 3.),
        tint([101, 114, 124], 1.),
    );
    dot(frame, Point::new(-20., -8.), 0.8, GOLD, 1.);
    for left in [-41., -13., 9., 25.] {
        frame.fill_rectangle(
            Point::new(left - 1., -19.),
            Size::new(10., 12.),
            tint([27, 33, 43], 1.),
        );
        frame.fill_rectangle(
            Point::new(left - 2., -7.),
            Size::new(12., 1.5),
            tint(SNOW, 0.83),
        );
        for offset in [0., 4.5] {
            frame.fill_rectangle(
                Point::new(left + offset, -18.),
                Size::new(3.5, 10.),
                tint(GOLD, 1.),
            );
        }
        frame.fill_rectangle(
            Point::new(left, -14.),
            Size::new(8., 1.),
            tint([83, 53, 43], 1.),
        );
    }
    dot(frame, Point::new(-22., -32.), 3., GOLD, 1.);
    for index in 0..8 {
        dot(
            frame,
            Point::new(1. + index as f32 * 6., -22.),
            1.3,
            super::super::LIGHTS[index % 4],
            1.,
        );
    }
}

pub(super) const STARS: [(f32, f32); 5] = [
    (0.27, 128.),
    (0.43, 74.),
    (0.685, 76.),
    (0.74, 143.),
    (0.34, 163.),
];
pub(super) fn lights(frame: &mut Frame, seconds: f32) {
    let size = frame.size();
    let scale = scale(size);
    if scale < 0.24 {
        return;
    }
    for (index, (fraction, top)) in STARS.into_iter().enumerate() {
        let phase = index as f32 * 1.93;
        shine(
            frame,
            Point::new(size.width * fraction, top * scale),
            SNOW,
            3.8 * scale,
            0.48 + 0.47 * (phase + seconds * 1.76).sin(),
        );
    }
    if scale < 0.58 {
        return;
    }
    let at = |x: f32, y: f32| {
        Point::new(
            size.width - (150. - x) * scale,
            size.height - (33. - y) * scale,
        )
    };
    for left in [-37., -9., 13., 29.] {
        let flicker = 0.084 + 0.019 * (seconds * 2.8 + left).sin();
        for (size, weight) in [(7., 1.), (10., 0.55), (14., 0.25)] {
            dot(frame, at(left, -13.), size * scale, GOLD, flicker * weight);
        }
    }
    let breeze = (seconds * 0.84).sin() * 4.;
    smoke(frame, at, breeze);
}
pub(super) fn smoke(frame: &mut Frame, at: impl Fn(f32, f32) -> Point, breeze: f32) {
    let smoke = Path::new(|path| {
        path.move_to(at(16., -56.));
        path.bezier_curve_to(
            at(12. + breeze, -74.),
            at(46., -70.),
            at(28. + breeze, -99.),
        );
        path.quadratic_curve_to(at(50. + breeze, -116.), at(56., -104.));
        path.bezier_curve_to(at(64., -75.), at(22. + breeze, -70.), at(20., -56.));
        path.close();
    });
    frame.fill(
        &smoke,
        gradient::Linear::new(at(18., -56.), at(18., -105.))
            .add_stop(0., tint(SNOW, 0.18))
            .add_stop(1., tint(SNOW, 0.)),
    );
}
