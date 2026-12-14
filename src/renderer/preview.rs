use super::*;
use crate::{
    config::{Kind, Preset},
    limits::LINKS,
    motion::MotionFrame,
};

impl Renderer {
    // 設定を開いたときと色を変えたときだけ、実際の描画と同じシェーダーで見本を作る。
    pub fn previews(&self, cfg: &Preset) -> Result<Vec<Vec<u8>>> {
        previews(&self.pipeline, cfg)
    }
}

pub(super) fn previews(gpu: &Pipeline, cfg: &Preset) -> Result<Vec<Vec<u8>>> {
    let mut sample = cfg.clone();
    let mut knots = Vec::with_capacity(MAX_SEGMENTS + 1);
    Kind::ALL
        .into_iter()
        .map(|kind| {
            sample.select(kind);
            sample.trail.enabled = true;
            sample.trail.half_width = 11.;
            // 各見本は同じ動き。幕の高さや飛沫の広がりに合わせて余白を取る。
            let (scale, y, amplitude) = match kind {
                Kind::Silk => (1.55, 59., 22.),
                Kind::Aurora => (1.0, 81., 18.),
                Kind::Ink => (1.15, 60., 19.),
                Kind::Wake => (1.1, 60., 17.),
                Kind::Mercury => (1.0, 60., 23.),
                Kind::Arc => (1.05, 60., 18.),
                _ => (2., 59., 26.),
            };
            let path = |u: f32| Point(232. - 248. * u, y + amplitude * (u * 7.2 - 0.48).sin());
            let motion = MotionFrame {
                discharge: crate::effects::arc::Field::default(),
                time: 0.,
                center: path(0.),
                scale,
                light: 1.,
                build: 0.,
                focus: 0.,
                locating: false,
                controls: Some(std::array::from_fn(|i| path((i + 1) as f32 / LINKS as f32))),
            };
            if matches!(
                kind,
                Kind::Aurora | Kind::Ink | Kind::Wake | Kind::Mercury | Kind::Arc
            ) {
                sample.trail.lifetime = 0.245;
            }
            let frame = sample.compose(&motion, &mut knots);
            let mut c = Constants::scene(&frame, &knots);
            c.frame[0] = [0., 0., 1. / 256., 1. / 120.];
            c.quad = [0., 0., 256., 120.];
            let mut marks = crate::effects::marks::Marks::default();
            if matches!(kind, Kind::Comet | Kind::Ink) {
                for i in 0..=160 {
                    let u = 1. - i as f32 / 160.;
                    marks.push(path(u), i as f64 * 0.001, motion.scale, 0., &sample);
                }
            }
            let mut image = readback(gpu, &c, 256, 120, marks.sample(kind, 0.16))?;
            for pixel in image.as_chunks_mut::<4>().0 {
                let transparent = 255 - pixel[3] as u16;
                for (channel, bg) in pixel.iter_mut().zip([38u16, 25, 16]) {
                    *channel = channel.saturating_add(((bg * transparent + 127) / 255) as u8);
                }
                pixel[3] = 255;
            }
            Ok(image)
        })
        .collect()
}

pub(super) fn readback(
    gpu: &Pipeline,
    c: &Constants,
    width: u32,
    height: u32,
    sparks: &[Spark],
) -> Result<Vec<u8>> {
    let full = RECT {
        right: width as i32,
        bottom: height as i32,
        ..Default::default()
    };
    unsafe {
        let mut desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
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
        gpu.device.CreateTexture2D(&desc, None, Some(&mut target))?;
        let target = target.unwrap();
        let mut view = None;
        gpu.device
            .CreateRenderTargetView(&target, None, Some(&mut view))?;
        gpu.draw(&view.unwrap(), full, full, c, sparks)?;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        gpu.device
            .CreateTexture2D(&desc, None, Some(&mut staging))?;
        let staging = staging.unwrap();
        gpu.context.CopyResource(&staging, &target);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        gpu.context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let mut bgra = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height as usize {
            let row = map.pData.cast::<u8>().add(y * map.RowPitch as usize);
            bgra.extend_from_slice(std::slice::from_raw_parts(row, width as usize * 4));
        }
        gpu.context.Unmap(&staging, 0);
        Ok(bgra)
    }
}
