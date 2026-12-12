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

pub(super) fn bounds(sparks: &[Spark]) -> Option<RECT> {
    sparks
        .iter()
        .map(|s| {
            let r = s.extent();
            RECT {
                left: (s.pos.0 - r).floor() as i32,
                top: (s.pos.1 - r).floor() as i32,
                right: (s.pos.0 + r).ceil() as i32,
                bottom: (s.pos.1 + r).ceil() as i32,
            }
        })
        .reduce(union)
}
