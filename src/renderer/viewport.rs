use super::*;

// いつも使う範囲を最初から確保し、軌跡や粒が収まらないときだけ等倍の全画面に広げる。
// 同じ画面で大振りを繰り返しても、動いている間はバッファを作り直さない。
pub(super) fn compact(full: RECT) -> RECT {
    let (long, short) = (1280, 768);
    let (x, y) = if full.right >= full.bottom {
        (long, short)
    } else {
        (short, long)
    };
    RECT {
        right: full.right.min(x),
        bottom: full.bottom.min(y),
        ..Default::default()
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Placement {
    #[default]
    Origin,
    Offset(i32, i32),
    // 単色の暗転だけが見える画面。帯や粒の拡大・縮小は行わない。
    Shade,
}
impl Placement {
    pub(super) fn choose(
        self,
        full: RECT,
        size: RECT,
        area: RECT,
        shade_only: bool,
        particles: bool,
    ) -> Option<Self> {
        if size == full {
            return Some(Self::Origin);
        }
        if shade_only {
            return Some(Self::Shade);
        }
        // 粒子のテクスチャ座標は GPU が補間する。原点をずらすと丸めが変わり、
        // 輝点の画素値に差が出るため、粒がある画面だけは原点を固定する。
        if particles {
            return (area.right <= size.right && area.bottom <= size.bottom)
                .then_some(Self::Origin);
        }
        if area.right - area.left > size.right || area.bottom - area.top > size.bottom {
            return None;
        }
        let (x, y) = self.offset();
        let place = |at: i32, lo: i32, hi: i32, span: i32, end: i32| {
            if at <= lo && hi <= at + span {
                at
            } else {
                ((lo + hi - span) / 2).clamp(0, end - span)
            }
        };
        Some(Self::Offset(
            place(x, area.left, area.right, size.right, full.right),
            place(y, area.top, area.bottom, size.bottom, full.bottom),
        ))
    }

    pub(super) fn offset(self) -> (i32, i32) {
        match self {
            Self::Offset(x, y) => (x, y),
            _ => (0, 0),
        }
    }

    pub(super) fn local(self, area: RECT, size: RECT) -> RECT {
        if self == Self::Shade {
            return size;
        }
        let (x, y) = self.offset();
        RECT {
            left: area.left - x,
            top: area.top - y,
            right: area.right - x,
            bottom: area.bottom - y,
        }
    }
}

impl Screen {
    pub(super) fn resize(&mut self, gpu: &Pipeline, size: RECT) -> Result<()> {
        unsafe {
            gpu.context.OMSetRenderTargets(None, None);
            self.view.take();
            self.swap.ResizeBuffers(
                0,
                size.right as u32,
                size.bottom as u32,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
            )?;
            let texture: ID3D11Texture2D = self.swap.GetBuffer(0)?;
            gpu.device
                .CreateRenderTargetView(&texture, None, Some(&mut self.view))?;
            self.size = size;
            self.initialized = false;
        }
        Ok(())
    }

    pub(super) fn place(
        &mut self,
        gpu: &Pipeline,
        area: RECT,
        shade_only: bool,
        particles: bool,
    ) -> Result<()> {
        let full = self.full();
        let next = match self
            .placement
            .choose(full, self.size, area, shade_only, particles)
        {
            Some(next) => next,
            None => {
                self.resize(gpu, full)?;
                Placement::Origin
            }
        };
        if self.placement != next || !self.initialized {
            let (x, y) = next.offset();
            let matrix = DXGI_MATRIX_3X2_F {
                _11: if next == Placement::Shade {
                    full.right as f32 / self.size.right as f32
                } else {
                    1.
                },
                _22: if next == Placement::Shade {
                    full.bottom as f32 / self.size.bottom as f32
                } else {
                    1.
                },
                _31: x as f32,
                _32: y as f32,
                ..Default::default()
            };
            // DXGI が次の Present と同時に位置を変更するので、先に古い絵だけが動くことはない。
            unsafe {
                self.swap.SetMatrixTransform(&matrix)?;
            }
            self.placement = next;
        }
        Ok(())
    }
}
