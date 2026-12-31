//! Blur and liquid glass: a picture of what is behind the notch, blurred, bent at
//! the edges and tinted. Done on the CPU, because the window has no GPU surface.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE};

/// The screen is sampled at a quarter of its size, which is also most of the blur.
const SCALE: i32 = 4;

pub struct Shot {
    width: usize,
    height: usize,
    rgb: Vec<[f32; 3]>,
}

/// Reads the screen under the rectangle, leaving the notch itself out of the picture.
pub fn capture(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) -> Option<Shot> {
    let (sw, sh) = ((w / SCALE).max(2), (h / SCALE).max(2));
    unsafe {
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).ok()?;
        let _ = DwmFlush();
        let _ = DwmFlush();
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: sw,
                biHeight: -sh,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let shot = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok().and_then(|bitmap| {
            let old = SelectObject(memory, bitmap.into());
            SetStretchBltMode(memory, HALFTONE);
            let ok = StretchBlt(memory, 0, 0, sw, sh, Some(screen), x, y, w, h, SRCCOPY).as_bool();
            let _ = GdiFlush();
            let out = (ok && !bits.is_null()).then(|| {
                let bytes = std::slice::from_raw_parts(bits as *const u8, (sw * sh * 4) as usize);
                Shot {
                    width: sw as usize,
                    height: sh as usize,
                    rgb: bytes.chunks_exact(4).map(|p| [p[2] as f32, p[1] as f32, p[0] as f32]).collect(),
                }
            });
            SelectObject(memory, old);
            let _ = DeleteObject(bitmap.into());
            out
        });
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        let _ = SetWindowDisplayAffinity(hwnd, WDA_NONE);
        shot
    }
}

fn blur(shot: &mut Shot, radius: usize, passes: usize) {
    let (w, h) = (shot.width, shot.height);
    let mut tmp = shot.rgb.clone();
    let average = |src: &[[f32; 3]], dst: &mut [[f32; 3]], len: usize, lines: usize, step: usize, next: usize| {
        for line in 0..lines {
            for i in 0..len {
                let (from, to) = (i.saturating_sub(radius), (i + radius).min(len - 1));
                let mut sum = [0.0; 3];
                for j in from..=to {
                    let p = src[line * next + j * step];
                    (0..3).for_each(|c| sum[c] += p[c]);
                }
                let n = (to - from + 1) as f32;
                dst[line * next + i * step] = [sum[0] / n, sum[1] / n, sum[2] / n];
            }
        }
    };
    for _ in 0..passes {
        average(&shot.rgb, &mut tmp, w, h, 1, w);
        average(&tmp, &mut shot.rgb, h, w, w, 1);
    }
}

pub struct Look {
    pub liquid: bool,
    pub tint: [u8; 3],
    /// 0..1
    pub strength: f32,
    pub radius: f32,
    /// Round the top corners too (floating notch).
    pub round_top: bool,
}

/// The finished background (RGBA) and its average brightness, 0..255.
pub fn render(mut shot: Shot, width: usize, height: usize, look: &Look) -> (Vec<u8>, f32) {
    if look.liquid {
        blur(&mut shot, 1, 1);
    } else {
        blur(&mut shot, 3, 3);
    }
    let sample = |x: f32, y: f32| {
        let fx = (x / width as f32 * shot.width as f32 - 0.5).clamp(0.0, (shot.width - 1) as f32);
        let fy = (y / height as f32 * shot.height as f32 - 0.5).clamp(0.0, (shot.height - 1) as f32);
        let (x0, y0) = (fx as usize, fy as usize);
        let (x1, y1) = ((x0 + 1).min(shot.width - 1), (y0 + 1).min(shot.height - 1));
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let at = |x: usize, y: usize| shot.rgb[y * shot.width + x];
        let mut out = [0.0; 3];
        for c in 0..3 {
            let top = at(x0, y0)[c] * (1.0 - tx) + at(x1, y0)[c] * tx;
            let bottom = at(x0, y1)[c] * (1.0 - tx) + at(x1, y1)[c] * tx;
            out[c] = top * (1.0 - ty) + bottom * ty;
        }
        out
    };

    let radius = look.radius.min(height as f32 * 0.6).min(width as f32 / 2.0);
    let bend = (height as f32 * 0.22).clamp(8.0, 30.0);
    let mut out = vec![0u8; width * height * 4];
    let mut light = 0.0f64;
    for y in 0..height {
        for x in 0..width {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            // Distance inside the rounded rectangle, and the direction to the nearest edge.
            let round = look.round_top || py > height as f32 / 2.0;
            let r = if round { radius } else { 0.0 };
            let dx = (r - px).max(px - (width as f32 - r));
            let dy = (r - py).max(py - (height as f32 - r));
            let side = if px < width as f32 / 2.0 { -1.0 } else { 1.0 };
            let (d, nx, ny) = if dx > 0.0 && dy > 0.0 {
                let len = (dx * dx + dy * dy).sqrt();
                let up = if py < height as f32 / 2.0 { -1.0 } else { 1.0 };
                (r - len, side * dx / len, up * dy / len)
            } else {
                let left_right = px.min(width as f32 - px);
                let bottom = height as f32 - py;
                let top = if look.round_top { py } else { f32::MAX };
                if left_right <= bottom.min(top) {
                    (left_right, side, 0.0)
                } else if bottom <= top {
                    (bottom, 0.0, 1.0)
                } else {
                    (top, 0.0, -1.0)
                }
            };
            let cover = (d + 0.5).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            let edge = (1.0 - d / bend).clamp(0.0, 1.0);
            let mut color = if look.liquid && edge > 0.0 {
                // A thick lens: near the rim the picture is pulled from further inside,
                // and the three colors part slightly.
                let pull = edge * edge * bend * 1.6;
                let channel = |k: f32| sample(px - nx * pull * k, py - ny * pull * k);
                [channel(0.9)[0], channel(1.0)[1], channel(1.12)[2]]
            } else {
                sample(px, py)
            };
            let grey = color[0] * 0.3 + color[1] * 0.59 + color[2] * 0.11;
            let rich = if look.liquid { 1.35 } else { 1.2 };
            for c in 0..3 {
                color[c] = (grey + (color[c] - grey) * rich).clamp(0.0, 255.0);
                color[c] += (look.tint[c] as f32 - color[c]) * look.strength;
            }
            let shine = if look.liquid {
                let rim = (1.0 - (d - 0.8).abs() / 1.4).clamp(0.0, 1.0) * (0.35 + 0.25 * (-ny - nx * 0.5).max(0.0));
                rim + edge * edge * 0.10 + (1.0 - py / (height as f32 * 0.45)).clamp(0.0, 1.0) * 0.07
            } else {
                (1.0 - (d - 0.6).abs()).clamp(0.0, 1.0) * 0.18
            };
            let i = (y * width + x) * 4;
            for c in 0..3 {
                out[i + c] = (color[c] + (255.0 - color[c]) * shine.min(1.0)) as u8;
            }
            out[i + 3] = (cover * 255.0) as u8;
            light += (color[0] * 0.3 + color[1] * 0.59 + color[2] * 0.11) as f64;
        }
    }
    (out, (light / (width * height).max(1) as f64) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_are_cut_and_tint_applies() {
        let shot = Shot { width: 25, height: 10, rgb: vec![[0.0; 3]; 250] };
        let look = Look { liquid: true, tint: [255, 0, 0], strength: 0.5, radius: 20.0, round_top: false };
        let (px, light) = render(shot, 100, 40, &look);
        let at = |x: usize, y: usize| &px[(y * 100 + x) * 4..][..4];
        assert_eq!(at(0, 39)[3], 0, "bottom corner is transparent");
        assert_eq!(at(0, 0)[3], 255, "top corner stays square");
        assert!(at(50, 20)[0] > 110 && at(50, 20)[1] < 30);
        assert!(light > 20.0);
    }
}
