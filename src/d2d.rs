use crate::config::DisplayMode;
use crate::theme::Rgba;
use windows::core::w;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1RenderTarget,
    ID2D1SolidColorBrush, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT,
};
use windows_core::Interface;
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

pub struct D2dContext {
    pub factory: ID2D1Factory,
    pub dwrite: IDWriteFactory,
    pub rt: Option<ID2D1HwndRenderTarget>,
    pub font_title: IDWriteTextFormat,
    pub font_body: IDWriteTextFormat,
    pub font_body_semi: IDWriteTextFormat,
    pub font_caption: IDWriteTextFormat,
}

impl D2dContext {
    pub fn new() -> Result<Self, windows::core::Error> {
        unsafe {
            let factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            let make_fmt = |size: f32, weight| -> Result<IDWriteTextFormat, windows::core::Error> {
                let fmt = dwrite.CreateTextFormat(
                    w!("Segoe UI Variable Text"),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("tr-TR"),
                )?;
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                Ok(fmt)
            };

            let font_title = make_fmt(16.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
            let font_body = make_fmt(13.5, DWRITE_FONT_WEIGHT_NORMAL)?;
            let font_body_semi = make_fmt(13.5, DWRITE_FONT_WEIGHT_MEDIUM)?;
            let font_caption = make_fmt(11.5, DWRITE_FONT_WEIGHT_NORMAL)?;

            Ok(Self {
                factory,
                dwrite,
                rt: None,
                font_title,
                font_body,
                font_body_semi,
                font_caption,
            })
        }
    }

    pub fn ensure_target(&mut self, hwnd: HWND) -> Result<ID2D1HwndRenderTarget, windows::core::Error> {
        unsafe {
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let w = (rc.right - rc.left).max(1) as u32;
            let h = (rc.bottom - rc.top).max(1) as u32;

            if let Some(rt) = &self.rt {
                let cur = rt.GetPixelSize();
                if cur.width != w || cur.height != h {
                    let _ = rt.Resize(&D2D_SIZE_U { width: w, height: h });
                }
                return Ok(rt.clone());
            }

            let props = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D_SIZE_U { width: w, height: h },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let rt = self.factory.CreateHwndRenderTarget(&props, &hwnd_props)?;
            self.rt = Some(rt.clone());
            Ok(rt)
        }
    }

    pub fn drop_target(&mut self) {
        self.rt = None;
    }
}

pub fn brush(rt: &ID2D1HwndRenderTarget, color: Rgba) -> Option<ID2D1SolidColorBrush> {
    unsafe {
        let base: ID2D1RenderTarget = rt.cast().ok()?;
        base.CreateSolidColorBrush(&color.to_d2d(), None).ok()
    }
}

pub fn rrect(left: f32, top: f32, right: f32, bottom: f32, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left,
            top,
            right,
            bottom,
        },
        radiusX: radius,
        radiusY: radius,
    }
}

pub fn draw_text(
    rt: &ID2D1HwndRenderTarget,
    text: &str,
    fmt: &IDWriteTextFormat,
    rect: D2D_RECT_F,
    color: Rgba,
    align: DWRITE_TEXT_ALIGNMENT,
) {
    if let Some(b) = brush(rt, color) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let _ = fmt.SetTextAlignment(align);
            rt.DrawText(&wide, fmt, &rect, &b, Default::default(), Default::default());
        }
    }
}

pub fn draw_mode_glyph(
    rt: &ID2D1HwndRenderTarget,
    mode: DisplayMode,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    active_color: Rgba,
    muted_color: Rgba,
    fill_soft: Rgba,
) {
    let draw_screen = |rx0: f32, ry0: f32, rx1: f32, ry1: f32, filled: bool, stroke: Rgba| {
        unsafe {
            let rr = rrect(rx0, ry0, rx1, ry1, 2.5);
            if filled {
                if let Some(fb) = brush(rt, fill_soft) {
                    rt.FillRoundedRectangle(&rr, &fb);
                }
            }
            if let Some(sb) = brush(rt, stroke) {
                rt.DrawRoundedRectangle(&rr, &sb, 1.6, None);
                let cx = (rx0 + rx1) * 0.5;
                let bw = (rx1 - rx0) * 0.42;
                rt.DrawLine(
                    D2D_POINT_2F { x: cx, y: ry1 },
                    D2D_POINT_2F { x: cx, y: ry1 + 3.0 },
                    &sb,
                    1.5,
                    None,
                );
                rt.DrawLine(
                    D2D_POINT_2F {
                        x: cx - bw * 0.5,
                        y: ry1 + 3.0,
                    },
                    D2D_POINT_2F {
                        x: cx + bw * 0.5,
                        y: ry1 + 3.0,
                    },
                    &sb,
                    1.5,
                    None,
                );
            }
        }
    };

    let pad_y = y + h * 0.16;
    let bot_y = y + h * 0.74;
    match mode {
        DisplayMode::Internal => {
            draw_screen(x + w * 0.16, pad_y, x + w * 0.84, bot_y, true, active_color);
        }
        DisplayMode::External => {
            draw_screen(x + w * 0.16, pad_y, x + w * 0.84, bot_y, false, muted_color);
            unsafe {
                if let Some(fb) = brush(rt, fill_soft) {
                    rt.FillRoundedRectangle(
                        &rrect(x + w * 0.50, pad_y + 2.0, x + w * 0.84 - 2.0, bot_y - 2.0, 1.5),
                        &fb,
                    );
                }
                if let Some(sb) = brush(rt, active_color) {
                    rt.DrawRoundedRectangle(
                        &rrect(x + w * 0.16, pad_y, x + w * 0.84, bot_y, 2.5),
                        &sb,
                        1.6,
                        None,
                    );
                }
            }
        }
        DisplayMode::Clone => {
            draw_screen(x + w * 0.08, pad_y - 1.0, x + w * 0.64, bot_y - 4.0, false, muted_color);
            draw_screen(x + w * 0.34, pad_y + 3.0, x + w * 0.92, bot_y, true, active_color);
        }
        DisplayMode::Extend => {
            draw_screen(x + w * 0.04, pad_y + 1.0, x + w * 0.46, bot_y - 1.0, true, active_color);
            draw_screen(x + w * 0.54, pad_y + 1.0, x + w * 0.96, bot_y - 1.0, false, muted_color);
        }
    }
}

pub fn draw_toggle(
    rt: &ID2D1HwndRenderTarget,
    x: f32,
    y: f32,
    on: bool,
    accent: Rgba,
    accent_text: Rgba,
    off_border: Rgba,
    knob_off: Rgba,
) {
    let w = 40.0;
    let h = 20.0;
    let rr = rrect(x, y, x + w, y + h, h * 0.5);
    unsafe {
        if on {
            if let Some(b) = brush(rt, accent) {
                rt.FillRoundedRectangle(&rr, &b);
            }
            if let Some(kb) = brush(rt, accent_text) {
                let cx = x + w - 10.0;
                let cy = y + 10.0;
                let ellipse = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: 6.0,
                    radiusY: 6.0,
                };
                rt.FillEllipse(&ellipse, &kb);
            }
        } else {
            if let Some(b) = brush(rt, off_border) {
                rt.DrawRoundedRectangle(&rr, &b, 1.4, None);
            }
            if let Some(kb) = brush(rt, knob_off) {
                let cx = x + 10.0;
                let cy = y + 10.0;
                let ellipse = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: 5.5,
                    radiusY: 5.5,
                };
                rt.FillEllipse(&ellipse, &kb);
            }
        }
    }
}

pub fn hit(px: f32, py: f32, rect: D2D_RECT_F) -> bool {
    px >= rect.left && px <= rect.right && py >= rect.top && py <= rect.bottom
}
