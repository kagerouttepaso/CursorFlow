use super::*;
use crate::{config::Preset, motion::Motion};

mod timing;

fn pixels(gpu: &Pipeline, c: &Constants, width: u32, height: u32) -> Result<Vec<u8>> {
    preview::readback(gpu, c, width, height, &[])
}
#[test]
fn preset_cards_are_distinct() -> Result<()> {
    let gpu = Pipeline::new()?;
    let images = preview::previews(&gpu, &Preset::default())?;
    assert_eq!(images.len(), crate::config::Kind::ALL.len());
    for (i, image) in images.iter().enumerate() {
        assert!(images[..i].iter().all(|other| other != image));
        assert!(
            image
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[0] > 60 || p[1] > 60 || p[2] > 60)
                .count()
                > 200
        );
    }
    Ok(())
}

#[test]
fn pastel_trails_fade_to_white_without_a_gray_outline() -> Result<()> {
    use crate::config::{Color, Kind};
    let gpu = Pipeline::new()?;
    let mut cfg = Preset::default();
    for kind in [Kind::Flow, Kind::Silk, Kind::Comet, Kind::Ink, Kind::Arc] {
        cfg.select(kind);
        cfg.set_color(Color::Fixed([255, 201, 231]));
        assert_eq!(cfg.rgb(), [255, 201, 231]);
        let colored_edge = matches!(kind, Kind::Ink | Kind::Arc);
        if colored_edge {
            // 枝の交差では線ごとのRGBの最大値が合成される。色相は合成前の縁で照合する。
            let [r, g, b] = cfg.style.edge;
            assert!(((r - b) / (r - g) - (255. - 231.) / (255. - 201.)).abs() < 1e-5);
        }
        let mut motion = Motion::default();
        for i in 0..=200 {
            motion.push(Point(20. + i as f32, 64.), i as f64 * 0.001, 1., &cfg);
        }
        for power in [0., 1.] {
            let mut state = motion.frame(0.2, &cfg);
            state.focus = power;
            state.locating = power > 0.;
            let mut knots = vec![];
            let mut frame = cfg.compose(&state, &mut knots);
            frame.dim = 0.;
            let mut c = Constants::scene(&frame, &knots);
            c.frame[0] = [0., 0., 1. / 256., 1. / 128.];
            c.quad = [0., 0., 256., 128.];
            let data = pixels(&gpu, &c, 256, 128)?;
            let mut strongest = 0;
            for &[b, g, r, a] in data.as_chunks::<4>().0 {
                // 白地に合成すると赤は 255-(a-r)。灰色の影が色差を上回らないこと。
                assert!(g <= b && b <= r && r <= a, "{kind:?} {power}");
                if colored_edge {
                    // 絵の具と放電は輪郭にも灰色の成分を残さない。
                    assert!(a - r <= 1, "{kind:?} {power}: {r} {g} {b} {a}");
                } else {
                    assert!(a - r <= r - g + 2, "{kind:?} {power}: {r} {g} {b} {a}");
                }
                strongest = strongest.max(r - g);
            }
            // Ink と Arc では地色より鮮やかな縁がある。ほかの3種は元の淡さを保つ。
            let expected = if colored_edge { 55..=118 } else { 10..=56 };
            assert!(
                expected.contains(&strongest),
                "{kind:?} {power}: {strongest}"
            );
        }
    }
    Ok(())
}

#[test]
fn precision_moves_and_stops_keep_the_target_clear_at_maximum_width() -> Result<()> {
    use crate::config::Kind;
    let gpu = Pipeline::new()?;
    for kind in [Kind::Wake, Kind::Mercury, Kind::Arc] {
        let mut cfg = Preset::default();
        cfg.select(kind);
        cfg.trail.lifetime = 0.5;
        cfg.trail.half_width = 18.;
        cfg.trail.smoothing = 1.;
        for (speed, rest) in [(160., 0.), (2100., 0.075)] {
            let mut motion = Motion::default();
            for i in 0..=500 {
                let t = i as f64 / 1000.;
                motion.push(
                    Point((140. + (t as f32 - 0.5) * speed).round(), 70.),
                    t,
                    1.,
                    &cfg,
                );
            }
            let mut knots = vec![];
            let frame = cfg.compose(&motion.frame(0.5 + rest, &cfg), &mut knots);
            let mut c = Constants::scene(&frame, &knots);
            c.frame[0] = [0., 0., 1. / 220., 1. / 140.];
            if !knots.is_empty() {
                c.quad = [0., 0., 220., 140.];
            }
            let data = pixels(&gpu, &c, 220, 140)?;
            let mut covered = 0u32;
            for (i, p) in data.as_chunks::<4>().0.iter().enumerate() {
                let x = i % 220;
                let y = i / 220;
                if x.abs_diff(140).pow(2) + y.abs_diff(70).pow(2) <= 12 * 12 {
                    assert_eq!(p[3], 0, "{kind:?}: {speed} ({x},{y})");
                }
                covered += p[3] as u32;
            }
            if rest == 0. {
                // 操作点の外では銀の反射や波頭の明るさを保ち、覆う面積を抑える。
                assert!(covered < 255 * 240, "{kind:?} low speed coverage {covered}");
                if kind == Kind::Wake {
                    // 輪郭の通る位置は波の年齢で変わる。上下とも軌道から
                    // 20 px以上離れたところまで、はっきりした円弧が届く。
                    for ys in [25..50, 90..115] {
                        assert!(
                            ys.into_iter()
                                .any(|y| (72..132).any(|x| data[(y * 220 + x) * 4 + 3] > 65))
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn changing_speed_does_not_flash_the_whole_wake_or_liquid() -> Result<()> {
    use crate::config::Kind;
    let gpu = Pipeline::new()?;
    for kind in [Kind::Wake, Kind::Mercury] {
        let mut cfg = Preset::default();
        cfg.select(kind);
        cfg.trail.lifetime = 0.5;
        cfg.trail.smoothing = 0.7;
        let mut m = Motion::default();
        let mut knots = vec![];
        let mut coverage = vec![];
        // 円を描きながら手元で小さく加減速。合成前のαの総和が
        // 入力ごとに上下すれば、尾全体が点滅して見える。
        for i in 0..=1200 {
            let x = i as f32 / 1310.;
            let a = x * std::f32::consts::TAU + 0.1 * (x * 50.).sin();
            let p = Point(
                (200. + 120. * a.cos()).round(),
                (150. + 77. * a.sin()).round(),
            );
            let t = i as f64 / 1000.;
            m.push(p, t, 1., &cfg);
            if i < 450 || i % 16 != 0 {
                continue;
            }
            let frame = cfg.compose(&m.frame(t, &cfg), &mut knots);
            let mut c = Constants::scene(&frame, &knots);
            c.frame[0] = [0., 0., 1. / 400., 1. / 300.];
            c.quad = [0., 0., 400., 300.];
            coverage.push(
                pixels(&gpu, &c, 400, 300)?
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| u64::from(p[3]))
                    .sum::<u64>(),
            );
        }
        let changes = coverage
            .windows(2)
            .map(|p| p[0].abs_diff(p[1]))
            .sum::<u64>();
        assert!(
            changes * 8 < coverage.iter().sum::<u64>(),
            "{kind:?}: {coverage:?}"
        );
    }
    Ok(())
}

#[test]
fn wake_interferes_only_where_separate_passes_meet() -> Result<()> {
    use crate::config::Kind;
    let gpu = Pipeline::new()?;
    let mut cfg = Preset::default();
    cfg.select(Kind::Wake);
    let mut frame = cfg.compose(&Motion::default().frame(0., &cfg), &mut vec![]);
    frame.opacity = 1.;
    frame.speeds = [1600., 1600.];
    // 水平の波頭と、時間を置いて戻ってきた垂直の波頭を画素の中央で交差させる。
    let wave = |x, y, u| Knot {
        pos: Point(x, y),
        u,
        radius: 25.,
    };
    let mut path = [
        Knot {
            radius: 9.,
            ..wave(-64.5, 112.5, 0.)
        },
        wave(16.5, 112.5, 0.08),
        wave(224.5, 112.5, 0.2),
        wave(224.5, 224.5, 0.26),
        wave(112.5, 224.5, 0.38),
        wave(112.5, 16.5, 0.58),
    ];
    let render = |knots: &[Knot]| {
        let mut c = Constants::scene(&frame, knots);
        c.frame[0] = [0., 0., 1. / 256., 1. / 256.];
        c.quad = [0., 0., 256., 256.];
        pixels(&gpu, &c, 256, 256)
    };
    let single = render(&path[..3])?;
    let crossed = render(&path)?;
    let peak = (96 * 256 + 96) * 4;
    let trough = peak + 3 * 4;
    // 山同士は白く、山と谷は透ける。交差していない場所には影響しない。
    assert!(crossed[peak + 2].saturating_sub(single[peak + 2]) > 35);
    assert!(single[trough + 3].saturating_sub(crossed[trough + 3]) > 35);
    let away = (96 * 256 + 56) * 4;
    assert_eq!(crossed[away..away + 4], single[away..away + 4]);
    for k in &mut path {
        k.u *= 0.1;
    }
    let adjacent = render(&path)?;
    assert_eq!(adjacent[peak..peak + 4], single[peak..peak + 4]);
    Ok(())
}

#[test]
fn wake_follows_the_common_tangents_and_the_outer_arc_at_a_turn() -> Result<()> {
    use crate::config::Kind;
    let gpu = Pipeline::new()?;
    let mut cfg = Preset::default();
    cfg.select(Kind::Wake);
    let mut frame = cfg.compose(&Motion::default().frame(0., &cfg), &mut vec![]);
    frame.opacity = 1.;
    frame.speeds = [1800., 1800.];
    // 水平移動から直角に折り返す。半径28の円の左上は二つの接点を結ぶ円弧。
    let wave = |x, y, u, r: f32| Knot {
        pos: Point(x, y),
        u,
        radius: 9. + r,
    };
    let knots = [
        wave(240., 95., 0., 0.),
        wave(140., 95., 0.25, 28.),
        wave(140., 195., 0.5, 56.),
    ];
    let mut c = Constants::scene(&frame, &knots);
    c.frame[0] = [0., 0., 1. / 256., 1. / 256.];
    c.quad = [0., 0., 256., 256.];
    let data = pixels(&gpu, &c, 256, 256)?;
    let alpha = |x: f32, y: f32| data[(y as usize * 256 + x as usize) * 4 + 3];
    for deg in 76..=162 {
        let (s, c) = (deg as f32).to_radians().sin_cos();
        assert!(alpha(140. + 28. * c, 95. - 28. * s) > 160, "gap at {deg}");
        assert!(
            alpha(140. + 35. * c, 95. - 35. * s) < 8,
            "overshoot at {deg}"
        );
    }
    // 直線部の傾きは半径の増分 / 接点間の距離。
    for x in 165..230 {
        let x = x as f32 + 0.5;
        let offset = (240. - x) * 28. / 96.;
        assert!(alpha(x, 95. - offset) > 150);
        assert!(alpha(x, 95. - offset - 7.) < 8);
    }
    Ok(())
}

#[test]
fn wake_opens_away_from_the_pointer_and_mercury_separates_at_speed() -> Result<()> {
    use crate::config::Kind;
    let gpu = Pipeline::new()?;
    let render = |kind, speed: f32| {
        let mut cfg = Preset::default();
        cfg.select(kind);
        let mut m = Motion::default();
        for i in 0..=400 {
            m.push(
                Point(430. - (400 - i) as f32 * speed, 88.),
                i as f64 * 0.001,
                1.,
                &cfg,
            );
        }
        let mut knots = Vec::new();
        let frame = cfg.compose(&m.frame(0.4, &cfg), &mut knots);
        let mut c = Constants::scene(&frame, &knots);
        c.frame[0] = [0., 0., 1. / 480., 1. / 176.];
        c.quad = [0., 0., 480., 176.];
        pixels(&gpu, &c, 480, 176)
    };
    let wake = render(Kind::Wake, 2.)?;
    let spread = |x: usize| {
        (0usize..176)
            .filter(|&y| wake[(y * 480 + x) * 4 + 3] > 70)
            .map(|y| y.abs_diff(88))
            .max()
            .unwrap_or(0)
    };
    assert!(spread(380) > 0 && spread(210) > spread(380) + 7);
    let fast = render(Kind::Mercury, 3.)?;
    let slow = render(Kind::Mercury, 0.52)?;
    let occupied = |pixels: &[u8], x: usize| (0..176).any(|y| pixels[(y * 480 + x) * 4 + 3] > 50);
    assert!((375..405).all(|x| occupied(&slow, x)));
    assert!((418..430).all(|x| !occupied(&slow, x)));
    assert!((80..265).any(|x| !occupied(&fast, x)));
    assert!((80..265).any(|x| occupied(&fast, x)));
    // 液滴から離れた場所に描画用の矩形が出ないこと。
    assert!((0..480).all(|x| fast[(60 * 480 + x) * 4 + 3] == 0));
    Ok(())
}

#[test]
fn silk_reflection_moves_between_the_edges_even_when_the_outline_is_fixed() -> Result<()> {
    let gpu = Pipeline::new()?;
    let mut cfg = Preset::default();
    cfg.select(crate::config::Kind::Silk);
    let mut effect = cfg.compose(&Motion::default().frame(0., &cfg), &mut vec![]);
    effect.opacity = 1.;
    // まっすぐ広げた絹。縁と折り目の線が届かない内側で光沢の位置を比較する。
    const N: usize = MAX_SEGMENTS / 3;
    let mut knots = [Knot::default(); MAX_SEGMENTS + 1];
    for i in 0..=N {
        let u = i as f32 / N as f32;
        for (j, y) in [(i, 8.), (2 * N - i, 40.), (2 * N + i, 72.)] {
            knots[j] = Knot {
                pos: Point(16. + 192. * u, y),
                u,
                radius: 3.,
            };
        }
    }
    let mut c = Constants::scene(&effect, &knots);
    c.frame[0] = [0., 0., 1. / 224., 1. / 80.];
    c.quad = [0., 0., 224., 80.];
    let mut peaks = vec![];
    for phase in [0., std::f32::consts::FRAC_PI_2] {
        c.curtain[2] = phase;
        let image = pixels(&gpu, &c, 224, 80)?;
        let mut peak = (0, 0);
        for y in (13..36).chain(45..68) {
            let a = image[(y * 224 + 64) * 4 + 3];
            assert!(a > 64);
            peak = peak.max((a, y));
        }
        peaks.push(peak.1);
    }
    assert!(peaks[0].abs_diff(peaks[1]) > 8);
    Ok(())
}

#[test]
fn shake_only_dims_the_background_even_when_stopping() -> Result<()> {
    let gpu = Pipeline::new()?;
    let mut c = Constants::new(&[]);
    c.frame[0] = [0., 0., 1. / 720., 1. / 32.];
    c.frame[2][0] = 0.30;
    for energy in [0., 0.1, 0.5, 1., 0.2, 0.] {
        c.frame[1] = [0., 0., 1., energy];
        let data = pixels(&gpu, &c, 720, 32)?;
        assert!(
            data.as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel == &data[..4])
        );
        assert!((data[3] as f32 - 255. * 0.30 * energy).abs() <= 1.);
    }
    Ok(())
}

#[test]
fn slow_strokes_and_stopping_do_not_fold_the_pattern_around_the_cursor() {
    use crate::config::Kind;
    let mut cfg = Preset::default();
    cfg.trail.lifetime = 0.3;
    for kind in [Kind::Silk, Kind::Aurora, Kind::Ink] {
        cfg.select(kind);
        let mut m = Motion::default();
        let mut knots = vec![];
        for i in 0..=500 {
            let t = i as f64 / 1000.;
            m.push(Point((t * 110.).round() as f32, 1.), t, 1., &cfg);
        }
        let short = cfg.compose(&m.frame(0.5, &cfg), &mut knots);
        assert_eq!(short.detail, 0.);
        assert!(short.opacity > 0.9);
        for i in 1..=300 {
            m.push(
                Point(55. + i as f32 * 2., 1.),
                0.5 + i as f64 / 1000.,
                1.,
                &cfg,
            );
        }
        assert_eq!(cfg.compose(&m.frame(0.8, &cfg), &mut knots).detail, 1.);
        let rest = cfg.compose(&m.frame(0.90, &cfg), &mut knots);
        assert_eq!(rest.detail, 0.);
        assert!(rest.opacity > 0.);
    }
}

#[test]
fn aurora_has_no_gaps_between_the_fast_stroke_and_its_curtain() -> Result<()> {
    let gpu = Pipeline::new()?;
    let mut cfg = Preset::default();
    cfg.select(crate::config::Kind::Aurora);
    // 9,000 px/s で横切る。幕の裾から 12 px 上までを、移動方向に沿って調べる。
    let mut motion = Motion::default();
    for i in 0..=300 {
        motion.push(
            Point(1600. - 9. * (300 - i) as f32, 90.),
            i as f64 * 0.001,
            1.,
            &cfg,
        );
    }
    let mut knots = vec![];
    let frame = cfg.compose(&motion.frame(0.3, &cfg), &mut knots);
    let mut c = Constants::scene(&frame, &knots);
    c.frame[0] = [0., 0., 1. / 1640., 1. / 120.];
    c.quad = [0., 0., 1640., 120.];
    let data = pixels(&gpu, &c, 1640, 120)?;
    for y in 78..=90 {
        for x in 650..1150 {
            assert!(data[(y * 1640 + x) * 4 + 3] > 32, "光の切れ目 {x},{y}");
        }
    }
    Ok(())
}

#[test]
fn comet_sparks_keep_moving_beyond_the_ribbon_and_expire() -> Result<()> {
    let gpu = Pipeline::new()?;
    let mut cfg = Preset::default();
    cfg.select(crate::config::Kind::Comet);
    let mut emitter = crate::effects::comet::Comet::default();
    for i in 0..=200 {
        emitter.push(Point(30. + i as f32, 64.), i as f64 * 0.001, 1., 0., &cfg);
    }
    let mut constants = Constants::new(&[]);
    constants.frame[0] = [0., 0., 1. / 320., 1. / 128.];
    constants.frame[3] = [1., 0.8, 0.3, 1.];
    let mut render = |t| {
        let stars = emitter.sample(t);
        let bounds = particles::bounds(stars);
        let data = preview::readback(&gpu, &constants, 320, 128, stars)?;
        let mut lit = 0;
        for (i, pixel) in data.as_chunks::<4>().0.iter().enumerate() {
            if pixel[3] == 0 {
                continue;
            }
            let b = bounds.unwrap();
            let x = (i % 320) as i32;
            let y = (i / 320) as i32;
            assert!((b.left..b.right).contains(&x) && (b.top..b.bottom).contains(&y));
            lit += 1;
        }
        Ok::<_, Error>((data, lit))
    };
    let (first, n) = render(0.20)?;
    let (next, m) = render(0.245)?;
    assert!(n > 30 && m > 30 && first != next);
    assert_eq!(render(0.8)?.1, 0);
    Ok(())
}

#[test]
fn crossing_preserves_both_strokes_without_overexposure() -> Result<()> {
    use crate::config::Kind;
    let gpu = Pipeline::new()?;
    let mut cfg = Preset::default();
    // 画面の外で折り返し、斜めに交差する2本。個別に描いた場合と全画素を照合する。
    let knot = |x, y, u, radius| Knot {
        pos: Point(x, y),
        u,
        radius,
    };
    let path = [
        knot(-120., 30., 0., 33.),
        knot(360., 84., 0.12, 32.),
        knot(360., 27., 0.27, 29.),
        knot(-120., 93., 0.43, 24.),
    ];
    for kind in [Kind::Silk, Kind::Aurora, Kind::Ink] {
        cfg.select(kind);
        for power in [0., 0.42, 0.75, 1.] {
            let mut frame = cfg.compose(&Motion::default().frame(0., &cfg), &mut vec![]);
            frame.energy = power;
            frame.detail = 1.;
            frame.charge = power;
            frame.opacity = 1.;
            frame.scale = 1.;
            frame.dim = 0.;
            let draw = |knots: &[Knot]| {
                let mut constants = Constants::scene(&frame, knots);
                constants.frame[0] = [0., 0., 1. / 240., 1. / 120.];
                constants.quad = [0., 0., 240., 120.];
                pixels(&gpu, &constants, 240, 120)
            };
            let a = draw(&path[..2])?;
            let b = draw(&path[2..])?;
            let both = draw(&path)?;
            let error = (0..both.len())
                .map(|i| both[i].abs_diff(a[i].max(b[i])))
                .max()
                .unwrap();
            assert!(error <= 1, "{kind:?} 強さ {power} 最大階調差 {error}");
        }
    }
    Ok(())
}

#[test]
fn gpu_stroke_stays_inside_taper_and_never_accumulates() -> Result<()> {
    let gpu = Pipeline::new()?;
    let mut cfg = Preset::default();
    cfg.trail.half_width = 18.;
    for (name, path) in [
        (
            "hairpin",
            (|t: f32| Point(280. - (t - 0.5).abs() * 460., 85. + 10. * t)) as fn(f32) -> Point,
        ),
        ("slow", |t: f32| {
            Point(
                130. + t * 45.,
                100. + 12. * (t * std::f32::consts::PI).sin(),
            )
        }),
        ("cross", |t: f32| {
            Point(160. + 110. * (t * 6.).sin(), 100. + 60. * (t * 12.).sin())
        }),
    ] {
        let mut motion = Motion::default();
        for i in 0..=100 {
            motion.push(path(i as f32 / 100.), i as f64 * 0.002, 1., &cfg);
        }
        let mut knots = vec![];
        cfg.compose(&motion.frame(0.2, &cfg), &mut knots);
        let mut c = Constants::new(&knots);
        let r = c.extent().unwrap();
        c.frame[0] = [0., 0., 1. / 320., 1. / 200.];
        c.frame[3] = [1., 1., 1., 0.5];
        c.quad = [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32];
        let alpha = pixels(&gpu, &c, 320, 200)?.into_iter().skip(3).step_by(4);
        let mut lit = 0;
        let mut outside = 0;
        for (i, a) in alpha.enumerate() {
            if a == 0 {
                continue;
            }
            assert!(a <= 128, "{name}: alpha={a}");
            lit += 1;
            let p = Point((i % 320) as f32 + 0.5, (i / 320) as f32 + 0.5);
            // 各区間を端の半径で線形に絞った領域と独立に照合。
            if !knots.windows(2).any(|w| {
                let d = w[1].pos - w[0].pos;
                let v = p - w[0].pos;
                let t = ((v.0 * d.0 + v.1 * d.1) / (d.0 * d.0 + d.1 * d.1).max(1e-6)).clamp(0., 1.);
                let v = v - d * t;
                v.0.hypot(v.1) <= w[0].radius * (1. - t) + w[1].radius * t
            }) {
                outside += 1;
            }
        }
        eprintln!("{name}: {lit} lit, {outside} outside");
        assert!(lit > 150);
        assert_eq!(outside, 0);
    }
    Ok(())
}

#[test]
fn translated_viewport_keeps_the_same_pixels() -> Result<()> {
    let gpu = Pipeline::new()?;
    let (w, h) = (1920, 1080);
    let screen = RECT {
        right: w as i32,
        bottom: h as i32,
        ..Default::default()
    };
    let region = RECT {
        left: 1150,
        right: 1750,
        top: 507,
        bottom: 921,
    };
    let mut cfg = Preset::default();
    let mut emitter = crate::effects::comet::Comet::default();
    let mut motion = Motion::default();
    let mut knots = Vec::new();
    cfg.select(crate::config::Kind::Comet);
    for i in 0..=220 {
        let t = i as f64 * 0.001;
        let p = Point(
            -678. + i as f32 * 1.63,
            717. + 100. * (i as f32 * 0.03).sin(),
        );
        motion.push(p, t, 1., &cfg);
        emitter.push(p, t, 1., 0., &cfg);
    }
    let state = motion.frame(0.220, &cfg);
    let stars = emitter.sample(0.220);
    assert!(!stars.is_empty());
    for kind in crate::config::Kind::ALL {
        cfg.select(kind);
        let effect = cfg.compose(&state, &mut knots);
        let mut c = Constants::scene(&effect, &knots);
        c.frame[0] = [-1920., 0., 1. / w as f32, 1. / h as f32];
        c.quad = [0., 0., w as f32, h as f32];
        let sparks = if kind == crate::config::Kind::Comet {
            stars
        } else {
            &[]
        };
        let full = preview::readback(&gpu, &c, w, h, sparks)?;
        let layout = viewport::Placement::default().choose(
            screen,
            viewport::compact(screen),
            region,
            false,
            !sparks.is_empty(),
        );
        assert_eq!(layout.is_none(), !sparks.is_empty());
        let (x, y) = layout.unwrap_or_default().offset();
        let (x, y) = (x as usize, y as usize);
        assert_eq!(x > 0 && y > 0, sparks.is_empty());
        c.frame[1][0] = x as f32;
        c.frame[1][1] = y as f32;
        let moved = preview::readback(&gpu, &c, w, h, sparks)?;
        let mut lit = 0;
        for (row, line) in full.chunks_exact(w as usize * 4).enumerate().skip(y) {
            let offset = (row - y) * w as usize * 4;
            let expected = &line[x * 4..];
            lit += expected.iter().filter(|&&v| v > 0).count();
            assert!(
                expected == &moved[offset..offset + expected.len()],
                "{kind:?}, y={row}"
            );
        }
        assert!(lit > 100);
    }
    Ok(())
}

// CF_DUMP=<出力ファイル> cargo test --release dump_frames -- --ignored
// 同じ入力から描いた合成前の画素の要約を書き出す。変更前後の出力を比べ、
// 軽量化で見た目が変わっていないことを確かめる。値は GPU とドライバーごとに異なる。
#[test]
#[ignore = "変更前後の画素比較用"]
fn dump_frames() -> Result<()> {
    use std::fmt::Write;
    let Some(out) = std::env::var_os("CF_DUMP") else {
        return Ok(());
    };
    let gpu = Pipeline::new()?;
    let digest = |bytes: &[u8]| {
        let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        let lit = bytes.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count();
        format!("{hash:016x} lit={lit}")
    };
    let mut text = String::new();
    for (i, image) in preview::previews(&gpu, &Preset::default())?
        .iter()
        .enumerate()
    {
        let _ = writeln!(text, "preview {i} {}", digest(image));
    }
    for kind in crate::config::Kind::ALL {
        let mut cfg = Preset::default();
        cfg.select(kind);
        let mut motion = Motion::default();
        let mut marks = crate::effects::marks::Marks::default();
        let mut knots = vec![];
        let mut shaken = false;
        for i in 0..=2200 {
            let t = i as f64 * 0.001;
            let s = t as f32;
            // 円を描いてから大きく振り、通常の軌跡とシェイクの両方を通す。
            let p = if i < 700 {
                Point(320. + 150. * (s * 9.).cos(), 200. + 120. * (s * 9.).sin())
            } else {
                Point(
                    320. + 700. * ((s - 0.7) * 25.).sin(),
                    200. + 40. * ((s - 0.7) * 9.).sin(),
                )
            };
            let p = Point(p.0.round(), p.1.round());
            motion.push(p, t, 1., &cfg);
            marks.push(p, t, 1., motion.energy(t, &cfg), &cfg);
            if i % 50 != 25 || i < 100 {
                continue;
            }
            let state = motion.frame(t, &cfg);
            let frame = cfg.compose(&state, &mut knots);
            let sparks = marks.sample(kind, state.time);
            shaken |= frame.energy > 0.;
            let mut c = Constants::scene(&frame, &knots);
            c.frame[0] = [0., 0., 1. / 640., 1. / 400.];
            if !knots.is_empty() {
                c.quad = [0., 0., 640., 400.];
            }
            let _ = writeln!(
                text,
                "{kind:?} {i} energy={:.4} sparks={} {}",
                frame.energy,
                sparks.len(),
                digest(&preview::readback(&gpu, &c, 640, 400, sparks)?)
            );
        }
        // シェイクが発動しない入力では、シェイク中の画面を比べたことにならない。
        assert!(shaken, "{kind:?} でシェイクが発動していない");
    }
    std::fs::write(out, text).unwrap();
    Ok(())
}

#[test]
fn failed_secondary_surface_keeps_primary_and_can_recover() -> Result<()> {
    let instance =
        unsafe { HINSTANCE(windows::Win32::System::LibraryLoader::GetModuleHandleW(None)?.0) };
    register(instance)?;
    let owner = crate::owner(instance)?;
    let mut renderer = Renderer::new()?;
    let primary = RECT {
        right: 240,
        bottom: 120,
        ..Default::default()
    };
    renderer.refresh_areas(instance, owner.0, &[primary])?;
    let window = renderer.screens[0].window.0;
    // 初回表示より先にシェルの全画面判定から除外する。
    let check_overlay = |hwnd| unsafe {
        assert!(!IsWindowVisible(hwnd).as_bool());
        assert_eq!(GetPropW(hwnd, w!("NonRudeHWND")).0 as usize, 1);
    };
    check_overlay(window);
    // 幅ゼロの仮想画面はDXGIの合成用スワップチェーンを作れない。
    let mut secondary = RECT {
        left: 240,
        right: 240,
        ..primary
    };
    assert!(
        renderer
            .refresh_areas(instance, owner.0, &[primary, secondary])
            .is_err()
    );
    assert_eq!(renderer.screens.len(), 1);
    assert_eq!(renderer.screens[0].window.0, window);
    secondary.right = 480;
    renderer.refresh_areas(instance, owner.0, &[primary, secondary])?;
    assert_eq!(renderer.screens.len(), 2);
    assert_eq!(renderer.screens[0].window.0, window);
    check_overlay(renderer.screens[1].window.0);

    // 全面暗転と軌跡が両画面にかかる状態で、片方ずつ全画面に切り替える。
    let cfg = Preset::default();
    let mut frame = cfg.compose(&Motion::default().frame(0., &cfg), &mut vec![]);
    frame.locating = true;
    frame.dim = 0.001;
    let knots = [
        Knot {
            pos: Point(180., 64.),
            u: 0.,
            radius: 8.,
        },
        Knot {
            pos: Point(300., 64.),
            u: 1.,
            radius: 8.,
        },
    ];
    let waits = [renderer.screens[0].wait, renderer.screens[1].wait];
    renderer.set_paused(&[secondary], None);
    assert!(renderer.active_scale(Point(239., 64.)).is_some());
    assert_eq!(renderer.active_scale(Point(240., 64.)), None);
    renderer.render(&frame, &knots, &[], None)?;
    assert!(renderer.waits().eq([waits[0]]));
    assert!(renderer.screens[1].previous.is_none());
    assert!(!unsafe { IsWindowVisible(renderer.screens[1].window.0) }.as_bool());
    renderer.set_paused(&[primary], None);
    assert!(!unsafe { IsWindowVisible(window) }.as_bool());
    assert!(!renderer.screens[0].initialized);
    assert!(renderer.screens[0].previous.is_none());
    renderer.render(&frame, &knots, &[], None)?;
    assert!(renderer.waits().eq([waits[1]]));
    assert!(renderer.screens[1].previous.is_some());
    renderer.set_paused(&[primary, secondary], None);
    assert!(renderer.waits().next().is_none());
    assert!(renderer.screens.iter().all(|s| s.previous.is_none()));
    Ok(())
}
