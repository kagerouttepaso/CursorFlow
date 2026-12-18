mod particles;
mod preview;
mod viewport;
use crate::{
    effects::{EffectFrame, Knot, comet::Spark},
    limits::{GROUP_SIZE, MAX_SEGMENTS},
    motion::Point,
};
use std::{
    mem::{size_of, size_of_val},
    ptr,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            DirectComposition::*,
            Dxgi::{Common::*, *},
            Gdi::*,
        },
        System::Threading::WaitForSingleObject,
        UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
    },
    core::{Error, Interface, Result, w},
};

const CLASS: windows::core::PCWSTR = w!("CursorFlow.Ribbon");
const NON_RUDE: windows::core::PCWSTR = w!("NonRudeHWND");
pub const CHECK_DEVICE: u32 = WM_APP + 2;

unsafe extern "system" fn overlay(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => LRESULT(1),
            WM_CLOSE => LRESULT(0),
            WM_NCDESTROY => {
                let _ = RemovePropW(hwnd, NON_RUDE);
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_PAINT | WM_DPICHANGED => {
                if msg == WM_PAINT {
                    let mut ps = PAINTSTRUCT::default();
                    let _ = BeginPaint(hwnd, &mut ps);
                    let _ = EndPaint(hwnd, &ps);
                }
                // コールバックから描画中の Rust の状態に再入しない。
                if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
                    let event = if msg == WM_PAINT {
                        CHECK_DEVICE
                    } else {
                        WM_DISPLAYCHANGE
                    };
                    let _ = PostMessageW(Some(owner), event, WPARAM(0), LPARAM(0));
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

pub fn register(instance: HINSTANCE) -> Result<()> {
    let class = WNDCLASSW {
        hInstance: instance,
        lpszClassName: CLASS,
        lpfnWndProc: Some(overlay),
        ..Default::default()
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        return Err(Error::from_thread());
    }
    Ok(())
}

#[derive(Default)]
struct SurfaceWindow(HWND);
impl Drop for SurfaceWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

struct Screen {
    bounds: RECT,
    size: RECT,
    placement: viewport::Placement,
    scale: f32,
    previous: Option<RECT>,
    initialized: bool,
    pending: bool,
    paused: bool,
    ready: bool,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    view: Option<ID3D11RenderTargetView>,
    swap: IDXGISwapChain2,
    wait: HANDLE,
    window: SurfaceWindow,
}

impl Drop for Screen {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.wait);
        }
    }
}

impl Screen {
    fn new(
        instance: HINSTANCE,
        owner: HWND,
        rect: RECT,
        device: &ID3D11Device,
        factory: &IDXGIFactory2,
        comp: &IDCompositionDevice,
    ) -> Result<Self> {
        unsafe {
            let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
            let window = SurfaceWindow(CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_LAYERED,
                CLASS,
                w!(""),
                WS_POPUP,
                rect.left,
                rect.top,
                width,
                height,
                Some(owner),
                None,
                Some(instance),
                None,
            )?);
            // 画面と同じ大きさでも、軌跡の表示でシェルが全画面モードに
            // 入らないよう、最初の表示より前にモニターごとに指定する。
            SetPropW(
                window.0,
                NON_RUDE,
                Some(HANDLE(ptr::without_provenance_mut(1))),
            )?;
            SetLayeredWindowAttributes(window.0, COLORREF(0), 255, LWA_ALPHA)?;
            let scale = GetDpiForWindow(window.0) as f32 / 96.;
            let size = viewport::compact(RECT {
                right: width,
                bottom: height,
                ..Default::default()
            });
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: size.right as u32,
                Height: size.bottom as u32,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
                ..Default::default()
            };
            let swap: IDXGISwapChain2 = factory
                .CreateSwapChainForComposition(device, &desc, None)?
                .cast()?;
            swap.SetMaximumFrameLatency(1)?;
            let texture: ID3D11Texture2D = swap.GetBuffer(0)?;
            let mut view = None;
            device.CreateRenderTargetView(&texture, None, Some(&mut view))?;
            let target = comp.CreateTargetForHwnd(window.0, true)?;
            let visual = comp.CreateVisual()?;
            visual.SetBitmapInterpolationMode(
                DCOMPOSITION_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
            )?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            let wait = swap.GetFrameLatencyWaitableObject();
            if wait.is_invalid() {
                return Err(E_FAIL.into());
            }
            Ok(Self {
                bounds: rect,
                placement: Default::default(),
                size,
                scale,
                previous: None,
                initialized: false,
                pending: false,
                paused: false,
                ready: false,
                _target: target,
                _visual: visual,
                view,
                swap,
                wait,
                window,
            })
        }
    }
    fn full(&self) -> RECT {
        RECT {
            left: 0,
            top: 0,
            right: self.bounds.right - self.bounds.left,
            bottom: self.bounds.bottom - self.bounds.top,
        }
    }
    fn clip(&self, r: RECT) -> Option<RECT> {
        let b = self.bounds;
        let local = RECT {
            left: r.left.max(b.left) - b.left,
            top: r.top.max(b.top) - b.top,
            right: r.right.min(b.right) - b.left,
            bottom: r.bottom.min(b.bottom) - b.top,
        };
        (local.left < local.right && local.top < local.bottom).then_some(local)
    }
    fn present(&mut self, mut dirty: RECT, next: Option<RECT>) -> Result<()> {
        unsafe {
            let params = DXGI_PRESENT_PARAMETERS {
                DirtyRectsCount: 1,
                pDirtyRects: &mut dirty,
                ..Default::default()
            };
            let hr = self.swap.Present1(1, DXGI_PRESENT_DO_NOT_WAIT, &params);
            if hr == DXGI_ERROR_WAS_STILL_DRAWING {
                self.initialized = false;
                self.pending = true;
                return Ok(());
            }
            hr.ok()?;
            if next.is_some() != self.previous.is_some() {
                let flag = if next.is_some() {
                    SWP_SHOWWINDOW
                } else {
                    SWP_HIDEWINDOW
                };
                SetWindowPos(
                    self.window.0,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    flag | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                )?;
            }
            self.initialized = true;
            self.previous = next;
            self.pending = next.is_some();
            Ok(())
        }
    }
}

fn union(a: RECT, b: RECT) -> RECT {
    RECT {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

#[repr(C)]
struct Constants {
    frame: [[f32; 4]; 5],
    hot: [f32; 3],
    particle_scale: f32,
    quad: [f32; 4],
    knots: [Knot; MAX_SEGMENTS + 1],
    bounds: [[f32; 4]; MAX_SEGMENTS / GROUP_SIZE],
    curtain: [f32; 4],
    pointer: [f32; 4],
    shadow_reduction: f32,
    padding: [f32; 3],
}

impl Constants {
    fn new(knots: &[Knot]) -> Self {
        let mut c = Self {
            frame: [[0.; 4]; 5],
            hot: [0.82, 1., 1.],
            particle_scale: 1.,
            quad: [0.; 4],
            knots: [Knot::default(); MAX_SEGMENTS + 1],
            bounds: [[0.; 4]; MAX_SEGMENTS / GROUP_SIZE],
            curtain: [0.; 4],
            pointer: [0.; 4],
            shadow_reduction: 0.,
            padding: [0.; 3],
        };
        c.knots[..knots.len()].copy_from_slice(knots);
        c.frame[4][3] = knots.len().saturating_sub(1) as f32;
        for (i, group) in knots.windows(2).step_by(GROUP_SIZE).enumerate() {
            let start = i * GROUP_SIZE;
            let mut min = group[0].pos;
            let mut max = min;
            // 筆圧や折り返して描く糸では途中の節が最も太くなる。
            let mut r = group[0].radius + 1.;
            for k in &knots[start + 1..=(start + GROUP_SIZE).min(knots.len() - 1)] {
                r = r.max(k.radius + 1.);
                min = Point(min.0.min(k.pos.0), min.1.min(k.pos.1));
                max = Point(max.0.max(k.pos.0), max.1.max(k.pos.1));
            }
            c.bounds[i] = [min.0 - r, min.1 - r, max.0 + r, max.1 + r];
        }
        c
    }
    fn scene(frame: &EffectFrame, knots: &[Knot]) -> Self {
        let mut c = Self::new(knots);
        let style = frame.style;
        c.hot = style.hot;
        c.shadow_reduction = style.shadow_reduction;
        c.particle_scale = particles::shake_scale(frame);
        c.frame[1] = [0., 0., frame.scale, frame.energy];
        c.frame[2] = [
            frame.dim,
            frame.kind as usize as f32,
            frame.charge,
            frame.detail,
        ];
        c.frame[3] = [style.core[0], style.core[1], style.core[2], frame.opacity];
        c.frame[4][..3].copy_from_slice(&style.edge);
        c.curtain = [frame.curtain_height, frame.duration, frame.phase, 0.];
        if frame.kind == crate::config::Kind::Wake {
            // 低速時は波がカーソルを追い越す。全区間で波頭が消える矩形を
            // 描画前に除外する。波紋としぶきは負の u で、単独でも残す。
            // f32 で各ビットを正確に渡せる範囲に収める。
            const { assert!(MAX_SEGMENTS / GROUP_SIZE <= f32::MANTISSA_DIGITS as usize) }
            let mut skip = 0u32;
            for start in (0..knots.len().saturating_sub(1)).step_by(GROUP_SIZE) {
                if knots[start..].windows(2).take(GROUP_SIZE).all(|pair| {
                    let (a, b) = (pair[0], pair[1]);
                    // シェーダーの境界 (0.82) 付近は GPU で判定する。
                    b.u >= 0. && b.radius - a.radius >= 0.83 * (b.pos - a.pos).len()
                }) {
                    skip |= 1 << (start / GROUP_SIZE);
                }
            }
            c.curtain[3] = skip as f32;
        }
        c.pointer = [
            frame.center.0,
            frame.center.1,
            frame.speeds[0],
            frame.speeds[1],
        ];
        c
    }
    fn extent(&self) -> Option<RECT> {
        self.bounds
            .iter()
            .take((self.frame[4][3] as usize).div_ceil(GROUP_SIZE))
            .map(|b| RECT {
                left: b[0].floor() as i32,
                top: b[1].floor() as i32,
                right: b[2].ceil() as i32,
                bottom: b[3].ceil() as i32,
            })
            .reduce(union)
            .map(|mut area| {
                // 幕は本体の矩形を膨らませず、更新領域だけを上と左右へ広げる。
                let h = self.curtain[0].ceil() as i32;
                area.top -= h;
                area.left -= h;
                area.right += h;
                area
            })
    }
}

struct Pipeline {
    particles: std::cell::OnceCell<particles::SparkPass>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    clear: Option<ID3D11DeviceContext1>,
    ribbon_vs: ID3D11VertexShader,
    curtain_vs: ID3D11VertexShader,
    curtain_ps: ID3D11PixelShader,
    silk_vs: ID3D11VertexShader,
    silk_ps: ID3D11PixelShader,
    ribbon_ps: [ID3D11PixelShader; crate::config::Kind::ALL.len()],
    screen_vs: ID3D11VertexShader,
    screen_ps: ID3D11PixelShader,
    blend: ID3D11BlendState,
    constants: ID3D11Buffer,
}

impl Pipeline {
    fn new() -> Result<Self> {
        unsafe {
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                // 1フレームの描画命令は数個。ドライバーが作業用スレッドへ渡すと、
                // 受け渡しと待ち合わせの起床のほうが、描画そのものより高くつく。
                D3D11_CREATE_DEVICE_BGRA_SUPPORT
                    | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.unwrap();
            let context = context.unwrap();
            let mut features = D3D11_FEATURE_DATA_D3D11_OPTIONS::default();
            let clear = if device
                .CheckFeatureSupport(
                    D3D11_FEATURE_D3D11_OPTIONS,
                    ptr::from_mut(&mut features).cast(),
                    size_of_val(&features) as u32,
                )
                .is_ok()
                && features.ClearView.as_bool()
            {
                context.cast().ok()
            } else {
                None
            };

            let (mut ribbon_vs, mut screen_vs, mut screen_ps) = (None, None, None);
            let vs = include_bytes!(concat!(env!("OUT_DIR"), "/ribbonVS"));
            device.CreateVertexShader(vs, None, Some(&mut ribbon_vs))?;
            let mut curtain_vs = None;
            device.CreateVertexShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/curtainVS")),
                None,
                Some(&mut curtain_vs),
            )?;
            let mut silk_vs = None;
            device.CreateVertexShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/silkVS")),
                None,
                Some(&mut silk_vs),
            )?;
            let pixel = |bytes: &[u8]| -> Result<ID3D11PixelShader> {
                let mut shader = None;
                device.CreatePixelShader(bytes, None, Some(&mut shader))?;
                Ok(shader.unwrap())
            };
            let curtain_ps = pixel(include_bytes!(concat!(env!("OUT_DIR"), "/curtainPS")))?;
            let silk_ps = pixel(include_bytes!(concat!(env!("OUT_DIR"), "/silkPS")))?;
            let ribbon_ps = [
                pixel(include_bytes!(concat!(env!("OUT_DIR"), "/ribbonPS0")))?,
                pixel(include_bytes!(concat!(env!("OUT_DIR"), "/ribbonPS1")))?,
                pixel(include_bytes!(concat!(env!("OUT_DIR"), "/ribbonPS2")))?,
                pixel(include_bytes!(concat!(env!("OUT_DIR"), "/ribbonPS3")))?,
                pixel(include_bytes!(concat!(env!("OUT_DIR"), "/ribbonPS4")))?,
                pixel(include_bytes!(concat!(env!("OUT_DIR"), "/ribbonPS5")))?,
                pixel(include_bytes!(concat!(env!("OUT_DIR"), "/ribbonPS6")))?,
                pixel(include_bytes!(concat!(env!("OUT_DIR"), "/ribbonPS7")))?,
            ];
            device.CreateVertexShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/screenVS")),
                None,
                Some(&mut screen_vs),
            )?;
            device.CreatePixelShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/screenPS")),
                None,
                Some(&mut screen_ps),
            )?;
            let mut blend = None;
            let mut desc = D3D11_BLEND_DESC::default();
            desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            device.CreateBlendState(&desc, Some(&mut blend))?;
            let mut rs = None;
            device.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    DepthClipEnable: true.into(),
                    ScissorEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut rs),
            )?;
            context.RSSetState(rs.as_ref());
            let mut constants = None;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<Constants>() as u32,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut constants),
            )?;
            context.VSSetConstantBuffers(0, Some(&[constants.clone()]));
            context.PSSetConstantBuffers(0, Some(&[constants.clone()]));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            Ok(Self {
                particles: Default::default(),
                device,
                context,
                clear,
                ribbon_vs: ribbon_vs.unwrap(),
                curtain_vs: curtain_vs.unwrap(),
                curtain_ps,
                silk_vs: silk_vs.unwrap(),
                silk_ps,
                ribbon_ps,
                screen_vs: screen_vs.unwrap(),
                screen_ps: screen_ps.unwrap(),
                blend: blend.unwrap(),
                constants: constants.unwrap(),
            })
        }
    }

    fn draw(
        &self,
        view: &ID3D11RenderTargetView,
        full: RECT,
        clip: RECT,
        frame: &Constants,
        sparks: &[Spark],
    ) -> Result<()> {
        unsafe {
            let ctx = &self.context;
            ctx.OMSetRenderTargets(Some(&[Some(view.clone())]), None);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                // 全画面と同じ頂点座標・補間を維持し、描画先だけを整数画素でずらす。
                TopLeftX: -frame.frame[1][0],
                TopLeftY: -frame.frame[1][1],
                Width: full.right as f32,
                Height: full.bottom as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            // シェイクは全画面を一色で暗くする。円やスポットライト用の描画は行わない。
            let background = if clip == full {
                let shade = frame.frame[2][0] * frame.frame[1][3];
                ctx.ClearRenderTargetView(
                    view,
                    &[0.012 * shade, 0.035 * shade, 0.08 * shade, shade],
                );
                None
            } else if let Some(clear) = &self.clear {
                clear.ClearView(view, &[0.; 4], Some(&[clip]));
                None
            } else {
                Some(clip)
            };
            let trail = frame.quad[2] > frame.quad[0];
            if background.is_none() && !trail && sparks.is_empty() {
                return Ok(());
            }
            ctx.UpdateSubresource(&self.constants, 0, None, ptr::from_ref(frame).cast(), 0, 0);
            if let Some(region) = background {
                ctx.RSSetScissorRects(Some(&[region]));
                ctx.OMSetBlendState(None, None, u32::MAX);
                ctx.IASetInputLayout(None);
                ctx.VSSetShader(&self.screen_vs, None);
                ctx.PSSetShader(&self.screen_ps, None);
                ctx.Draw(3, 0);
            }
            if trail || !sparks.is_empty() {
                ctx.RSSetScissorRects(Some(&[clip]));
                ctx.OMSetBlendState(&self.blend, None, u32::MAX);
            }
            // 粒が芯を横切っても暗い斑点を作らないよう、帯を手前に重ねる。
            if !sparks.is_empty() {
                let pass = if let Some(pass) = self.particles.get() {
                    pass
                } else {
                    let pass = particles::SparkPass::new(&self.device)?;
                    self.particles.get_or_init(|| pass)
                };
                pass.draw(ctx, sparks)?;
            }
            if trail {
                if frame.frame[2][1] == crate::config::Kind::Silk as usize as f32
                    && frame.frame[4][3] == MAX_SEGMENTS as f32
                {
                    // なびく3本の曲線を両端と折り目に使い、2枚の面を張る。
                    ctx.VSSetShader(&self.silk_vs, None);
                    ctx.PSSetShader(&self.silk_ps, None);
                    ctx.DrawInstanced(6 * (MAX_SEGMENTS / 3) as u32, 2, 0, 0);
                } else if frame.curtain[0] > 0. {
                    ctx.VSSetShader(&self.curtain_vs, None);
                    ctx.PSSetShader(&self.curtain_ps, None);
                    ctx.DrawInstanced(
                        6 * frame.frame[4][3] as u32,
                        crate::limits::CURTAIN_ROWS as u32,
                        0,
                        0,
                    );
                }
                ctx.VSSetShader(&self.ribbon_vs, None);
                ctx.PSSetShader(&self.ribbon_ps[frame.frame[2][1] as usize], None);
                let groups = (frame.frame[4][3] as usize).div_ceil(GROUP_SIZE);
                ctx.Draw(6 * groups as u32, 0);
            }
        }
        Ok(())
    }
}

pub struct Renderer {
    screens: Vec<Screen>,
    pipeline: Pipeline,
    composition: IDCompositionDevice,
}

impl Renderer {
    pub fn new() -> Result<Self> {
        unsafe {
            let pipeline = Pipeline::new()?;
            let dxgi: IDXGIDevice = pipeline.device.cast()?;
            let composition = DCompositionCreateDevice(&dxgi)?;
            Ok(Self {
                screens: vec![],
                pipeline,
                composition,
            })
        }
    }

    // 既存画面のスワップチェーンを保持したまま、不足分だけを追加する。
    pub fn refresh_areas(
        &mut self,
        instance: HINSTANCE,
        owner: HWND,
        areas: &[RECT],
    ) -> Result<()> {
        unsafe {
            if areas.is_empty() || areas.len() > 63 {
                return Err(E_FAIL.into());
            }
            let dxgi: IDXGIDevice = self.pipeline.device.cast()?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let mut added = Vec::new();
            for &area in areas {
                if self.screens.iter().any(|s| s.bounds == area) {
                    continue;
                }
                if let Ok(s) = Screen::new(
                    instance,
                    owner,
                    area,
                    &self.pipeline.device,
                    &factory,
                    &self.composition,
                ) {
                    added.push(s);
                }
            }
            self.composition.Commit()?;
            self.screens.retain(|s| areas.contains(&s.bounds));
            self.screens.extend(added);
            for screen in &mut self.screens {
                screen.scale = GetDpiForWindow(screen.window.0) as f32 / 96.;
            }
            if self.screens.len() != areas.len() {
                return Err(E_FAIL.into());
            }
            Ok(())
        }
    }

    pub fn valid(&self) -> bool {
        unsafe {
            self.composition
                .CheckDeviceState()
                .is_ok_and(|v| v.as_bool())
                && self.pipeline.device.GetDeviceRemovedReason().is_ok()
        }
    }

    pub fn active_scale(&self, p: Point) -> Option<f32> {
        self.screens
            .iter()
            .find(|s| {
                let b = s.bounds;
                p.0 >= b.left as f32
                    && p.0 < b.right as f32
                    && p.1 >= b.top as f32
                    && p.1 < b.bottom as f32
            })
            .filter(|s| !s.paused)
            .map(|s| s.scale)
    }

    pub fn waits(&self) -> impl Iterator<Item = HANDLE> + '_ {
        self.screens.iter().filter(|s| s.pending).map(|s| s.wait)
    }

    pub fn expanded(&self) -> bool {
        self.screens
            .iter()
            .any(|s| s.size != viewport::compact(s.full()))
    }

    pub fn trim_idle(&mut self) -> Result<()> {
        for s in &mut self.screens {
            let compact = viewport::compact(s.full());
            if s.previous.is_none() && !s.pending && s.size != compact {
                s.resize(&self.pipeline, compact)?;
            }
        }
        Ok(())
    }

    // 非表示になった画面だけを待機対象から外す。待機で消費済みの
    // シグナルは、その画面の次の Present まで保持する。
    pub fn set_paused(&mut self, paused: &[RECT], signaled: Option<HANDLE>) {
        for s in &mut self.screens {
            s.ready |= signaled == Some(s.wait);
            s.paused = paused.contains(&s.bounds);
            if s.paused {
                if s.previous.take().is_some() {
                    unsafe {
                        let _ = ShowWindow(s.window.0, SW_HIDE);
                    }
                }
                s.initialized = false;
                s.pending = false;
            }
        }
    }

    pub fn render(
        &mut self,
        frame: &EffectFrame,
        knots: &[Knot],
        sparks: &[Spark],
        signaled: Option<HANDLE>,
    ) -> Result<()> {
        let mut constants = Constants::scene(frame, knots);
        let bounds = constants.extent();
        let spray = particles::scaled_bounds(sparks, constants.particle_scale);
        for s in &mut self.screens {
            bench!(crate::bench::phase(crate::bench::SCREEN));
            // 待機中に軌跡が消えた場合、消費済みの通知は次回の Present まで保持する。
            s.ready |= signaled == Some(s.wait);
            if s.paused {
                continue;
            }
            let trail = bounds.and_then(|r| s.clip(r));
            let stars = spray.and_then(|r| s.clip(r));
            let full = s.full();
            constants.frame[0] = [
                s.bounds.left as f32,
                s.bounds.top as f32,
                1. / full.right as f32,
                1. / full.bottom as f32,
            ];
            let next = if frame.locating && frame.dim > 0. {
                Some(full)
            } else if frame.locating && bounds.is_none() && frame.energy == 0. {
                // 軌跡と暗転を両方切った場合も、発動した最初の透明フレームで待機を終えない。
                let x = frame.center.0 as i32;
                let y = frame.center.1 as i32;
                s.clip(RECT {
                    left: x,
                    top: y,
                    right: x + 1,
                    bottom: y + 1,
                })
            } else {
                trail.into_iter().chain(stars).reduce(union)
            };
            if next.is_none() && s.previous.is_none() {
                s.pending = false;
                continue;
            }
            // 待機で消費したシグナルを二度待たず、他の画面はブロックせずに調べる。
            if !s.ready {
                match unsafe { WaitForSingleObject(s.wait, 0) } {
                    WAIT_TIMEOUT => {
                        s.pending = true;
                        continue;
                    }
                    WAIT_OBJECT_0 => {}
                    _ => return Err(Error::from_thread()),
                }
            }
            let shade_only = frame.locating && frame.dim > 0. && stars.is_none() && trail.is_none();
            if let Some(area) = next {
                s.place(&self.pipeline, area, shade_only, stars.is_some())?;
            }
            let (x, y) = s.placement.offset();
            constants.frame[1][0] = x as f32;
            constants.frame[1][1] = y as f32;
            // 前回の消去領域も今回の更新領域も、画面座標からバッファ座標に変換済み。
            let next = next.map(|area| s.placement.local(area, s.size));
            let dirty = if s.initialized {
                s.previous.into_iter().chain(next).reduce(union).unwrap()
            } else {
                s.size
            };
            constants.quad = trail.map_or([0.; 4], |r| {
                [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32]
            });
            bench!(crate::bench::phase(crate::bench::DRAW));
            self.pipeline.draw(
                s.view.as_ref().unwrap(),
                if shade_only { s.size } else { full },
                dirty,
                &constants,
                if stars.is_some() { sparks } else { &[] },
            )?;
            s.ready = false;
            bench!(crate::bench::phase(crate::bench::PRESENT));
            s.present(dirty, next)?;
            bench!(crate::bench::phase(crate::bench::SCREEN));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
