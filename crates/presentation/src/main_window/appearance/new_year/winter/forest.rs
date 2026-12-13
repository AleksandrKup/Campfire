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
    for (radius, opacity) in [(53., 0.018), (37., 0.035), (26., 0.06)] {
        dot(frame, center, radius * scale, [239, 232, 181], opacity);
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
    for left in [-35., -17., 12., 26.] {
        for offset in [0., 4.5] {
            frame.fill_rectangle(
                Point::new(left + offset, -18.),
                Size::new(3.5, 10.),
                tint(GOLD, 1.),
            );
        }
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

pub(super) fn lights(frame: &mut Frame, seconds: f32) {
    let size = frame.size();
    let scale = scale(size);
    if scale < 0.24 {
        return;
    }
    for (index, (fraction, top)) in [
        (0.27, 128.),
        (0.43, 74.),
        (0.62, 102.),
        (0.74, 143.),
        (0.34, 163.),
    ]
    .into_iter()
    .enumerate()
    {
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
    let at = |x, y| {
        Point::new(
            size.width - (150. - x) * scale,
            size.height - (33. - y) * scale,
        )
    };
    for left in [-31., -13., 16., 30.] {
        let flicker = 0.19 + 0.03 * (seconds * 2.8 + left).sin();
        dot(frame, at(left, -13.), 9. * scale, GOLD, flicker);
        dot(frame, at(left, -13.), 16. * scale, GOLD, flicker * 0.33);
    }
    for index in 0..7 {
        let t = (seconds * 0.16 + index as f32 / 7.).fract();
        let wind = 18. + t * (26. + 8. * (seconds * 0.69 + t * 5.).sin());
        dot(
            frame,
            at(wind, -57. - t * 54.),
            scale * (2.5 + t * 6.),
            SNOW,
            0.18 * (1. - t),
        );
    }
}
