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
    assert!((375..430).all(|x| occupied(&slow, x)));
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
    Ok(())
}
