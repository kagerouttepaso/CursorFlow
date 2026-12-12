use super::*;
use std::{
    f32::consts::TAU,
    time::{Duration, Instant},
};

fn query(gpu: &Pipeline, kind: D3D11_QUERY) -> Result<ID3D11Query> {
    let mut q = None;
    unsafe {
        gpu.device.CreateQuery(
            &D3D11_QUERY_DESC {
                Query: kind,
                MiscFlags: 0,
            },
            Some(&mut q),
        )?;
    }
    Ok(q.unwrap())
}

// T はクエリの戻り値と同じ型に限る。windows の GetData は S_FALSE も Ok に変換する。
unsafe fn read<T: Default>(ctx: &ID3D11DeviceContext, q: &ID3D11Query) -> Result<T> {
    let mut data = T::default();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let hr = unsafe {
            (ctx.vtable().GetData)(
                ctx.as_raw(),
                q.as_raw(),
                ptr::from_mut(&mut data).cast(),
                size_of::<T>() as u32,
                D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
            )
        };
        if hr != S_FALSE {
            hr.ok()?;
            return Ok(data);
        }
        assert!(Instant::now() < deadline, "GPU 時刻の取得がタイムアウト");
        std::thread::yield_now();
    }
}

// cargo test --release gpu_draw_time -- --ignored --nocapture
// 同一フレームを繰り返し、描画命令の前後を GPU 時計で測る。入力・合成・Present 待ちは含まない。
#[test]
#[ignore = "実機での描画時間の比較用"]
fn gpu_draw_time() -> Result<()> {
    const WIDTH: u32 = 3440;
    const HEIGHT: u32 = 1440;
    const N: usize = 40;
    let gpu = Pipeline::new()?;
    let full = RECT {
        right: WIDTH as i32,
        bottom: HEIGHT as i32,
        ..Default::default()
    };
    let desc = D3D11_TEXTURE2D_DESC {
        Width: WIDTH,
        Height: HEIGHT,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        ..Default::default()
    };
    let mut target = None;
    let mut view = None;
    unsafe {
        let dxgi: IDXGIDevice = gpu.device.cast()?;
        let adapter = dxgi.GetAdapter()?.GetDesc()?;
        eprintln!(
            "{} {WIDTH}×{HEIGHT}",
            String::from_utf16_lossy(&adapter.Description).trim_end_matches('\0')
        );
        gpu.device.CreateTexture2D(&desc, None, Some(&mut target))?;
        gpu.device
            .CreateRenderTargetView(&target.unwrap(), None, Some(&mut view))?;
    }
    let view = view.unwrap();
    let ctx = &gpu.context;
    let freq = query(&gpu, D3D11_QUERY_TIMESTAMP_DISJOINT)?;
    let stamps = (0..=N)
        .map(|_| query(&gpu, D3D11_QUERY_TIMESTAMP))
        .collect::<Result<Vec<_>>>()?;
    let measure = |name: &str, draw: &dyn Fn()| -> Result<()> {
        for _ in 0..8 {
            draw();
        }
        unsafe {
            ctx.Begin(&freq);
            ctx.End(&stamps[0]);
            for stamp in &stamps[1..] {
                draw();
                ctx.End(stamp);
            }
            ctx.End(&freq);
            ctx.Flush();
            let clock: D3D11_QUERY_DATA_TIMESTAMP_DISJOINT = read(ctx, &freq)?;
            assert!(
                !clock.Disjoint.as_bool() && clock.Frequency > 0,
                "GPU 時計の不連続"
            );
            let ticks = stamps
                .iter()
                .map(|q| read::<u64>(ctx, q))
                .collect::<Result<Vec<_>>>()?;
            let mut times: Vec<_> = ticks
                .windows(2)
                .map(|w| (w[1] - w[0]) as f64 * 1000. / clock.Frequency as f64)
                .collect();
            times.sort_unstable_by(f64::total_cmp);
            eprintln!(
                "{name} n={N} 中央値 {:.4} ms p95 {:.4} ms",
                (times[N / 2 - 1] + times[N / 2]) * 0.5,
                times[N * 95 / 100 - 1]
            );
        }
        Ok(())
    };
    measure("空計測", &|| {})?;
    for (name, count, energy, path) in [
        (
            "通常",
            MAX_SEGMENTS,
            0.,
            (|u| Point(240. * u, 96. * u)) as fn(f32) -> Point,
        ),
        ("大円", MAX_SEGMENTS, 0., |u| {
            Point((u * TAU).cos(), (u * TAU).sin()) * 560.
        }),
        ("斜め移動", MAX_SEGMENTS, 0., |u| {
            Point((u - 0.5) * 2860., (u - 0.5) * 1300.)
        }),
        ("シェイク", MAX_SEGMENTS, 1., |u| {
            Point(850. * (u * TAU).sin(), 160. * (u * TAU).cos())
        }),
    ] {
        let knots: Vec<_> = (0..=count)
            .map(|i| {
                let u = i as f32 / count as f32;
                Knot {
                    pos: Point(1720., 720.) + path(u),
                    u,
                    radius: 10.5 * (1. + 1.55 * energy) * (1. - 0.98 * u * u * (3. - 2. * u)),
                }
            })
            .collect();
        let mut c = Constants::new(&knots);
        let r = c.extent().unwrap();
        let clip = if energy > 0. { full } else { r };
        c.quad = [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32];
        c.frame[0] = [0., 0., 1. / WIDTH as f32, 1. / HEIGHT as f32];
        c.frame[1] = [knots[0].pos.0, knots[0].pos.1, 1., energy];
        c.frame[2] = [0.31, 0., energy, 1.];
        c.frame[3] = [0.12, 0.91, 1., 1.];
        c.frame[4] = [0.015, 0.36, 0.96, count as f32];
        let title = format!(
            "{name} {count}区間 描画範囲 {}×{}",
            clip.right - clip.left,
            clip.bottom - clip.top
        );
        measure(&title, &|| gpu.draw(&view, full, clip, &c, &[]).unwrap())?;
        if name == "大円" {
            for kind in crate::config::Kind::ALL
                .into_iter()
                .skip(1)
                .filter(|k| *k != crate::config::Kind::Comet)
            {
                c.frame[2][1] = kind as usize as f32;
                measure(kind.name(), &|| {
                    gpu.draw(&view, full, clip, &c, &[]).unwrap()
                })?;
            }
        }
        if name == "大円" || energy > 0. {
            let mut cfg = Preset::default();
            cfg.select(crate::config::Kind::Comet);
            cfg.trail.lifetime = 0.3;
            let mut comet = crate::effects::comet::Comet::default();
            let mut motion = Motion::default();
            for i in 0..=800 {
                let t = i as f64 * 0.001;
                let p =
                    Point(1720., 720.) + path((t as f32 - 0.8) * if energy > 0. { 4. } else { 2. });
                motion.push(p, t, 1., &cfg);
                comet.push(p, t, 1., energy, &cfg);
            }
            let mut knots = vec![];
            let mut sample = motion.frame(0.8, &cfg);
            sample.focus = energy;
            let effect = cfg.compose(&sample, &mut knots);
            let mut scene = Constants::scene(&effect, &knots);
            let sparks = comet.sample(0.8);
            let r = scene.extent().unwrap();
            scene.frame[0] = c.frame[0];
            scene.quad = [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32];
            let region = if energy > 0. {
                full
            } else {
                union(r, particles::bounds(sparks).unwrap())
            };
            measure(&format!("Comet {name} {}粒", sparks.len()), &|| {
                gpu.draw(&view, full, region, &scene, sparks).unwrap()
            })?;
        }
        if energy > 0. {
            // 右隣のモニターには帯もカーソルもない。
            c.frame[0][0] = WIDTH as f32;
            c.quad = [0.; 4];
            measure("副画面の全面暗転のみ", &|| {
                gpu.draw(&view, full, full, &c, &[]).unwrap()
            })?;
        }
    }
    Ok(())
}
