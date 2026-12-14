use super::*;
use crate::limits::MAX_SPARKS;

pub(super) struct SparkPass {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    buffer: ID3D11Buffer,
}

impl SparkPass {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        let (mut vs, mut ps, mut buffer) = (None, None, None);
        unsafe {
            device.CreateVertexShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/sparkVS")),
                None,
                Some(&mut vs),
            )?;
            device.CreatePixelShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/sparkPS")),
                None,
                Some(&mut ps),
            )?;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<[Spark; MAX_SPARKS]>() as u32,
                    Usage: D3D11_USAGE_DYNAMIC,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut buffer),
            )?;
        }
        Ok(Self {
            vs: vs.unwrap(),
            ps: ps.unwrap(),
            buffer: buffer.unwrap(),
        })
    }

    pub(super) fn draw(&self, ctx: &ID3D11DeviceContext, sparks: &[Spark]) -> Result<()> {
        // 生きている粒だけを転送し、全粒を1回の描画命令で出す。
        assert!(sparks.len() <= MAX_SPARKS);
        unsafe {
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&self.buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut map))?;
            ptr::copy_nonoverlapping(sparks.as_ptr(), map.pData.cast::<Spark>(), sparks.len());
            ctx.Unmap(&self.buffer, 0);
            ctx.VSSetConstantBuffers(1, Some(&[Some(self.buffer.clone())]));
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.DrawInstanced(6, sparks.len() as u32, 0, 0);
        }
        Ok(())
    }
}

// 発生時の大きさは残し、すでに飛んでいる粒も帯と一緒に拡大・縮小する。
pub(super) fn shake_scale(frame: &EffectFrame) -> f32 {
    use crate::config::Kind;
    let gain = match frame.kind {
        Kind::Ink => 1.,
        // Comet は振る強さで放出時の半径も増える。
        Kind::Comet => 0.68,
        _ => return 1.,
    };
    let width = (1. + frame.style.boost_width * frame.charge) * (1. + 0.35 * frame.energy);
    1. + (width - 1.) * gain
}

#[cfg(test)]
pub(super) fn bounds(sparks: &[Spark]) -> Option<RECT> {
    scaled_bounds(sparks, 1.)
}

pub(super) fn scaled_bounds(sparks: &[Spark], scale: f32) -> Option<RECT> {
    sparks
        .iter()
        .map(|s| {
            let r = s.extent() * scale;
            RECT {
                left: (s.pos.0 - r).floor() as i32,
                top: (s.pos.1 - r).floor() as i32,
                right: (s.pos.0 + r).ceil() as i32,
                bottom: (s.pos.1 + r).ceil() as i32,
            }
        })
        .reduce(union)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::{Kind, Preset},
        effects::marks::Marks,
        motion::Motion,
    };

    #[test]
    fn live_particles_follow_the_shake_and_stay_inside_the_dirty_rect() -> Result<()> {
        let gpu = Pipeline::new()?;
        for kind in [Kind::Comet, Kind::Ink] {
            let mut cfg = Preset::default();
            cfg.select(kind);
            let mut marks = Marks::default();
            for i in 0..=120 {
                let x = 48. + (100 - (100_i32 - i).abs()) as f32 * 2.;
                marks.push(Point(x, 128.), i as f64 * 0.001, 1., 0., &cfg);
            }
            // 同じ瞬間の飛沫だけを描き、シェイク開始前からある粒の拡大と復帰を確かめる。
            let sparks = marks.sample(kind, 0.135);
            assert!(!sparks.is_empty());
            let mut motion = Motion::default().frame(0.135, &cfg);
            let mut areas = vec![];
            for force in [0., 0.5, 1., 0.] {
                motion.focus = force;
                let frame = cfg.compose(&motion, &mut vec![]);
                let mut c = Constants::scene(&frame, &[]);
                c.frame[0] = [0., 0., 1. / 480., 1. / 256.];
                c.frame[2][0] = 0.;
                let rect = scaled_bounds(sparks, c.particle_scale).unwrap();
                let data = preview::readback(&gpu, &c, 480, 256, sparks)?;
                let mut area = 0;
                for (i, pixel) in data.as_chunks::<4>().0.iter().enumerate() {
                    if pixel[3] == 0 {
                        continue;
                    }
                    let (x, y) = ((i % 480) as i32, (i / 480) as i32);
                    assert!(
                        (rect.left..rect.right).contains(&x)
                            && (rect.top..rect.bottom).contains(&y)
                    );
                    if pixel[3] > 32 {
                        area += 1;
                    }
                }
                areas.push(area);
            }
            assert!(
                areas[0] > 0 && areas[0] < areas[1] && areas[1] < areas[2],
                "{kind:?} {areas:?}"
            );
            assert_eq!(areas[0], areas[3]);
        }
        Ok(())
    }
}
