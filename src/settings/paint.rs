use super::*;
use std::cell::RefCell;

thread_local! {
    // ウィンドウ手続きは Panel を借用しない。画像の所有権は表示中のスレッドに置く。
    pub(super) static PREVIEWS: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn rgb([r, g, b]: [u8; 3]) -> COLORREF {
    COLORREF(u32::from_le_bytes([r, g, b, 0]))
}

fn background() -> COLORREF {
    COLORREF(unsafe { GetSysColor(COLOR_WINDOW) })
}
fn accent() -> COLORREF {
    COLORREF(unsafe { GetSysColor(COLOR_HOTLIGHT) })
}
fn normal() -> COLORREF {
    COLORREF(unsafe { GetSysColor(COLOR_WINDOWTEXT) })
}

fn blend(color: COLORREF, percent: u32) -> COLORREF {
    mix(color, background(), percent)
}

fn mix(color: COLORREF, bg: COLORREF, percent: u32) -> COLORREF {
    let bg = bg.0;
    let channel = |shift: u32| {
        (((color.0 >> shift) & 255) * percent + ((bg >> shift) & 255) * (100 - percent)) / 100
    };
    COLORREF(channel(0) | channel(8) << 8 | channel(16) << 16)
}

pub(super) fn text_color(id: usize) -> COLORREF {
    match id {
        VALUE => accent(),
        NOTE => blend(normal(), 65),
        _ => normal(),
    }
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

fn fill(dc: HDC, r: &RECT, color: COLORREF) {
    unsafe {
        SetDCBrushColor(dc, color);
        FillRect(dc, r, HBRUSH(GetStockObject(DC_BRUSH).0));
    }
}

// 四隅だけ画素の被覆率で色を混ぜる。設定画面のボタン再描画時にのみ使う。
fn shape(dc: HDC, r: RECT, diameter: i32, color: COLORREF, bg: COLORREF) {
    plate(dc, r, diameter, color, bg, (color, 0))
}
fn plate(
    dc: HDC,
    r: RECT,
    diameter: i32,
    color: COLORREF,
    bg: COLORREF,
    (border, b): (COLORREF, i32),
) {
    let w = r.right - r.left;
    let h = r.bottom - r.top;
    if w <= 0 || h <= 0 {
        return;
    }
    let radius = diameter.min(w).min(h) as f32 * 0.5;
    let dib = |c: COLORREF| c.0.swap_bytes() >> 8;
    let mut pixels = vec![dib(color); (w * h) as usize];
    if b > 0 {
        let b = b.min(w / 2).min(h / 2) as usize;
        for (y, row) in pixels.chunks_exact_mut(w as usize).enumerate() {
            if y < b || y >= h as usize - b {
                row.fill(dib(border));
            } else {
                row[..b].fill(dib(border));
                row[w as usize - b..].fill(dib(border));
            }
        }
    }
    for y in 0..radius.ceil() as i32 {
        for x in 0..radius.ceil() as i32 {
            let dx = radius - (x as f32 + 0.5);
            let dy = radius - (y as f32 + 0.5);
            let coverage = radius + 0.5 - (dx * dx + dy * dy).sqrt();
            if coverage >= 1. + b as f32 {
                break;
            }
            let p = if coverage < 1. {
                dib(mix(border, bg, (100. * coverage.max(0.)) as u32))
            } else {
                dib(mix(
                    color,
                    border,
                    (100. * (coverage - b as f32).max(0.)) as u32,
                ))
            };
            for j in [y, h - 1 - y] {
                pixels[(j * w + x) as usize] = p;
                pixels[(j * w + w - 1 - x) as usize] = p;
            }
        }
    }
    unsafe {
        SetDIBitsToDevice(
            dc,
            r.left,
            r.top,
            w as u32,
            h as u32,
            0,
            0,
            0,
            h as u32,
            pixels.as_ptr().cast(),
            &bitmap(w, h),
            DIB_RGB_COLORS,
        );
    }
}

fn title(dc: HDC, hwnd: HWND, mut r: RECT, color: COLORREF, align: DRAW_TEXT_FORMAT) {
    unsafe {
        let mut buf = [0u16; 80];
        let n = GetWindowTextW(hwnd, &mut buf) as usize;
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            &mut buf[..n],
            &mut r,
            align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
    }
}

fn bitmap(w: i32, h: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn preview(dc: HDC, r: RECT, index: usize) {
    const W: i32 = 256;
    const H: i32 = 120;
    let info = bitmap(W, H);
    PREVIEWS.with_borrow(|images| {
        if let Some(image) = images
            .get(index)
            .filter(|pixels| pixels.len() == (W * H * 4) as usize)
        {
            unsafe {
                SetStretchBltMode(dc, HALFTONE);
                let _ = SetBrushOrgEx(dc, 0, 0, None);
                StretchDIBits(
                    dc,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    0,
                    0,
                    W,
                    H,
                    Some(image.as_ptr().cast()),
                    &info,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
            }
        } else {
            fill(dc, &r, rgb([16, 25, 38]));
        }
    });
}

pub(super) fn draw(item: &DRAWITEMSTRUCT) {
    let id = item.CtlID as usize;
    let dc = item.hDC;
    let hwnd = item.hwndItem;
    let r = item.rcItem;
    let w = r.right;
    let h = r.bottom;
    let saved = unsafe { SaveDC(dc) };
    unsafe {
        SelectObject(
            dc,
            HGDIOBJ(SendMessageW(hwnd, WM_GETFONT, None, None).0 as _),
        );
        SetBkMode(dc, TRANSPARENT);
    }
    let value = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    let chosen = value != 0;
    let pressed = item.itemState.0 & ODS_SELECTED.0 != 0;
    let strong = chosen || pressed;
    let ink = if strong { accent() } else { normal() };
    let frame = if strong {
        accent()
    } else {
        blend(normal(), 19)
    };
    let paper = if strong {
        blend(accent(), 7)
    } else {
        background()
    };
    fill(dc, &r, background());
    if (GAUGE..GAUGE + 2).contains(&id) {
        fill(dc, &r, blend(normal(), 9));
        fill(dc, &rect(0, 0, w * value as i32 / 100, h), accent());
    } else if (CARD..CARD + Kind::ALL.len()).contains(&id) {
        let px = |n: i32| (n * w + 72) / 144;
        let b = if strong { px(2) } else { px(1).max(1) };
        plate(dc, r, px(18), paper, background(), (frame, b));
        preview(dc, rect(px(8), px(8), w - px(8) * 2, px(60)), id - CARD);
        title(
            dc,
            hwnd,
            rect(px(13), px(68), w - px(26), h - px(68)),
            ink,
            DT_LEFT,
        );
        if chosen {
            let dot = px(10);
            shape(dc, rect(w - px(24), px(81), dot, dot), dot, accent(), paper);
        }
    } else if id == LOCAL || id == COMMON {
        let bar = (h * 3 / 42).max(1);
        if strong {
            fill(dc, &rect(0, h - bar, w, bar), accent());
        } else {
            let line = (h / 42).max(1);
            fill(dc, &rect(0, h - line, w, line), blend(normal(), 13));
        }
        title(dc, hwnd, rect(0, 0, w, h - bar), ink, DT_CENTER);
    } else if (COLOR_MODE..COLOR_MODE + 3).contains(&id) {
        let d = (h * 16 / 36).max(10);
        let x = d * 3 / 4;
        let y = (h - d) / 2;
        if strong {
            shape(dc, r, d, paper, background());
        }
        let ring = if strong {
            accent()
        } else {
            blend(normal(), 55)
        };
        let pad = if strong { d / 4 } else { (d / 12).max(1) };
        plate(dc, rect(x, y, d, d), d, background(), paper, (ring, pad));
        let left = x + d * 3 / 2;
        title(dc, hwnd, rect(left, 0, w - left, h), ink, DT_LEFT);
    } else if (SWATCH..SWATCH + PALETTE.len()).contains(&id) {
        let d = w.min(h);
        // 内側の四隅でも選択中の外枠と重ならない余白を取る。
        let inset = (d + 4) / 5;
        let x = (w - d) / 2;
        let y = (h - d) / 2;
        if strong {
            plate(
                dc,
                rect(x, y, d, d),
                d,
                background(),
                background(),
                (accent(), (d / 13).max(1)),
            );
        }
        shape(
            dc,
            rect(x + inset, y + inset, d - 2 * inset, d - 2 * inset),
            d,
            rgb(PALETTE[id - SWATCH]),
            background(),
        );
    } else if id == PICK || id == RESET {
        let b = (h / 28).max(1);
        let border = if pressed {
            accent()
        } else {
            blend(normal(), 22)
        };
        let base = if pressed {
            blend(accent(), 8)
        } else {
            background()
        };
        plate(dc, r, h / 2, base, background(), (border, b));
        if id == PICK {
            let d = h / 2;
            shape(
                dc,
                rect(d * 3 / 4, (h - d) / 2, d, d),
                d / 2,
                COLORREF(value as u32),
                base,
            );
            title(dc, hwnd, rect(d * 2, 0, w - d * 2, h), normal(), DT_CENTER);
        } else {
            title(dc, hwnd, r, normal(), DT_CENTER);
        }
    } else if id == RULE {
        fill(dc, &r, blend(normal(), 13));
    }
    unsafe {
        if item.itemState.0 & ODS_FOCUS.0 != 0 && item.itemState.0 & ODS_NOFOCUSRECT.0 == 0 {
            let _ = DrawFocusRect(dc, &rect(3, 3, w - 6, h - 6));
        }
        let _ = RestoreDC(dc, saved);
    }
}
