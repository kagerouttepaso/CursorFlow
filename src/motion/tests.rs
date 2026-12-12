use super::*;
use crate::effects::Knot;
fn stroke(m: &Motion, t: f64, cfg: &Preset, v: &mut Vec<Knot>) -> f32 {
    cfg.compose(&m.frame(t, cfg), v).opacity
}
fn charge(m: &Motion, t: f64, cfg: &Preset) -> f32 {
    cfg.compose(&m.frame(t, cfg), &mut vec![]).charge
}
use crate::limits::MAX_SEGMENTS;
use std::f32::consts::TAU;

#[test]
fn shake_strength_tracks_acceleration_without_pulsing_at_reversals() {
    let mut cfg = Preset::default();
    cfg.shake.threshold = 5000.;
    cfg.shake.min_span = 1500.;
    for hz in [125, 500, 1000] {
        let profile = |path: fn(f32) -> Point| {
            let mut m = Motion::default();
            let mut sample = 0;
            let mut levels = [0.; 481];
            for (i, level) in levels.iter_mut().enumerate() {
                let now = i as f64 / 160.;
                while sample as f64 / hz as f64 <= now {
                    let t = sample as f64 / hz as f64;
                    let p = path(t as f32);
                    m.push(Point(p.0.round(), p.1.round()), t, 1., &cfg);
                    sample += 1;
                }
                *level = m.energy(now, &cfg);
            }
            assert!(levels.windows(2).all(|w| (w[0] - w[1]).abs() < 0.07));
            levels
        };
        // 発動条件を満たしたまま円を描く速さを落とし、再び加速する。
        let circle = profile(|t| {
            let angle = TAU * (3.3 * t - 1.1 * (t - 0.8).clamp(0., 1.));
            Point(900. * angle.cos(), 900. * angle.sin())
        });
        assert!(circle[128] > 0.95 && (0.2..0.7).contains(&circle[240]) && circle[400] > 0.95);
        // 毎秒4往復では、折り返しのたびに光が明滅しない。
        let swings = profile(|t| Point(850. * (TAU * 4. * t).sin(), 0.));
        let (min, max) = swings[160..]
            .iter()
            .fold((1f32, 0f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        assert!(min > 0.85 && max - min < 0.03);
    }
}

#[test]
fn circles_keep_their_radius_along_the_trail() {
    let cfg = Preset::default();
    for hz in [1., 2., 3., 4.] {
        let (m, _) = simulate(
            1.,
            |t| Point((t * TAU * hz).cos(), (t * TAU * hz).sin()) * 400.,
            &cfg,
        );
        let mut v = vec![];
        stroke(&m, 1., &cfg, &mut v);
        let inset = |u: f32| 400. - v.iter().find(|k| k.u == u).unwrap().pos.len();
        eprintln!(
            "{hz} rps: 25% {:.2}, 50% {:.2}, 75% {:.2} px",
            inset(0.25),
            inset(0.50),
            inset(0.75)
        );
        assert!(inset(0.50).abs() < 8.5);
        assert!((inset(0.25) - inset(0.75)).abs() < 0.5);
    }
}

#[test]
fn different_styles_share_motion_and_shake() {
    let mut cfg = Preset::default();
    let (m, _) = simulate(1., |t| Point(560. * (t * TAU * 5.).sin(), 40.), &cfg);
    let frame = m.frame(1., &cfg);
    let (mut a, mut b) = (vec![], vec![]);
    let first = cfg.compose(&frame, &mut a);
    cfg.style.boost_width = 0.;
    cfg.style.core = [1., 0.6, 0.2];
    let second = cfg.compose(&frame, &mut b);
    assert!(first.locating && second.locating);
    assert_eq!(first.energy, second.energy);
    assert!(a[0].radius > b[0].radius);
    assert_ne!(first.style.core, second.style.core);
    assert!(a.iter().map(|k| k.pos).eq(b.iter().map(|k| k.pos)));
}

#[test]
fn suppresses_one_pixel_jitter_at_low_speed() {
    let mut m = Motion::default();
    let c = Preset::default();
    for i in 0..250 {
        m.push(
            Point((i / 8) as f32, (i % 2) as f32),
            i as f64 * 0.004,
            1.,
            &c,
        );
        if i > 100 {
            assert!((m.frame(i as f64 * 0.004, &c).controls.unwrap()[2].1 - 0.5).abs() < 0.10);
            assert!((m.center.0 - m.frame(i as f64 * 0.004, &c).controls.unwrap()[0].0).abs() < 2.);
        }
    }
}

#[test]
fn follows_fast_swipes_with_subpixel_lag() {
    let mut m = Motion::default();
    let c = Preset::default();
    for i in 0..120 {
        m.push(Point(6. * i as f32, 3.), i as f64 * 0.001, 1., &c);
    }
    let mut v = vec![];
    stroke(&m, 0.119, &c, &mut v);
    assert_eq!(v[0].pos, m.center);
}

#[test]
fn stroke_is_bounded_and_monotone_at_hairpins() {
    let mut m = Motion::default();
    let c = Preset::default();
    let mut v = vec![];
    for (i, x) in [0., 100., 200., 100., 20., 80., 130.]
        .into_iter()
        .enumerate()
    {
        m.push(Point(x, 0.), i as f64 * 0.01, 1., &c);
    }
    assert!(stroke(&m, 0.06, &c, &mut v) > 0.);
    assert_eq!(v.len(), MAX_SEGMENTS + 1);
    assert_eq!(v[0].pos, m.center);
    assert_eq!(v[0].u, 0.);
    assert_eq!(v[0].radius, c.trail.half_width);
    assert!(
        v.windows(2)
            .all(|w| w[0].u < w[1].u && w[0].radius > w[1].radius)
    );
    assert!(
        v.iter()
            .all(|k| k.pos.1 == 0. && (0.0..=200.).contains(&k.pos.0))
    );
    assert_eq!(v.last().unwrap().u, 1.);
    stroke(&m, 0.4, &c, &mut v);
    assert!(v.is_empty());
}

fn simulate(scale: f32, path: impl Fn(f32) -> Point, cfg: &Preset) -> (Motion, Vec<f32>) {
    let mut m = Motion::default();
    let mut e = vec![];
    for i in 0..=500 {
        let t = i as f64 * 0.002;
        m.push(path(t as f32) * scale, t, scale, cfg);
        e.push(m.energy(t, cfg));
    }
    (m, e)
}

#[test]
fn ignores_tiny_shakes_at_any_dpi_and_long_straight_swipes() {
    let cfg = Preset::default();
    for scale in [1., 1.5, 3.] {
        for path in [
            (|t: f32| Point(40. * (TAU * 32. * t).sin(), 0.)) as fn(f32) -> Point,
            |t| Point(9500. * t, 0.),
        ] {
            let (motion, energy) = simulate(scale, path, &cfg);
            assert!(energy.iter().all(|e| *e == 0.));
            assert_eq!(charge(&motion, 1., &cfg), 0.);
        }
    }
}

#[test]
fn wide_reversals_and_circles_build_sustain_and_release() {
    let mut cfg = Preset::default();
    cfg.trail.enabled = false;
    for path in [
        (|t: f32| Point(750. * (TAU * 4. * t).sin(), 0.)) as fn(f32) -> Point,
        |t| Point((TAU * 4. * t).cos(), (TAU * 4. * t).sin()) * 440.,
    ] {
        let (m, e) = simulate(1.5, path, &cfg);
        assert!(e.contains(&0.) && e.iter().any(|e| (0.1..0.9).contains(e)));
        assert!(e.windows(2).all(|w| (w[0] - w[1]).abs() < 0.15));
        assert!(e[250..].iter().all(|e| (0.9..=1.).contains(e)));
        assert!((0.42..0.56).contains(&m.energy(1.2, &cfg)));
        assert_eq!(m.energy(1.401, &cfg), 0.);
        let mut v = vec![];
        stroke(&m, 1., &cfg, &mut v);
        assert!(m.energy(1., &cfg) > 0.9 && v[0].radius > cfg.trail.half_width * 2.);
    }
}

#[test]
fn meter_forgets_old_extremes_even_when_input_stops() {
    let mut m = Motion::default();
    let cfg = Preset::default();
    // 1kHzで判定窓を何度も通過し、先頭と末尾の区間が途中で切れる状態を作る。
    for i in 0..=2000 {
        let x = if i == 1700 { 2800. } else { i as f32 };
        m.push(Point(x, 0.), i as f64 / 1000., 1., &cfg);
    }
    // 低速でシェイクが発動しなくても、メーターには全区間の値が必要。
    let before = m.meter(2.1495, &cfg);
    assert!(!before.locating);
    assert_eq!(before.span, 1099.);
    assert_eq!(before.distance, 1398.);
    let after = m.meter(2.1505, &cfg);
    assert_eq!(after.span, 299.);
    assert_eq!(after.distance, 299.);
    assert_eq!(m.meter(2.451, &cfg).span, 0.);
    m.push(Point(3000., 0.), 2.5, 1., &cfg);
    assert_eq!(m.meter(2.5, &cfg).distance, 0.);
}

#[test]
fn sensitivity_changes_distance_gate() {
    let levels = [6000., 2800., 1000.].map(|threshold| {
        let mut cfg = Preset::default();
        cfg.shake.threshold = threshold;
        let (m, e) = simulate(
            1.,
            |t| Point((TAU * 2.5 * t).cos(), (TAU * 2.5 * t).sin()) * 440.,
            &cfg,
        );
        let meter = m.meter(1., &cfg);
        assert!((3080.0..3120.).contains(&meter.distance));
        assert!((879.0..881.).contains(&meter.span));
        assert_eq!(m.meter(1.5, &cfg).distance, 0.);
        e[500]
    });
    assert!(levels[0] == 0. && levels[1] > 0. && levels[2] > levels[1]);
}

#[test]
fn display_schedule_does_not_change_the_band() {
    let cfg = Preset::default();
    let mut a = Motion::default();
    let mut b = Motion::default();
    let mut left = vec![];
    let mut right = vec![];
    for i in 0..=500 {
        let t = i as f64 * 0.002;
        let angle = t as f32 * TAU * 2.;
        let p = Point(angle.cos() * 370., angle.sin() * 280.);
        a.push(p, t, 1., &cfg);
        b.push(p, t, 1., &cfg);
        stroke(&a, t + 0.0017, &cfg, &mut left);
        if i % 7 == 0 {
            stroke(&a, t, &cfg, &mut left);
            stroke(&b, t, &cfg, &mut right);
            assert_eq!(left, right);
        }
    }
}

#[test]
fn steady_swipe_moves_continuously_between_ticks_and_then_retracts() {
    let cfg = Preset::default();
    let mut m = Motion::default();
    let mut v = vec![];
    let mut previous = None;
    for frame in 0..=100 {
        let t = frame as f64 / 160.;
        m.push(Point(4000. * t as f32, 3.), t, 1., &cfg);
        if frame < 70 {
            continue;
        }
        stroke(&m, t, &cfg, &mut v);
        if let Some(x) = previous {
            let dx: f32 = v[32].pos.0 - x;
            assert!((dx - 25.).abs() < 0.02, "移動量 {dx}");
        }
        previous = Some(v[32].pos.0);
    }
    let mut prev = f32::INFINITY;
    for i in 0..=40 {
        stroke(&m, 0.625 + i as f64 / 160., &cfg, &mut v);
        let length = v.last().map_or(0., |k| (m.center - k.pos).len());
        assert!(length <= prev + 0.01);
        if i == 20 {
            assert!((180.0..480.0).contains(&length));
        }
        prev = length;
    }
    assert!(v.is_empty());
}

#[test]
fn band_carries_through_a_turn_without_dragging_the_tip() {
    let cfg = Preset::default();
    let mut m = Motion::default();
    let mut v = vec![];
    for i in 0..=300 {
        let p = Point(i.min(200) as f32 * 2., (i - 200).max(0) as f32 * 2.);
        m.push(p, i as f64 * 0.001, 1., &cfg);
    }
    stroke(&m, 0.3, &cfg, &mut v);
    assert_eq!(v[0].pos, Point(400., 200.));
    assert!(v.iter().any(|k| k.pos.0 < 390. && k.pos.1 > 10.));
    assert!(
        v.windows(2)
            .all(|w| w[0].pos.0 >= w[1].pos.0 && w[0].pos.1 >= w[1].pos.1)
    );
}

#[test]
fn light_builds_before_focus_but_small_or_straight_motion_stays_quiet() {
    let cfg = Preset::default();
    let mut m = Motion::default();
    let mut built = false;
    let mut focused = false;
    for i in 0..=500 {
        let t = i as f64 * 0.002;
        m.push(Point(510. * (t as f32 * TAU * 4.).sin(), 0.), t, 1., &cfg);
        let strength = charge(&m, t, &cfg);
        if m.meter(t, &cfg).distance < cfg.shake.threshold {
            assert_eq!(m.energy(t, &cfg), 0.);
            built |= strength > 0.08;
        }
        focused |= m.energy(t, &cfg) > 0.7;
    }
    assert!(built && focused);
    assert_eq!(charge(&m, 1.41, &cfg), 0.);
}

#[test]
fn last_input_can_start_focus_when_trail_is_paused() {
    let mut cfg = Preset::default();
    cfg.trail.enabled = false;
    let mut m = Motion::default();
    for (i, x) in [0., 750., 0., 750.].into_iter().enumerate() {
        m.push(Point(x, 0.), i as f64 * 0.05, 1., &cfg);
    }
    assert!(!m.locating(0.15, &cfg));
    assert_eq!(charge(&m, 0.15, &cfg), 0.);
    m.push(Point(0., 0.), 0.20, 1., &cfg);
    assert!(m.locating(0.20, &cfg));
    let onset = m.energy(0.216, &cfg);
    assert!(onset > 0. && onset < 0.10);
    assert!(m.energy(0.29, &cfg) > 0.25);
    assert!(!m.locating(0.61, &cfg));
}

#[test]
fn one_pixel_after_a_pause_does_not_relight_the_tail_or_jump_in_scale() {
    let cfg = Preset::default();
    let mut m = Motion::default();
    let mut v = vec![];
    for i in 0..=500 {
        m.push(Point(i as f32 * 4., 0.), i as f64 * 0.001, 1., &cfg);
    }
    let before = stroke(&m, 0.66, &cfg, &mut v);
    assert!(before > 0.1 && before < 0.5);
    m.push(Point(2001., 0.), 0.66, 1.5, &cfg);
    let after = stroke(&m, 0.66, &cfg, &mut v);
    assert!((after - before).abs() < 0.03);
    assert_eq!(m.display_scale(0.66), 1.);
    assert!((1.0..1.5).contains(&m.display_scale(0.70)));
    assert!(m.display_scale(0.90) > 1.49);
}

#[test]
fn span_and_threshold_are_independent() {
    let mut cfg = Preset::default();
    let shake = |t: f32| Point(115. * (TAU * 22. * t).sin(), 0.);
    assert_eq!(simulate(1., shake, &cfg).1[500], 0.);
    cfg.shake.min_span = 150.;
    assert!(simulate(1., shake, &cfg).1[500] > 0.9);
}

#[test]
fn wide_shakes_can_be_tuned_up_to_three_thousand_pixels() {
    let mut cfg = Preset::default();
    cfg.shake.threshold = 5000.;
    for width in [1500., 3000.] {
        cfg.shake.min_span = width;
        for (offset, expected) in [(-50., false), (50., true)] {
            let shake = |t: f32| Point((width + offset) * 0.5 * (TAU * 5. * t).sin(), 0.);
            let (m, _) = simulate(1., shake, &cfg);
            assert!(m.meter(1., &cfg).distance > cfg.shake.threshold);
            assert_eq!(m.locating(1., &cfg), expected);
        }
    }
}
