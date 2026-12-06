use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::core::GUID;
use windows_sys::Win32::Graphics::GdiPlus::{
    CombineModeIntersect, CombineModeReplace, FillModeAlternate, FontStyleBold, FontStyleRegular,
    GdipAddPathArc, GdipAddPathBezier, GdipBeginContainer2, GdipClosePathFigure, GdipCreateBitmapFromScan0,
    GdipCreateFont, GdipCreateFontFamilyFromName, GdipCreateLineBrushFromRect, GdipCreatePath,
    GdipCreatePen1, GdipCreateSolidFill, GdipCreateStringFormat, GdipDeleteBrush, GdipDeleteFont,
    GdipDeleteFontFamily, GdipDeleteGraphics, GdipDeletePath, GdipDeletePen,
    GdipDeleteStringFormat, GdipDisposeImage, GdipDrawEllipse, GdipDrawLines,
    GdipDrawPath, GdipDrawString, GdipEndContainer, GdipFillEllipse, GdipFillPath,
    GdipFillPolygon2, GdipFillRectangle, GdipGetImageGraphicsContext, GdipGraphicsClear,
    GdipMeasureString, GdipRestoreGraphics, GdipSaveGraphics, GdipSaveImageToFile,
    GdipSetClipPath, GdipSetClipRect, GdipSetLinePresetBlend, GdipSetSmoothingMode,
    GdipSetStringFormatAlign, GdipSetStringFormatLineAlign, GdipSetTextRenderingHint,
    GdipTranslateWorldTransform, GdiplusShutdown, GdiplusStartup, GdiplusStartupInput, GpBitmap,
    GpBrush, GpFont, GpFontFamily, GpGraphics, GpImage, GpLineGradient, GpPath, GpPen,
    GpSolidFill, GpStringFormat, LinearGradientModeBackwardDiagonal, WrapModeTileFlipXY, LinearGradientModeHorizontal, MatrixOrderPrepend, PointF, RectF,
    SmoothingModeAntiAlias, SmoothingModeNone, StringAlignmentCenter, StringAlignmentFar,
    TextRenderingHintClearTypeGridFit, UnitPoint, UnitWorld, WrapModeTile,
};

use crate::lang::{self, to_wide};
use crate::quota::{self, Quota};
use crate::scene::{
    clamp_f32, ease, think_words, tool_text, PartKind, Rgb, Scene, BODY, EYE, LEG, S, SPIN, SW,
};

// Standard GDI+ PNG encoder CLSID: {557CF406-1A04-11D3-9A73-0000F81EF32E}
const PNG_CLSID: GUID = GUID {
    data1: 0x557CF406,
    data2: 0x1A04,
    data3: 0x11D3,
    data4: [0x9A, 0x73, 0x00, 0x00, 0xF8, 0x1E, 0xF3, 0x2E],
};

// PixelFormat32bppARGB = 0x0026200A
const PIXEL_FORMAT_32BPP_ARGB: i32 = 0x0026_200A;

pub struct GdipGuard {
    token: usize,
}

impl GdipGuard {
    pub fn start() -> Self {
        let mut token: usize = 0;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            DebugEventCallback: 0,
            SuppressBackgroundThread: 0,
            SuppressExternalCodecs: 0,
        };
        unsafe {
            GdiplusStartup(&mut token, &input, null_mut());
        }
        Self { token }
    }
}

impl Drop for GdipGuard {
    fn drop(&mut self) {
        if self.token != 0 {
            unsafe {
                GdiplusShutdown(self.token);
            }
        }
    }
}

#[inline]
fn argb(a: u8, c: Rgb) -> u32 {
    ((a as u32) << 24) | ((c.r as u32) << 16) | ((c.g as u32) << 8) | (c.b as u32)
}

#[inline]
fn argb4(a: u8, r: u8, g: u8, b: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

pub struct DrawRes {
    fam_ui: *mut GpFontFamily,
    fam_semi: *mut GpFontFamily,
    fam_sym: *mut GpFontFamily,
    f_bubble: *mut GpFont,
    f_spin: *mut GpFont,
    f_label: *mut GpFont,
    f_pct: *mut GpFont,
    f_cd: *mut GpFont,
    f_bang: *mut GpFont,
    f_heart: *mut GpFont,
    fmt_default: *mut GpStringFormat,
    fmt_mid: *mut GpStringFormat,
    fmt_right: *mut GpStringFormat,
    fmt_cen: *mut GpStringFormat,
}

unsafe fn create_family(name: &str, fallback: *mut GpFontFamily) -> *mut GpFontFamily {
    let w = to_wide(name);
    let mut fam: *mut GpFontFamily = null_mut();
    if GdipCreateFontFamilyFromName(w.as_ptr(), null_mut(), &mut fam) == 0 && !fam.is_null() {
        fam
    } else {
        fallback
    }
}

unsafe fn create_font(fam: *mut GpFontFamily, size: f32, style: i32) -> *mut GpFont {
    let mut f: *mut GpFont = null_mut();
    GdipCreateFont(fam, size, style, UnitPoint, &mut f);
    f
}

impl DrawRes {
    pub fn new() -> Self {
        unsafe {
            let fam_ui = create_family("Segoe UI", null_mut());
            let fam_semi = create_family("Segoe UI Semibold", fam_ui);
            let fam_sym = create_family("Segoe UI Symbol", fam_ui);

            let f_bubble = create_font(fam_ui, 9.0, FontStyleRegular);
            let f_spin = create_font(fam_sym, 9.0, FontStyleBold);
            let f_label = create_font(fam_ui, 8.5, FontStyleRegular);
            let f_pct = create_font(fam_semi, 9.5, FontStyleRegular);
            let f_cd = create_font(fam_semi, 8.0, FontStyleRegular);
            let f_bang = create_font(fam_ui, 11.0, FontStyleBold);
            let f_heart = create_font(fam_sym, 8.0, FontStyleRegular);

            let mut fmt_default: *mut GpStringFormat = null_mut();
            GdipCreateStringFormat(0, 0, &mut fmt_default);

            let mut fmt_mid: *mut GpStringFormat = null_mut();
            GdipCreateStringFormat(0, 0, &mut fmt_mid);
            GdipSetStringFormatLineAlign(fmt_mid, StringAlignmentCenter);

            let mut fmt_right: *mut GpStringFormat = null_mut();
            GdipCreateStringFormat(0, 0, &mut fmt_right);
            GdipSetStringFormatLineAlign(fmt_right, StringAlignmentCenter);
            GdipSetStringFormatAlign(fmt_right, StringAlignmentFar);

            let mut fmt_cen: *mut GpStringFormat = null_mut();
            GdipCreateStringFormat(0, 0, &mut fmt_cen);
            GdipSetStringFormatAlign(fmt_cen, StringAlignmentCenter);
            GdipSetStringFormatLineAlign(fmt_cen, StringAlignmentCenter);

            Self {
                fam_ui,
                fam_semi,
                fam_sym,
                f_bubble,
                f_spin,
                f_label,
                f_pct,
                f_cd,
                f_bang,
                f_heart,
                fmt_default,
                fmt_mid,
                fmt_right,
                fmt_cen,
            }
        }
    }
}

impl Drop for DrawRes {
    fn drop(&mut self) {
        unsafe {
            for f in [
                self.f_bubble,
                self.f_spin,
                self.f_label,
                self.f_pct,
                self.f_cd,
                self.f_bang,
                self.f_heart,
            ] {
                if !f.is_null() {
                    GdipDeleteFont(f);
                }
            }
            for fmt in [self.fmt_default, self.fmt_mid, self.fmt_right, self.fmt_cen] {
                if !fmt.is_null() {
                    GdipDeleteStringFormat(fmt);
                }
            }
            if !self.fam_sym.is_null() && self.fam_sym != self.fam_ui {
                GdipDeleteFontFamily(self.fam_sym);
            }
            if !self.fam_semi.is_null() && self.fam_semi != self.fam_ui {
                GdipDeleteFontFamily(self.fam_semi);
            }
            if !self.fam_ui.is_null() {
                GdipDeleteFontFamily(self.fam_ui);
            }
        }
    }
}

unsafe fn solid_brush(color: u32) -> *mut GpSolidFill {
    let mut b: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(color, &mut b);
    b
}

unsafe fn fill_rect_color(g: *mut GpGraphics, color: u32, x: f32, y: f32, w: f32, h: f32) {
    let b = solid_brush(color);
    GdipFillRectangle(g, b as *mut GpBrush, x, y, w, h);
    GdipDeleteBrush(b as *mut GpBrush);
}

unsafe fn px(g: *mut GpGraphics, b: *mut GpSolidFill, ox: f32, oy: f32, c: f32, r: f32, w: f32, h: f32) {
    let sf = S as f32;
    GdipFillRectangle(g, b as *mut GpBrush, ox + c * sf, oy + r * sf, w * sf, h * sf);
}

unsafe fn round_path(x: f32, y: f32, w: f32, h: f32, rad: f32) -> *mut GpPath {
    let mut p: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut p);
    let d = rad * 2.0;
    let right = x + w;
    let bottom = y + h;
    GdipAddPathArc(p, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(p, right - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(p, right - d, bottom - d, d, d, 0.0, 90.0);
    GdipAddPathArc(p, x, bottom - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(p);
    p
}

unsafe fn draw_str(
    g: *mut GpGraphics,
    s: &str,
    font: *mut GpFont,
    brush: *mut GpSolidFill,
    x: f32,
    y: f32,
    fmt: *mut GpStringFormat,
) {
    let w: Vec<u16> = s.encode_utf16().collect();
    let rect = RectF {
        X: x,
        Y: y,
        Width: 0.0,
        Height: 0.0,
    };
    GdipDrawString(
        g,
        w.as_ptr(),
        w.len() as i32,
        font,
        &rect,
        fmt,
        brush as *const GpBrush,
    );
}

unsafe fn measure_str_w(
    g: *mut GpGraphics,
    s: &str,
    font: *mut GpFont,
    fmt: *mut GpStringFormat,
) -> f32 {
    let w: Vec<u16> = s.encode_utf16().collect();
    let layout = RectF {
        X: 0.0,
        Y: 0.0,
        Width: 0.0,
        Height: 0.0,
    };
    let mut bbox = RectF {
        X: 0.0,
        Y: 0.0,
        Width: 0.0,
        Height: 0.0,
    };
    GdipMeasureString(
        g,
        w.as_ptr(),
        w.len() as i32,
        font,
        &layout,
        fmt,
        &mut bbox,
        null_mut(),
        null_mut(),
    );
    bbox.Width
}

pub unsafe fn draw_scene(g: *mut GpGraphics, sc: &mut Scene, bg: Rgb, res: &DrawRes) {
    GdipGraphicsClear(g, argb(255, bg));
    GdipSetTextRenderingHint(g, TextRenderingHintClearTypeGridFit);
    GdipSetSmoothingMode(g, SmoothingModeNone);

    let h = sc.height;
    let t = sc.t;
    let since_done = sc.t - sc.done_at;
    let since_pet = sc.t - sc.pet_at;
    let panel = sc.panel();

    // night sky
    if sc.night() {
        for (i, &(sx, sy)) in sc.stars.iter().enumerate() {
            if sx > (sc.width - panel - 10) as f32 {
                continue;
            }
            let tw = 0.5 + 0.5 * (t * 1.3 + (i as f64) * 1.7).sin();
            let a = ((if sc.state == "sleep" { 150.0 } else { 70.0 }) * tw) as u8;
            let sz = if i % 4 == 0 { 2.0 } else { 1.0 };
            fill_rect_color(g, argb4(a, 230, 230, 255), sx, sy, sz, sz);
        }
    }

    // shooting star (night idle act)
    if sc.act == "star" {
        let el = t - sc.act_start;
        if (0.0..=0.65).contains(&el) {
            let p = (el / 0.65) as f32;
            let hx = sc.star_x + p * 96.0;
            let hy = 3.0 + p * 11.0;
            let fade = if p < 0.12 {
                p / 0.12
            } else if p > 0.82 {
                (1.0 - p) / 0.18
            } else {
                1.0
            };
            // fading 13 px diagonal tail
            for k in 1..=13 {
                let frac = 1.0 - (k as f32) / 14.0;
                let a = (235.0 * frac * fade) as u8;
                let tx = hx - (k as f32) * 1.1;
                let ty = hy - (k as f32) * 0.22;
                fill_rect_color(g, argb4(a, 225, 238, 255), tx, ty, 1.0, 1.0);
            }
            // bright head
            let ha = (255.0 * fade) as u8;
            fill_rect_color(g, argb4(ha, 255, 252, 220), hx, hy, 2.0, 2.0);
        }
    }

    // pose
    let ox = sc.mx as f32;
    let mut hop = 0.0f32;
    let mut arms = "side";
    let mut eyes = "open";
    let mut edx = 0.0f32;
    let mut edy = 0.0f32;
    let mut walk_legs = false;
    let mut legs = true;
    let blush = sc.hover || since_pet < 2.0;
    let mut prop: Option<&str> = None;
    let mut yawn_mouth: u8 = 0;
    let mut blow_mouth = false;
    let mut wish_sparkle = false;

    match sc.act.as_str() {
        "sleep" => {
            arms = "tuck";
            eyes = "closed";
            legs = false;
        }
        "focus" => {
            arms = "side";
            eyes = "open";
        }
        "run" => {
            walk_legs = true;
            edx = (sc.dir as f32) * 2.0;
            hop = (((t * 8.0) as i32) % 2) as f32;
        }
        "walk" | "butterfly" => {
            walk_legs = true;
            edx = (sc.dir as f32) * 2.0;
            hop = (((t * 5.0) as i32) % 2) as f32;
        }
        "think" => {
            edx = 2.0;
            edy = -1.0;
            hop = if sc.focus {
                0.0
            } else if (t * 4.0).sin() > 0.0 {
                1.0
            } else {
                0.0
            };
        }
        "wait" => {
            arms = "up";
            hop = ((t * 7.0).sin().abs() as f32) * 7.0;
        }
        "cheer" => {
            arms = "up";
            eyes = "happy";
            hop = ((t * 6.0).sin().abs() * 6.0 * (1.0 - since_done / 3.5).max(0.0)) as f32;
        }
        "wave" => {
            arms = if ((t * 5.0) as i32) % 2 == 0 {
                "waveL"
            } else {
                "waveR"
            };
            eyes = "happy";
        }
        "stretch" => {
            arms = "up";
            eyes = "closed";
            hop = -1.0;
        }
        "yawn" => {
            let el = t - sc.act_start;
            if el < 1.3 {
                hop = 1.0;
                eyes = "happy";
                yawn_mouth = if el > 0.08 && el < 1.25 { 2 } else { 1 };
            } else {
                eyes = "closed";
                arms = "tuck";
            }
        }
        "bubbles" => {
            prop = Some("wand");
            edx = 2.0;
            if t - sc.act_start < 2.6 {
                blow_mouth = true;
            }
        }
        "star" => {
            let el = t - sc.act_start;
            if el < 0.95 {
                edy = -1.5;
                let p = (el / 0.65).min(1.0) as f32;
                let sx = sc.star_x + p * 96.0;
                edx = clamp_f32((sx as f64 - (sc.mx + (SW as f64) / 2.0)) / 30.0, -2.0, 2.0);
            } else {
                eyes = "closed";
                arms = "tuck";
                wish_sparkle = true;
            }
        }
        "tea" => {
            prop = Some("tea");
            let sip = (t - sc.act_start) % 3.2 > 2.2;
            if sip {
                eyes = "closed";
                prop = Some("sip");
            }
        }
        "book" => {
            prop = Some("book");
            edy = 2.0;
            edx = ((t * 1.5).sin() as f32) * 1.5;
        }
        "look" => {
            edx = ((t * 0.9).sin() as f32) * 2.0;
        }
        _ => {}
    }

    if matches!(sc.act.as_str(), "stand" | "tea" | "look") && sc.has_mouse {
        edx = clamp_f32((sc.mouse_x as f64 - (sc.mx + (SW as f64) / 2.0)) / 60.0, -2.0, 2.0);
        edy = if sc.mouse_y < 0.0 { -1.0 } else { 0.0 };
    }
    if sc.act == "butterfly" {
        edx = if (sc.bf_x as f64) > sc.mx + (SW as f64) / 2.0 {
            2.0
        } else {
            -2.0
        };
        edy = -1.0;
    }
    if since_pet < 0.8 {
        hop = hop.max(((since_pet * 8.0).sin().abs() as f32) * 4.0);
    }
    if since_pet < 2.0 {
        eyes = "happy";
    }
    if eyes == "open" && sc.act != "sleep" && (t % 4.3) < 0.13 {
        eyes = "closed";
    }

    let sf = S as f32;
    let base_y = (h - 7 * S - 5) as f32;
    let sleep_off = if sc.act == "sleep" {
        sf + if (t * 2.2).sin() > 0.0 { 1.0 } else { 0.0 }
    } else {
        0.0
    };
    let oy = base_y - hop + sleep_off;

    // shadow
    {
        let alpha = (70 - (hop as i32) * 6).max(20) as u8;
        let sh = solid_brush(argb4(alpha, 0, 0, 0));
        let sw = (SW as f32) - 8.0 - hop * 2.0;
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        GdipFillEllipse(
            g,
            sh as *mut GpBrush,
            ox + ((SW as f32) - sw) / 2.0,
            (h - 6) as f32,
            sw,
            4.0,
        );
        GdipSetSmoothingMode(g, SmoothingModeNone);
        GdipDeleteBrush(sh as *mut GpBrush);
    }

    // mascot body, arms, legs, eyes, blush, sweat, prop
    let bb = solid_brush(argb(255, BODY));
    let lb = solid_brush(argb(255, LEG));
    let eb = solid_brush(argb(255, EYE));

    px(g, bb, ox, oy, 3.0, 0.0, 8.0, 6.0);
    let hl = solid_brush(argb(255, BODY.mix(22)));
    px(g, hl, ox, oy, 3.0, 0.0, 8.0, 0.34);
    GdipDeleteBrush(hl as *mut GpBrush);

    match arms {
        "up" => {
            px(g, bb, ox, oy, 1.0, -1.0, 1.0, 2.0);
            px(g, bb, ox, oy, 2.0, 1.0, 1.0, 1.0);
            px(g, bb, ox, oy, 12.0, -1.0, 1.0, 2.0);
            px(g, bb, ox, oy, 11.0, 1.0, 1.0, 1.0);
        }
        "waveL" => {
            px(g, bb, ox, oy, 1.0, -1.0, 1.0, 2.0);
            px(g, bb, ox, oy, 2.0, 1.0, 1.0, 1.0);
            px(g, bb, ox, oy, 11.0, 2.0, 2.0, 2.0);
        }
        "waveR" => {
            px(g, bb, ox, oy, 0.0, 0.0, 1.0, 2.0);
            px(g, bb, ox, oy, 1.0, 1.0, 2.0, 1.0);
            px(g, bb, ox, oy, 11.0, 2.0, 2.0, 2.0);
        }
        "tuck" => {
            px(g, bb, ox, oy, 2.0, 3.0, 1.0, 2.0);
            px(g, bb, ox, oy, 11.0, 3.0, 1.0, 2.0);
        }
        _ => {
            px(g, bb, ox, oy, 1.0, 2.0, 2.0, 2.0);
            px(g, bb, ox, oy, 11.0, 2.0, 2.0, 2.0);
        }
    }

    if legs {
        let rate = if sc.act == "run" { 10.0 } else { 6.0 };
        let alt = walk_legs && (((t * rate) as i32) % 2 == 0);
        let cols: [f32; 4] = if alt {
            [4.0, 6.0, 7.0, 9.0]
        } else {
            [3.0, 5.0, 8.0, 10.0]
        };
        for c in cols {
            px(g, lb, ox, oy, c, 6.0, 1.0, 1.0);
        }
    }

    for c in [5.0f32, 8.0f32] {
        let x = ox + c * sf + edx;
        let y = oy + sf + edy;
        if eyes == "closed" {
            GdipFillRectangle(g, eb as *mut GpBrush, x - 1.0, oy + 2.0 * sf, sf + 2.0, 2.0);
        } else if eyes == "happy" {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            let mut pen: *mut GpPen = null_mut();
            GdipCreatePen1(argb(255, EYE), 1.8, UnitWorld, &mut pen);
            let pts = [
                PointF { X: x - 1.0, Y: y + 5.0 },
                PointF { X: x + 1.5, Y: y + 2.0 },
                PointF { X: x + 4.0, Y: y + 5.0 },
            ];
            GdipDrawLines(g, pen, pts.as_ptr(), 3);
            GdipDeletePen(pen);
            GdipSetSmoothingMode(g, SmoothingModeNone);
        } else {
            GdipFillRectangle(g, eb as *mut GpBrush, x, y, sf, 2.0 * sf);
            fill_rect_color(g, argb4(200, 255, 255, 255), x + 1.0, y, 1.0, 1.0);
        }
    }

    if yawn_mouth > 0 {
        let (mw, mh, my) = if yawn_mouth == 2 {
            (5.0f32, 6.0f32, oy + 10.5)
        } else {
            (3.0f32, 3.0f32, oy + 11.5)
        };
        let mx_c = ox + 7.0 * sf - mw / 2.0;
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        GdipFillEllipse(g, eb as *mut GpBrush, mx_c, my, mw, mh);
        if yawn_mouth == 2 {
            let tg = solid_brush(argb4(255, 165, 82, 82));
            GdipFillEllipse(g, tg as *mut GpBrush, mx_c + 1.0, my + 3.0, 3.0, 2.0);
            GdipDeleteBrush(tg as *mut GpBrush);
        }
        GdipSetSmoothingMode(g, SmoothingModeNone);
    } else if blow_mouth {
        GdipFillRectangle(g, eb as *mut GpBrush, ox + 7.5 * sf, oy + 3.7 * sf, 2.0, 2.0);
    }

    if blush {
        let pb = solid_brush(argb4(160, 250, 150, 150));
        px(g, pb, ox, oy, 4.0, 3.3, 1.0, 0.6);
        px(g, pb, ox, oy, 9.0, 3.3, 1.0, 0.6);
        GdipDeleteBrush(pb as *mut GpBrush);
    }

    if sc.focus {
        draw_headphones(g, ox, oy);
    }

    if sc.q.as_ref().is_some_and(|q| q.su >= 90) && sc.act != "sleep" {
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        let d = solid_brush(argb4(255, 130, 190, 245));
        GdipFillEllipse(
            g,
            d as *mut GpBrush,
            ox + 11.0 * sf + 1.0,
            oy - 3.0 + ((t % 1.4) as f32) * 4.0,
            4.0,
            6.0,
        );
        GdipDeleteBrush(d as *mut GpBrush);
        GdipSetSmoothingMode(g, SmoothingModeNone);
    }

    draw_prop(g, prop, ox, oy, t);

    GdipDeleteBrush(bb as *mut GpBrush);
    GdipDeleteBrush(lb as *mut GpBrush);
    GdipDeleteBrush(eb as *mut GpBrush);

    if wish_sparkle {
        let pulse = 0.65 + 0.35 * ((t * 6.0).sin() as f32);
        let a = (255.0 * pulse) as u8;
        let sx = ox + 7.0 * sf;
        let sy = oy - 6.0;
        // crisp pixel 4-point star + tiny companion sparkle (✨)
        fill_rect_color(g, argb4(a, 255, 228, 110), sx, sy - 2.0, 1.0, 5.0);
        fill_rect_color(g, argb4(a, 255, 228, 110), sx - 2.0, sy, 5.0, 1.0);
        fill_rect_color(g, argb4(a, 255, 255, 230), sx, sy, 1.0, 1.0);
        let a2 = (200.0 * (1.2 - pulse).clamp(0.3, 1.0)) as u8;
        fill_rect_color(g, argb4(a2, 255, 235, 150), sx + 4.0, sy - 3.0, 1.0, 3.0);
        fill_rect_color(g, argb4(a2, 255, 235, 150), sx + 3.0, sy - 2.0, 3.0, 1.0);
    }

    if sc.act == "butterfly" {
        draw_butterfly(g, sc.bf_x, sc.bf_y, t);
    }

    // zzz
    if sc.act == "sleep" {
        for i in 0..3 {
            let ph = (t / 2.4 + (i as f64) / 3.0) % 1.0;
            let zf = create_font(res.fam_ui, 6.5 + (ph as f32) * 4.0, FontStyleBold);
            let zb = solid_brush(argb4((220.0 * (1.0 - ph)) as u8, 200, 200, 235));
            draw_str(
                g,
                "z",
                zf,
                zb,
                ox + 11.0 * sf + (ph as f32) * 18.0,
                oy - 2.0 - (ph as f32) * 14.0,
                res.fmt_default,
            );
            GdipDeleteBrush(zb as *mut GpBrush);
            GdipDeleteFont(zf);
        }
    }

    if sc.act == "wait" {
        let yb = solid_brush(argb4(255, 250, 200, 70));
        draw_str(g, "!", res.f_bang, yb, ox + 13.0 * sf, oy - 9.0, res.fmt_default);
        GdipDeleteBrush(yb as *mut GpBrush);
    }

    // particles
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    for p in &sc.parts {
        let ratio = (p.life / p.max).clamp(0.0, 1.0);
        match p.kind {
            PartKind::Char(ch) => {
                let a = (255.0 * (ratio * 1.6).min(1.0)) as u8;
                let pb = solid_brush(argb(a, p.c));
                let pf = if (p.size - 8.0).abs() < 0.01 {
                    res.f_heart
                } else {
                    create_font(res.fam_sym, p.size, FontStyleRegular)
                };
                draw_str(g, ch, pf, pb, p.x, p.y, res.fmt_default);
                if pf != res.f_heart {
                    GdipDeleteFont(pf);
                }
                GdipDeleteBrush(pb as *mut GpBrush);
            }
            PartKind::Rect => {
                let a = (255.0 * (ratio * 1.6).min(1.0)) as u8;
                let pb = solid_brush(argb(a, p.c));
                let extra_h = (((p.life * 10.0) as i32) % 2) as f32;
                GdipFillRectangle(g, pb as *mut GpBrush, p.x, p.y, p.size, p.size + extra_h);
                GdipDeleteBrush(pb as *mut GpBrush);
            }
            PartKind::Bubble => {
                let a = (195.0 * (ratio * 2.2).min(1.0)) as u8;
                let fill_b = solid_brush(argb(a / 6, p.c));
                GdipFillEllipse(g, fill_b as *mut GpBrush, p.x, p.y, p.size, p.size);
                GdipDeleteBrush(fill_b as *mut GpBrush);
                let mut pen: *mut GpPen = null_mut();
                GdipCreatePen1(argb(a, p.c), 1.0, UnitWorld, &mut pen);
                GdipDrawEllipse(g, pen, p.x, p.y, p.size, p.size);
                GdipDeletePen(pen);
                // specular highlight pixel
                fill_rect_color(
                    g,
                    argb4(a, 255, 255, 255),
                    p.x + 1.0,
                    p.y + 1.0,
                    1.0,
                    1.0,
                );
            }
            PartKind::Pop => {
                GdipSetSmoothingMode(g, SmoothingModeNone);
                let a = (230.0 * ratio) as u8;
                let expand = p.size * (0.45 + 0.45 * (1.0 - ratio));
                let cx = p.x + p.size / 2.0;
                let cy = p.y + p.size / 2.0;
                let col = argb(a, p.c);
                fill_rect_color(g, col, cx - expand, cy - expand, 1.0, 1.0);
                fill_rect_color(g, col, cx + expand, cy - expand, 1.0, 1.0);
                fill_rect_color(g, col, cx - expand, cy + expand, 1.0, 1.0);
                fill_rect_color(g, col, cx + expand, cy + expand, 1.0, 1.0);
                GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            }
        }
    }
    GdipSetSmoothingMode(g, SmoothingModeNone);

    // speech bubble
    let mut text = sc.say.clone();
    let mut spin = false;
    let mut fill = Rgb::new(238, 236, 232);
    let ink = Rgb::new(40, 34, 30);
    if sc.state == "think" {
        let words = think_words();
        text = Some(format!("{}…", words[((t / 4.0) as usize) % words.len()]));
        spin = true;
    } else if sc.state == "tool" {
        text = Some(tool_text(&sc.detail).to_string());
        spin = true;
    } else if sc.state == "wait" {
        text = Some(lang::t("Waiting for you!", "Seni bekliyor!").to_string());
        fill = Rgb::new(250, 205, 80);
    } else if sc.state == "done" && sc.say.is_none() {
        text = Some(lang::t("Done ✓", "Bitti ✓").to_string());
    }
    if (sc.state == "think" || sc.state == "tool") && sc.busy > 1 {
        if let Some(ref mut s) = text {
            s.push_str(&format!("  ×{}", sc.busy));
        }
    }
    if let Some(ref txt) = text {
        draw_bubble(g, sc, txt, spin, fill, ink, ox, h, t, res);
    }

    draw_quota(g, sc, bg, res);
}

unsafe fn draw_prop(g: *mut GpGraphics, prop: Option<&str>, ox: f32, oy: f32, t: f64) {
    let Some(prop) = prop else { return };
    let sf = S as f32;
    if prop == "tea" || prop == "sip" {
        let cx = if prop == "sip" { 10.2 } else { 11.5 };
        let cy = if prop == "sip" { 1.6 } else { 2.6 };
        let cup = solid_brush(argb4(255, 240, 240, 240));
        let tea = solid_brush(argb4(255, 150, 70, 40));
        px(g, cup, ox, oy, cx, cy, 2.0, 1.6);
        GdipFillRectangle(
            g,
            cup as *mut GpBrush,
            ox + (cx + 2.0) * sf,
            oy + (cy + 0.3) * sf,
            2.0,
            sf,
        );
        px(g, tea, ox, oy, cx + 0.2, cy, 1.6, 0.35);
        GdipDeleteBrush(cup as *mut GpBrush);
        GdipDeleteBrush(tea as *mut GpBrush);

        for i in 0..2 {
            let ph = (t * 0.8 + (i as f64) * 0.5) % 1.0;
            let a = (150.0 * (1.0 - ph)) as u8;
            fill_rect_color(
                g,
                argb4(a, 220, 220, 220),
                ox + (cx + 0.5 + (i as f32) * 0.8) * sf + ((ph * 6.0 + (i as f64)).sin() as f32) * 1.5,
                oy + cy * sf - 3.0 - (ph as f32) * 9.0,
                1.0,
                2.0,
            );
        }
    } else if prop == "book" {
        let cover = solid_brush(argb4(255, 80, 120, 200));
        let page = solid_brush(argb4(255, 245, 240, 225));
        let line = solid_brush(argb4(255, 150, 150, 150));
        px(g, cover, ox, oy, 3.5, 3.0, 7.0, 2.6);
        px(g, page, ox, oy, 3.9, 3.2, 3.0, 2.1);
        px(g, page, ox, oy, 7.1, 3.2, 3.0, 2.1);
        for i in 0..3 {
            let ly = oy + 3.6 * sf + (i * 2) as f32;
            GdipFillRectangle(g, line as *mut GpBrush, ox + 4.3 * sf, ly, 6.0, 1.0);
            GdipFillRectangle(g, line as *mut GpBrush, ox + 7.5 * sf, ly, 6.0, 1.0);
        }
        if (t % 5.0) < 0.3 {
            px(g, page, ox, oy, 6.2, 2.6, 1.0, 2.5);
        }
        GdipDeleteBrush(cover as *mut GpBrush);
        GdipDeleteBrush(page as *mut GpBrush);
        GdipDeleteBrush(line as *mut GpBrush);
    } else if prop == "wand" {
        // tiny 2 px stick + ring held at right side
        let sx = ox + 12.6 * sf;
        let sy = oy + 1.6 * sf;
        fill_rect_color(g, argb4(255, 165, 175, 195), sx, sy + 4.0, 2.0, 7.0);
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        let mut pen: *mut GpPen = null_mut();
        GdipCreatePen1(argb4(255, 185, 220, 250), 1.0, UnitWorld, &mut pen);
        GdipDrawEllipse(g, pen, sx - 1.5, sy - 0.5, 5.0, 5.0);
        GdipDeletePen(pen);
        GdipSetSmoothingMode(g, SmoothingModeNone);
    }
}

unsafe fn draw_headphones(g: *mut GpGraphics, ox: f32, oy: f32) {
    let band = argb4(255, 72, 76, 84);
    let hi = argb4(255, 114, 120, 130);
    let pad = argb4(255, 44, 46, 52);
    // 2 px band across the top of the head + side stems
    fill_rect_color(g, band, ox + 8.0, oy - 3.0, 26.0, 2.0);
    fill_rect_color(g, hi, ox + 11.0, oy - 3.0, 20.0, 1.0);
    fill_rect_color(g, band, ox + 7.0, oy - 1.0, 2.0, 5.0);
    fill_rect_color(g, band, ox + 33.0, oy - 1.0, 2.0, 5.0);
    // left ear cup
    fill_rect_color(g, band, ox + 6.0, oy + 3.0, 2.0, 8.0);
    fill_rect_color(g, pad, ox + 8.0, oy + 4.0, 1.0, 6.0);
    fill_rect_color(g, hi, ox + 6.0, oy + 5.0, 1.0, 4.0);
    // right ear cup
    fill_rect_color(g, band, ox + 34.0, oy + 3.0, 2.0, 8.0);
    fill_rect_color(g, pad, ox + 33.0, oy + 4.0, 1.0, 6.0);
    fill_rect_color(g, hi, ox + 35.0, oy + 5.0, 1.0, 4.0);
}

unsafe fn draw_butterfly(g: *mut GpGraphics, x: f32, y: f32, t: f64) {
    let up = ((t * 10.0) as i32) % 2 == 0;
    let wy = y - if up { 4.0 } else { 1.0 };
    let wh = if up { 4.0 } else { 2.0 };
    fill_rect_color(g, argb4(255, 250, 190, 80), x - 4.0, wy, 4.0, wh);
    fill_rect_color(g, argb4(255, 235, 120, 160), x + 1.0, wy, 4.0, wh);
    fill_rect_color(g, argb4(255, 60, 40, 30), x, y - 2.0, 1.0, 4.0);
}

unsafe fn draw_bubble(
    g: *mut GpGraphics,
    sc: &Scene,
    text: &str,
    spin: bool,
    fill: Rgb,
    ink: Rgb,
    ox: f32,
    h: i32,
    t: f64,
    res: &DrawRes,
) {
    let tw = measure_str_w(g, text, res.f_bubble, res.fmt_default);
    let sp = if spin { 14.0 } else { 0.0 };
    let bw = tw + sp + 10.0;
    let bh = 20.0;
    let by = (h as f32) / 2.0 - bh / 2.0 - 1.0;
    let mut bx = ox + (SW as f32) + 9.0;
    let mut left = false;
    if bx + bw > (sc.width - sc.panel() - 6) as f32 {
        bx = ox - 9.0 - bw;
        left = true;
    }

    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    let fb = solid_brush(argb(255, fill));
    let path = round_path(bx, by, bw, bh, 7.0);
    GdipFillPath(g, fb as *mut GpBrush, path);
    let tyy = by + bh / 2.0;
    let tail = if left {
        [
            PointF { X: bx + bw - 1.0, Y: tyy - 4.0 },
            PointF { X: bx + bw + 5.0, Y: tyy + 2.0 },
            PointF { X: bx + bw - 1.0, Y: tyy + 3.0 },
        ]
    } else {
        [
            PointF { X: bx + 1.0, Y: tyy - 4.0 },
            PointF { X: bx - 5.0, Y: tyy + 2.0 },
            PointF { X: bx + 1.0, Y: tyy + 3.0 },
        ]
    };
    GdipFillPolygon2(g, fb as *mut GpBrush, tail.as_ptr(), 3);
    GdipDeletePath(path);
    GdipDeleteBrush(fb as *mut GpBrush);
    GdipSetSmoothingMode(g, SmoothingModeNone);

    if spin {
        let ch = SPIN[((t * 8.0) as usize) % SPIN.len()];
        let mut sbuf = [0u8; 4];
        let sstr = ch.encode_utf8(&mut sbuf);
        let ob = solid_brush(argb(255, BODY));
        draw_str(g, sstr, res.f_spin, ob, bx + 3.0, by + bh / 2.0, res.fmt_mid);
        GdipDeleteBrush(ob as *mut GpBrush);
    }
    let ib = solid_brush(argb(255, ink));
    draw_str(g, text, res.f_bubble, ib, bx + 4.0 + sp, by + bh / 2.0, res.fmt_mid);
    GdipDeleteBrush(ib as *mut GpBrush);
}

unsafe fn draw_quota(g: *mut GpGraphics, sc: &mut Scene, bg: Rgb, res: &DrawRes) {
    let now_t = sc.t;
    sc.drops.retain(|d| now_t - d.at <= 6.0);

    let cw = 184.0f32;
    let gap = 6.0f32;
    let mut x = (sc.width as f32) - 4.0 - cw;
    draw_card(
        g,
        sc,
        bg,
        0,
        sc.q.as_ref(),
        x,
        4.0,
        cw,
        (sc.height - 8) as f32,
        sc.refreshing,
        res,
    );
    if sc.extra.is_some() && sc.vis > 0.01 {
        let w = (cw + gap) * ease(sc.vis);
        x -= w;
        let mut st = 0u32;
        GdipSaveGraphics(g, &mut st);
        GdipSetClipRect(
            g,
            x,
            0.0,
            (w - gap + 1.0).max(0.0),
            sc.height as f32,
            CombineModeReplace,
        );
        draw_card(
            g,
            sc,
            bg,
            1,
            sc.extra.as_ref(),
            x,
            4.0,
            cw,
            (sc.height - 8) as f32,
            sc.extra_refreshing,
            res,
        );
        GdipRestoreGraphics(g, st);
    }
}

fn lerp_rgb(a: Rgb, b: Rgb, f: f32) -> Rgb {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * f).round() as u8;
    Rgb::new(m(a.r, b.r), m(a.g, b.g), m(a.b, b.b))
}

/// Card logo centered at (cx, cy): Perch's tiny mascot (card 0) or Gemini's sparkle (others).
unsafe fn draw_logo(g: *mut GpGraphics, card: usize, cx: f32, cy: f32, stale: bool, card_bg: Rgb) {
    if card == 0 {
        // The big mascot scaled down to a 10x7 cell grid at 2 px per cell (20x14 px), filled rects only,
        // no anti-aliasing. Stale = colors faded toward the card.
        //   .BBBBBBBB.
        //   .BBEBBEBB.
        //   BBBEBBEBBB
        //   BBBBBBBBBB
        //   .BBBBBBBB.
        //   .BBBBBBBB.
        //   .L.L..L.L.
        GdipSetSmoothingMode(g, SmoothingModeNone);
        let f = |c: Rgb| if stale { lerp_rgb(c, card_bg, 0.45) } else { c };
        let (bb, lb, eb) = (
            solid_brush(argb(255, f(BODY))),
            solid_brush(argb(255, f(LEG))),
            solid_brush(argb(255, f(EYE))),
        );
        let (x, y) = (cx.round() - 10.0, cy.round() - 7.0);
        let r = |b: *mut GpSolidFill, col: f32, row: f32, w: f32, h: f32| {
            GdipFillRectangle(g, b as *mut GpBrush, x + col * 2.0, y + row * 2.0, w * 2.0, h * 2.0)
        };
        r(bb, 1.0, 0.0, 8.0, 6.0); // body
        r(bb, 0.0, 2.0, 10.0, 2.0); // arms
        for col in [1.0f32, 3.0, 6.0, 8.0] {
            r(lb, col, 6.0, 1.0, 1.0); // legs, in two pairs like the big mascot
        }
        r(eb, 3.0, 1.0, 1.0, 2.0); // eyes
        r(eb, 6.0, 1.0, 1.0, 2.0);
        for b in [bb, lb, eb] {
            GdipDeleteBrush(b as *mut GpBrush);
        }
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    } else {
        // four-point sparkle, concave sides, blue core with glowing top-right / bottom-left tips
        let r = 8.5f32;
        let a = if stale { 140 } else { 255 };
        let mut p: *mut GpPath = null_mut();
        GdipCreatePath(FillModeAlternate, &mut p);
        let tips = [(0.0f32, -r), (r, 0.0), (0.0, r), (-r, 0.0), (0.0, -r)];
        for w in tips.windows(2) {
            let ((x0, y0), (x3, y3)) = (w[0], w[1]);
            // control points hug the tip tangents, pinching the waist toward the center
            let (c1, c2) = if x0 == 0.0 {
                ((x0 + 0.08 * r * x3.signum(), y0 * 0.5), (x3 * 0.5, y3 + 0.08 * r * y0.signum()))
            } else {
                ((x0 * 0.5, y0 + 0.08 * r * y3.signum()), (x3 + 0.08 * r * x0.signum(), y3 * 0.5))
            };
            GdipAddPathBezier(
                p, cx + x0, cy + y0, cx + c1.0, cy + c1.1, cx + c2.0, cy + c2.1, cx + x3, cy + y3,
            );
        }
        GdipClosePathFigure(p);
        let gr = r * 0.6; // gradient fits inside the star so the glow lands on its arms
        let rect = RectF { X: cx - gr, Y: cy - gr, Width: 2.0 * gr, Height: 2.0 * gr };
        let mut lg: *mut GpLineGradient = null_mut();
        GdipCreateLineBrushFromRect(
            &rect,
            argb4(a, 210, 150, 235),
            argb4(a, 140, 205, 250),
            LinearGradientModeBackwardDiagonal,
            WrapModeTileFlipXY,
            &mut lg,
        );
        // blue core, a soft glow toward the top-right (pink-violet) and bottom-left (light cyan) tips
        let cols = [
            argb4(a, 210, 150, 235),
            argb4(a, 110, 155, 250),
            argb4(a, 110, 155, 250),
            argb4(a, 140, 205, 250),
        ];
        let pos = [0.0f32, 0.45, 0.55, 1.0];
        GdipSetLinePresetBlend(lg, cols.as_ptr(), pos.as_ptr(), 4);
        GdipFillPath(g, lg as *mut GpBrush, p);
        GdipDeleteBrush(lg as *mut GpBrush);
        GdipDeletePath(p);
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_card(
    g: *mut GpGraphics,
    sc: &Scene,
    bg: Rgb,
    card: usize,
    q: Option<&Quota>,
    rx: f32,
    ry: f32,
    rw: f32,
    rh: f32,
    busy: bool,
    res: &DrawRes,
) {
    let h = sc.height;
    let r_right = rx + rw;

    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    {
        let path = round_path(rx, ry, rw, rh, 6.0);
        let cb = solid_brush(argb(255, bg.mix(14)));
        let mut pen: *mut GpPen = null_mut();
        GdipCreatePen1(argb(255, bg.mix(30)), 1.0, UnitWorld, &mut pen);
        GdipFillPath(g, cb as *mut GpBrush, path);
        GdipDrawPath(g, pen, path);
        GdipDeletePen(pen);
        GdipDeleteBrush(cb as *mut GpBrush);
        GdipDeletePath(path);
    }

    let max_age = if card == 0 { 20.0 * 60.0 } else { 40.0 * 60.0 };
    let stale = q.is_none_or(|qq| qq.age() > max_age);
    // refreshing: the logo hops 0..2 px
    let hop = if busy { -((2.0 * (sc.t * 6.0).sin().abs()).round() as f32) } else { 0.0 };
    draw_logo(g, card, rx + 13.0, ((h as f32) / 2.0).round() + hop, stale, bg.mix(14));

    let dim = solid_brush(argb4(255, 150, 150, 150));
    let fg = solid_brush(argb4(255, 236, 236, 236));
    let track = solid_brush(argb(255, bg.mix(38)));

    for i in 0..2 {
        let y = ((h as f32) / 2.0 + if i == 0 { -7.0 } else { 7.0 }).round();
        let lbl = if i == 0 {
            lang::t("5h", "5s")
        } else {
            lang::t("wk", "hf")
        };
        draw_str(g, lbl, res.f_label, dim, rx + 25.0, y, res.fmt_mid);

        let used = match q {
            None => -1,
            // the window has reset since the reading: it is full again until the next read confirms it
            Some(qq) if qq.row_reset(i) => 0,
            Some(qq) => {
                if i == 0 { qq.su } else { qq.wu }
            }
        };
        let bx = rx + 45.0;
        let by = y - 2.5;
        let bw = 42.0f32;
        let bh = 5.0f32;
        let b_right = bx + bw;

        let drop_b = sc.drops.iter().find(|d| d.card == card && d.row == i);
        let bp = round_path(bx, by, bw, bh, 2.5);
        GdipFillPath(g, track as *mut GpBrush, bp);

        let left = 100 - used;
        // displayed fill (%), tweened from the old value over 0.6 s (ease-out) after a change
        let mut left_f = left as f32;
        if let Some(db) = drop_b {
            let p = (((sc.t - db.at) / 0.6) as f32).clamp(0.0, 1.0);
            if used >= 0 && p < 1.0 {
                let old = (left + db.amount).clamp(0, 100) as f32;
                left_f = old + (left as f32 - old) * (1.0 - (1.0 - p) * (1.0 - p) * (1.0 - p));
            }
        }
        if used >= 0 && left_f > 0.0 {
            let c = if stale {
                Rgb::new(128, 128, 128)
            } else if used < 60 {
                Rgb::new(108, 191, 108)
            } else if used < 85 {
                Rgb::new(232, 172, 74)
            } else {
                Rgb::new(230, 104, 88)
            };

            let mut clip_st = 0u32;
            GdipSaveGraphics(g, &mut clip_st);
            GdipSetClipPath(g, bp, CombineModeIntersect);

            let grad_rect = RectF {
                X: bx - 1.0,
                Y: by,
                Width: bw + 2.0,
                Height: bh,
            };
            let mut lg: *mut GpLineGradient = null_mut();
            GdipCreateLineBrushFromRect(
                &grad_rect,
                argb(255, c.mix(40)),
                argb(255, c),
                LinearGradientModeHorizontal,
                WrapModeTile,
                &mut lg,
            );
            // at least a bar-height dot while anything is left (0 < left < 100)
            let fill_w = if left_f >= 100.0 { bw } else { (bw * left_f / 100.0).max(bh) };
            GdipFillRectangle(g, lg as *mut GpBrush, bx, by, fill_w, bh);
            GdipDeleteBrush(lg as *mut GpBrush);

            if left >= 100 && !stale {
                let ph = (((sc.t * 0.45 + (card as f64) * 0.3 + (i as f64) * 0.15) % 1.0) as f32)
                    * 1.6
                    - 0.3;
                let sh_rect = RectF {
                    X: bx + ph * bw - 8.0,
                    Y: by,
                    Width: 16.0,
                    Height: bh,
                };
                let mut sb: *mut GpLineGradient = null_mut();
                GdipCreateLineBrushFromRect(
                    &sh_rect,
                    argb4(0, 255, 255, 255),
                    argb4(0, 255, 255, 255),
                    LinearGradientModeHorizontal,
                    WrapModeTile,
                    &mut sb,
                );
                let cols = [
                    argb4(0, 255, 255, 255),
                    argb4(170, 255, 255, 255),
                    argb4(0, 255, 255, 255),
                ];
                let pos = [0.0f32, 0.5, 1.0];
                GdipSetLinePresetBlend(sb, cols.as_ptr(), pos.as_ptr(), 3);
                GdipFillRectangle(g, sb as *mut GpBrush, sh_rect.X, sh_rect.Y, sh_rect.Width, sh_rect.Height);
                GdipDeleteBrush(sb as *mut GpBrush);
            }

            if let Some(db) = drop_b {
                let age = sc.t - db.at;
                if age < 1.2 {
                    let a = (200.0 * (1.0 - age / 1.2)) as u8;
                    fill_rect_color(g, argb4(a, 255, 255, 255), bx, by, bw, bh);
                }
            }

            GdipRestoreGraphics(g, clip_st);
        }

        if busy {
            // indeterminate shimmer: 14 px soft highlight sweeping the whole track (0.9 s, row 2 trails by 0.15 s)
            let p = (((sc.t - (i as f64) * 0.15) / 0.9).rem_euclid(1.0)) as f32;
            let sx = bx - 14.0 + p * (bw + 14.0);
            let mut clip_st = 0u32;
            GdipSaveGraphics(g, &mut clip_st);
            GdipSetClipPath(g, bp, CombineModeIntersect);
            let sh_rect = RectF { X: sx, Y: by, Width: 14.0, Height: bh };
            let mut sb: *mut GpLineGradient = null_mut();
            GdipCreateLineBrushFromRect(
                &sh_rect,
                argb4(0, 255, 255, 255),
                argb4(0, 255, 255, 255),
                LinearGradientModeHorizontal,
                WrapModeTile,
                &mut sb,
            );
            let cols = [
                argb4(0, 255, 255, 255),
                argb4(110, 255, 255, 255),
                argb4(0, 255, 255, 255),
            ];
            let pos = [0.0f32, 0.5, 1.0];
            GdipSetLinePresetBlend(sb, cols.as_ptr(), pos.as_ptr(), 3);
            GdipFillRectangle(g, sb as *mut GpBrush, sh_rect.X, sh_rect.Y, sh_rect.Width, sh_rect.Height);
            GdipDeleteBrush(sb as *mut GpBrush);
            GdipRestoreGraphics(g, clip_st);
        }
        GdipDeletePath(bp);

        let cd = match q {
            None => String::new(),
            Some(qq) => quota::left_text(if i == 0 { &qq.sr } else { &qq.wr }, qq.at),
        };
        if !cd.is_empty() && drop_b.is_none_or(|db| sc.t - db.at >= 3.5) {
            draw_str(g, &cd, res.f_cd, dim, b_right + 6.0, y, res.fmt_mid);
        }

        let s = if used < 0 {
            if busy && q.is_none() {
                "…".to_string()
            } else {
                "—".to_string()
            }
        } else {
            lang::pct(100 - used)
        };

        let dc = if drop_b.is_some_and(|db| db.amount < 0) {
            Rgb::new(120, 210, 120)
        } else {
            Rgb::new(245, 120, 100)
        };
        // percent text: delta color fading back to its normal color over the badge's 3.5 s
        let mut drop_brush: *mut GpSolidFill = null_mut();
        let pb = if let Some(db) = drop_b {
            let base = if stale { Rgb::new(150, 150, 150) } else { Rgb::new(236, 236, 236) };
            let f = (((sc.t - db.at) / 3.5) as f32).clamp(0.0, 1.0);
            drop_brush = solid_brush(argb(255, lerp_rgb(dc, base, f)));
            drop_brush
        } else if stale {
            dim
        } else {
            fg
        };
        draw_str(g, &s, res.f_pct, pb, r_right - 6.0, y, res.fmt_right);

        if let Some(db) = drop_b {
            let age = sc.t - db.at;
            if age < 3.5 {
                let pw = measure_str_w(g, &s, res.f_pct, res.fmt_default);
                let a = (255.0 * (1.0 - age / 3.5)) as u8;
                let d_br = solid_brush(argb(a, dc));
                let delta = format!(
                    "{}{}",
                    if db.amount > 0 { "−" } else { "+" },
                    db.amount.abs()
                );
                draw_str(
                    g,
                    &delta,
                    res.f_cd,
                    d_br,
                    r_right - 6.0 - pw - 1.0,
                    y - (age as f32) * 3.0,
                    res.fmt_right,
                );
                GdipDeleteBrush(d_br as *mut GpBrush);
            }
            if !drop_brush.is_null() {
                GdipDeleteBrush(drop_brush as *mut GpBrush);
            }
        }
    }

    GdipDeleteBrush(dim as *mut GpBrush);
    GdipDeleteBrush(fg as *mut GpBrush);
    GdipDeleteBrush(track as *mut GpBrush);
    GdipSetSmoothingMode(g, SmoothingModeNone);
}

pub fn render_shots(exe_dir: &Path, out_path: &str, busy: bool) -> i32 {
    let _gdip = GdipGuard::start();
    let res = DrawRes::new();
    let names = [
        "sleep", "tea", "book", "butterfly", "wave", "think", "tool", "wait", "done", "pet",
        "yawn", "bubbles", "star", "focus",
    ];
    let w = 920i32;
    let h = 40i32;
    let q = Quota::load(exe_dir);

    unsafe {
        let mut bmp: *mut GpBitmap = null_mut();
        if GdipCreateBitmapFromScan0(
            w,
            h * (names.len() as i32),
            0,
            PIXEL_FORMAT_32BPP_ARGB,
            null(),
            &mut bmp,
        ) != 0
            || bmp.is_null()
        {
            return 1;
        }
        let mut g: *mut GpGraphics = null_mut();
        if GdipGetImageGraphicsContext(bmp as *mut GpImage, &mut g) != 0 || g.is_null() {
            GdipDisposeImage(bmp as *mut GpImage);
            return 1;
        }

        for (i, &n) in names.iter().enumerate() {
            let mut sc = Scene::new(w, 3);
            sc.q = q.clone();
            sc.extra = Quota::load_extras(exe_dir);
            sc.night_override = Some(n == "sleep" || n == "star");
            let mx = (120 + (i as i32) * 25) as f64;
            sc.mx = mx;
            sc.tx = mx;

            if n == "focus" {
                sc.set_focus(true);
            }
            if matches!(n, "think" | "tool" | "wait" | "done" | "sleep") {
                sc.set_state(n, if n == "tool" { "Edit" } else { "" });
            } else {
                sc.set_state("idle", "");
            }
            sc.busy = if n == "tool" { 2 } else { 1 };
            for _ in 0..10 {
                sc.step(0.04);
            }
            if matches!(
                n,
                "tea" | "book" | "butterfly" | "wave" | "yawn" | "bubbles" | "star"
            ) {
                let dur = match n {
                    "yawn" => 1.5,
                    "bubbles" => 4.0,
                    "star" => 2.4,
                    _ => 20.0,
                };
                sc.force_act(n, dur);
            }
            if n == "pet" {
                sc.pet();
                sc.hover = true;
            }
            if n == "tea" {
                sc.drop_badge(0, 0, 2);
                sc.drop_badge(1, 1, 3);
            }
            if n == "book" || busy {
                sc.show_extra(20.0);
            }
            let steps = match n {
                "butterfly" => 40,
                "bubbles" => 45,
                "done" | "yawn" => 12,
                "star" => 10,
                // drop badges settle (tween done) before the shot
                "tea" => 16,
                _ => 8,
            };
            for _ in 0..steps {
                sc.step(0.04);
            }
            if busy {
                // both cards refreshing; t where the logo hop and the shimmer sweep are mid-way
                sc.refreshing = true;
                sc.extra_refreshing = true;
                sc.t = 1.309;
            }

            let mut container = 0u32;
            GdipBeginContainer2(g, &mut container);
            GdipTranslateWorldTransform(g, 0.0, (h * (i as i32)) as f32, MatrixOrderPrepend);
            GdipSetClipRect(g, 0.0, 0.0, w as f32, h as f32, CombineModeReplace);
            draw_scene(g, &mut sc, Rgb::new(32, 32, 32), &res);
            GdipEndContainer(g, container);
        }

        let out_w = to_wide(out_path);
        let status = GdipSaveImageToFile(bmp as *mut GpImage, out_w.as_ptr(), &PNG_CLSID, null());
        GdipDeleteGraphics(g);
        GdipDisposeImage(bmp as *mut GpImage);
        if status == 0 { 0 } else { 1 }
    }
}
