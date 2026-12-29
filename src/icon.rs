use crate::config::DisplayMode;
use std::mem::size_of;
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

// Premultiplied BGRA pixel helper
#[inline]
fn set_px(buf: &mut [u8], size: usize, x: usize, y: usize, r: u8, g: u8, b: u8, a: u8) {
    if x >= size || y >= size {
        return;
    }
    let idx = (y * size + x) * 4;
    let af = a as f32 / 255.0;
    buf[idx] = (b as f32 * af) as u8;
    buf[idx + 1] = (g as f32 * af) as u8;
    buf[idx + 2] = (r as f32 * af) as u8;
    buf[idx + 3] = a;
}

fn fill_rect(buf: &mut [u8], size: usize, x0: usize, y0: usize, x1: usize, y1: usize, color: [u8; 4]) {
    for y in y0..y1.min(size) {
        for x in x0..x1.min(size) {
            set_px(buf, size, x, y, color[0], color[1], color[2], color[3]);
        }
    }
}

fn stroke_rect(
    buf: &mut [u8],
    size: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    t: usize,
    color: [u8; 4],
) {
    fill_rect(buf, size, x0, y0, x1, y0 + t, color);
    fill_rect(buf, size, x0, y1.saturating_sub(t), x1, y1, color);
    fill_rect(buf, size, x0, y0, x0 + t, y1, color);
    fill_rect(buf, size, x1.saturating_sub(t), y0, x1, y1, color);
}

fn draw_monitor(
    buf: &mut [u8],
    size: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    filled: bool,
    outline: [u8; 4],
    fill: [u8; 4],
) {
    let t = (size / 14).max(2);
    if filled {
        fill_rect(buf, size, x0, y0, x1, y1, fill);
    } else {
        fill_rect(buf, size, x0 + t, y0 + t, x1.saturating_sub(t), y1.saturating_sub(t), [24, 28, 36, 170]);
    }
    stroke_rect(buf, size, x0, y0, x1, y1, t, outline);

    let cx = (x0 + x1) / 2;
    let sw = (size / 14).max(2);
    let stand_top = y1;
    let stand_bot = (y1 + t + 1).min(size);
    fill_rect(buf, size, cx - sw / 2, stand_top, cx + sw / 2 + 1, stand_bot, outline);
    let bw = ((x1 - x0) / 2).max(4);
    fill_rect(
        buf,
        size,
        cx.saturating_sub(bw / 2),
        stand_bot.saturating_sub(t / 2 + 1),
        (cx + bw / 2).min(size),
        (stand_bot + t / 2 + 1).min(size),
        outline,
    );
}

pub fn create_tray_icon(mode: DisplayMode, primary_index: usize, is_dark_taskbar: bool) -> HICON {
    let size = 32usize;
    let mut pixels = vec![0u8; size * size * 4];

    let accent_fill = if is_dark_taskbar {
        [76, 194, 255, 255] // crisp light Windows blue on dark taskbar
    } else {
        [0, 103, 192, 255] // crisp deep Windows blue on light taskbar
    };
    let fg = if is_dark_taskbar {
        [242, 244, 248, 255]
    } else {
        [30, 34, 42, 255]
    };
    let muted = if is_dark_taskbar {
        [168, 176, 190, 255]
    } else {
        [98, 106, 120, 255]
    };

    match mode {
        DisplayMode::Internal => {
            draw_monitor(&mut pixels, size, 4, 6, 28, 23, true, accent_fill, accent_fill);
            // Tiny "1" indicator bar inside
            fill_rect(&mut pixels, size, 15, 10, 17, 19, if is_dark_taskbar { [16, 22, 32, 255] } else { [255, 255, 255, 255] });
        }
        DisplayMode::External => {
            draw_monitor(&mut pixels, size, 4, 6, 28, 23, false, muted, muted);
            // Highlight right half to distinguish "second screen"
            fill_rect(&mut pixels, size, 16, 8, 26, 21, accent_fill);
            stroke_rect(&mut pixels, size, 4, 6, 28, 23, 2, accent_fill);
        }
        DisplayMode::Clone => {
            draw_monitor(&mut pixels, size, 2, 5, 21, 19, false, muted, muted);
            draw_monitor(&mut pixels, size, 10, 10, 30, 24, true, fg, accent_fill);
        }
        DisplayMode::Extend => {
            let first_primary = primary_index <= 1;
            draw_monitor(
                &mut pixels,
                size,
                1,
                8,
                15,
                22,
                first_primary,
                if first_primary { accent_fill } else { muted },
                accent_fill,
            );
            draw_monitor(
                &mut pixels,
                size,
                17,
                8,
                31,
                22,
                !first_primary,
                if !first_primary { accent_fill } else { muted },
                accent_fill,
            );
        }
    }

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: -(size as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbm_color = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .expect("CreateDIBSection failed");
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());
        }
        let mask_bytes = vec![0u8; (size * size) / 8];
        let hbm_mask = CreateBitmap(
            size as i32,
            size as i32,
            1,
            1,
            Some(mask_bytes.as_ptr() as *const _),
        );
        let icon_info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hicon = CreateIconIndirect(&icon_info).expect("CreateIconIndirect failed");
        let _ = windows::Win32::Graphics::Gdi::DeleteObject(hbm_color);
        let _ = windows::Win32::Graphics::Gdi::DeleteObject(hbm_mask);
        hicon
    }
}
