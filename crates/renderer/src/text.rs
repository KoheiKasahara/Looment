//! Offline Windows GDI text rendering for title slides and photo overlays.
//!
//! Renders antialiased grayscale text masks via a memory DC and composites them
//! onto RGB8 frames in Rust, requiring no external fonts or extra crates.

use std::{ffi::c_void, mem::size_of, ptr::null_mut};

use crate::{Error, SlideTheme, TitleSlide};

const BI_RGB: u32 = 0;
const DIB_RGB_COLORS: u32 = 0;
const BLACKNESS: u32 = 0x0000_0042;
const TRANSPARENT: i32 = 1;
const DEFAULT_CHARSET: u32 = 1;
const OUT_TT_PRECIS: u32 = 4;
const CLIP_DEFAULT_PRECIS: u32 = 0;
const ANTIALIASED_QUALITY: u32 = 4;
const DEFAULT_PITCH: u32 = 0;
const FW_NORMAL: i32 = 400;
const FW_SEMIBOLD: i32 = 600;
const FW_BOLD: i32 = 700;

const DT_CENTER: u32 = 0x0000_0001;
const DT_WORDBREAK: u32 = 0x0000_0010;
const DT_CALCRECT: u32 = 0x0000_0400;
const DT_NOPREFIX: u32 = 0x0000_0800;
const DT_SINGLELINE: u32 = 0x0000_0020;
const DT_VCENTER: u32 = 0x0000_0004;

type Hdc = *mut c_void;
type Hgdiobj = *mut c_void;
type Hbitmap = *mut c_void;
type Hfont = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct BitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[repr(C)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 1],
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(hdc: Hdc) -> Hdc;
    fn DeleteDC(hdc: Hdc) -> i32;
    fn CreateDIBSection(
        hdc: Hdc,
        pbmi: *const BitmapInfo,
        usage: u32,
        ppv_bits: *mut *mut c_void,
        h_section: *mut c_void,
        offset: u32,
    ) -> Hbitmap;
    fn PatBlt(hdc: Hdc, x: i32, y: i32, cx: i32, cy: i32, op: u32) -> i32;
    fn GetDIBits(
        hdc: Hdc,
        hbm: Hbitmap,
        start: u32,
        lines: u32,
        output: *mut c_void,
        pbmi: *mut BitmapInfo,
        usage: u32,
    ) -> i32;
    fn SelectObject(hdc: Hdc, h: Hgdiobj) -> Hgdiobj;
    fn DeleteObject(ho: Hgdiobj) -> i32;
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike_out: u32,
        char_set: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_and_family: u32,
        face_name: *const u16,
    ) -> Hfont;
    fn SetBkMode(hdc: Hdc, mode: i32) -> i32;
    fn SetTextColor(hdc: Hdc, color: u32) -> u32;
    fn GdiFlush() -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn DrawTextW(
        hdc: Hdc,
        lpch_text: *const u16,
        cch_text: i32,
        lprc: *mut Rect,
        format: u32,
    ) -> i32;
}

struct OwnedDc(Hdc);
impl Drop for OwnedDc {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                DeleteDC(self.0);
            }
        }
    }
}

struct OwnedObj(Hgdiobj);
impl Drop for OwnedObj {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                DeleteObject(self.0);
            }
        }
    }
}

struct MaskSurface {
    width: u32,
    height: u32,
    alpha: Vec<u8>,
}

fn wide_nul(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Render a wrapped or single-line text block into a tightly-sized grayscale
/// alpha mask using Windows GDI antialiased font rendering.
fn rasterize_text(
    text: &str,
    font_px: i32,
    weight: i32,
    max_width: u32,
    flags: u32,
) -> Result<MaskSurface, Error> {
    let trimmed = text.trim();
    if trimmed.is_empty() || max_width == 0 {
        return Ok(MaskSurface {
            width: 0,
            height: 0,
            alpha: Vec::new(),
        });
    }
    let wide_text: Vec<u16> = trimmed.encode_utf16().collect();
    let text_len = i32::try_from(wide_text.len()).map_err(|_| Error::InvalidVideo)?;
    // Account for the 8px padding on either side before lossless GDI conversion.
    if max_width > (i32::MAX as u32) - 16 {
        return Err(Error::InvalidVideo);
    }
    let face = wide_nul("Yu Gothic UI");

    unsafe {
        let dc = OwnedDc(CreateCompatibleDC(null_mut()));
        if dc.0.is_null() {
            return Err(Error::InvalidVideo);
        }
        let font = OwnedObj(CreateFontW(
            -font_px,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_TT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            DEFAULT_PITCH,
            face.as_ptr(),
        ));
        if font.0.is_null() {
            return Err(Error::InvalidVideo);
        }
        let prev_font = SelectObject(dc.0, font.0);
        if prev_font.is_null() {
            return Err(Error::InvalidVideo);
        }

        let mut measure = Rect {
            left: 0,
            top: 0,
            right: max_width as i32,
            bottom: 0,
        };
        let measured_height = DrawTextW(
            dc.0,
            wide_text.as_ptr(),
            text_len,
            &mut measure,
            flags | DT_CALCRECT | DT_NOPREFIX,
        );
        if measured_height <= 0 {
            SelectObject(dc.0, prev_font);
            return Err(Error::InvalidVideo);
        }
        let pad_x = 8_u32;
        let pad_y = 6_u32;
        let width =
            ((measure.right - measure.left).max(1) as u32 + pad_x * 2).min(max_width + pad_x * 2);
        let height =
            ((measure.bottom - measure.top).max(measured_height) as u32 + pad_y * 2).min(2048);

        let mut info = BitmapInfo {
            header: BitmapInfoHeader {
                bi_size: size_of::<BitmapInfoHeader>() as u32,
                bi_width: width as i32,
                bi_height: -(height as i32), // top-down DIB
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: BI_RGB,
                bi_size_image: 0,
                bi_x_pels_per_meter: 0,
                bi_y_pels_per_meter: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            colors: [0],
        };
        let mut unused_bits: *mut c_void = null_mut();
        let bitmap = OwnedObj(CreateDIBSection(
            dc.0,
            &info,
            DIB_RGB_COLORS,
            &mut unused_bits,
            null_mut(),
            0,
        ));
        if bitmap.0.is_null() {
            SelectObject(dc.0, prev_font);
            return Err(Error::InvalidVideo);
        }
        let prev_bmp = SelectObject(dc.0, bitmap.0);
        if prev_bmp.is_null() {
            SelectObject(dc.0, prev_font);
            return Err(Error::InvalidVideo);
        }
        if PatBlt(dc.0, 0, 0, width as i32, height as i32, BLACKNESS) == 0 {
            SelectObject(dc.0, prev_bmp);
            SelectObject(dc.0, prev_font);
            return Err(Error::InvalidVideo);
        }

        SetBkMode(dc.0, TRANSPARENT);
        SetTextColor(dc.0, 0x00FF_FFFF);
        let mut draw_rect = Rect {
            left: pad_x as i32,
            top: pad_y as i32,
            right: (width - pad_x) as i32,
            bottom: (height - pad_y) as i32,
        };
        DrawTextW(
            dc.0,
            wide_text.as_ptr(),
            text_len,
            &mut draw_rect,
            flags | DT_NOPREFIX,
        );
        GdiFlush();
        // GetDIBits requires the bitmap not to be selected into a DC. Ask
        // GDI to copy a 32-bpp top-down image into Rust-owned memory, rather
        // than reading or writing the native DIB section's raw bits pointer.
        let bitmap_detached = !SelectObject(dc.0, prev_bmp).is_null();
        SelectObject(dc.0, prev_font);
        if !bitmap_detached {
            return Err(Error::InvalidVideo);
        }
        let pixels = (width as usize)
            .checked_mul(height as usize)
            .ok_or(Error::InvalidVideo)?;
        let byte_count = pixels.checked_mul(4).ok_or(Error::InvalidVideo)?;
        let mut raw = Vec::<u8>::new();
        raw.try_reserve_exact(byte_count)
            .map_err(|_| Error::InvalidVideo)?;
        raw.resize(byte_count, 0);
        let copied = GetDIBits(
            dc.0,
            bitmap.0,
            0,
            height,
            raw.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        if copied != height as i32 {
            return Err(Error::InvalidVideo);
        }
        let mut alpha = Vec::with_capacity(pixels);
        for pixel in raw.chunks_exact(4) {
            // Antialiased white text on black yields B==G==R intensity.
            let intensity = pixel[0].max(pixel[1]).max(pixel[2]);
            alpha.push(intensity);
        }

        Ok(MaskSurface {
            width,
            height,
            alpha,
        })
    }
}

struct ThemePalette {
    top: [u8; 3],
    bottom: [u8; 3],
    title: [u8; 3],
    subtitle: [u8; 3],
    accent: [u8; 3],
}

fn palette(theme: SlideTheme) -> ThemePalette {
    match theme {
        SlideTheme::Dark => ThemePalette {
            top: [28, 34, 38],
            bottom: [15, 19, 22],
            title: [248, 246, 242],
            subtitle: [197, 204, 200],
            accent: [127, 168, 140],
        },
        SlideTheme::Warm => ThemePalette {
            top: [247, 242, 232],
            bottom: [233, 223, 206],
            title: [38, 36, 32],
            subtitle: [98, 90, 80],
            accent: [75, 122, 94],
        },
        SlideTheme::Forest => ThemePalette {
            top: [32, 54, 42],
            bottom: [18, 34, 25],
            title: [247, 250, 248],
            subtitle: [184, 206, 192],
            accent: [134, 184, 152],
        },
        SlideTheme::PhotoBlur => ThemePalette {
            top: [28, 34, 38],
            bottom: [15, 19, 22],
            title: [255, 255, 255],
            subtitle: [228, 232, 230],
            accent: [164, 214, 180],
        },
    }
}

/// Render a full-frame opening, ending, or chapter title slide into an RGB8 buffer.
#[cfg(test)]
pub(crate) fn render_title_slide(
    slide: &TitleSlide,
    dimensions: (u32, u32),
) -> Result<Vec<u8>, Error> {
    render_title_slide_with_backdrop(slide, dimensions, None)
}

/// Render a title slide, optionally using a blurred & darkened photo backdrop
/// when `slide.theme == SlideTheme::PhotoBlur`.
pub(crate) fn render_title_slide_with_backdrop(
    slide: &TitleSlide,
    (width, height): (u32, u32),
    backdrop_rgb: Option<&[u8]>,
) -> Result<Vec<u8>, Error> {
    let colors = palette(slide.theme);
    let use_photo = slide.theme == SlideTheme::PhotoBlur && backdrop_rgb.is_some();
    let mut rgb = if let (SlideTheme::PhotoBlur, Some(raw)) = (slide.theme, backdrop_rgb)
        && raw.len() == width as usize * height as usize * 3
    {
        let img =
            image::RgbImage::from_raw(width, height, raw.to_vec()).ok_or(Error::InvalidVideo)?;
        looment_images::blur_backdrop_rgb(&img, (width, height)).into_raw()
    } else {
        let mut buf = vec![0_u8; width as usize * height as usize * 3];
        let denom = height.saturating_sub(1).max(1);
        for y in 0..height {
            let r = lerp_u8(colors.top[0], colors.bottom[0], y, denom);
            let g = lerp_u8(colors.top[1], colors.bottom[1], y, denom);
            let b = lerp_u8(colors.top[2], colors.bottom[2], y, denom);
            let row =
                &mut buf[y as usize * width as usize * 3..(y as usize + 1) * width as usize * 3];
            for px in row.chunks_exact_mut(3) {
                px[0] = r;
                px[1] = g;
                px[2] = b;
            }
        }
        buf
    };

    let portrait = height > width;
    let margin_x = (width as f32 * 0.10) as u32;
    let max_text_w = width.saturating_sub(margin_x * 2).max(64);
    let title_px = if portrait { 68 } else { 84 };
    let subtitle_px = if portrait { 36 } else { 42 };

    let title_mask = rasterize_text(
        &slide.title,
        title_px,
        FW_BOLD,
        max_text_w,
        DT_CENTER | DT_WORDBREAK,
    )?;
    let subtitle_mask = if slide.subtitle.trim().is_empty() {
        None
    } else {
        Some(rasterize_text(
            &slide.subtitle,
            subtitle_px,
            FW_NORMAL,
            max_text_w,
            DT_CENTER | DT_WORDBREAK,
        )?)
    };

    let bar_w = if portrait { 110_u32 } else { 140_u32 };
    let bar_h = 4_u32;
    let gap_above_bar = 28_u32;
    let gap_below_bar = 28_u32;

    let total_h = title_mask.height
        + gap_above_bar
        + bar_h
        + subtitle_mask
            .as_ref()
            .map_or(0, |sub| gap_below_bar + sub.height);
    let mut cursor_y = height.saturating_sub(total_h) / 2;

    let title_x = width.saturating_sub(title_mask.width) / 2;
    if use_photo {
        blend_mask(
            &mut rgb,
            (width, height),
            &title_mask,
            title_x as i32 + 3,
            cursor_y as i32 + 3,
            [0, 0, 0],
            180,
        );
    }
    blend_mask(
        &mut rgb,
        (width, height),
        &title_mask,
        title_x as i32,
        cursor_y as i32,
        colors.title,
        255,
    );
    cursor_y += title_mask.height + gap_above_bar;

    let bar_x = width.saturating_sub(bar_w) / 2;
    fill_rect_alpha(
        &mut rgb,
        (width, height),
        bar_x,
        cursor_y,
        bar_w,
        bar_h,
        colors.accent,
        230,
    );
    cursor_y += bar_h + gap_below_bar;

    if let Some(sub) = &subtitle_mask {
        let sub_x = width.saturating_sub(sub.width) / 2;
        if use_photo {
            blend_mask(
                &mut rgb,
                (width, height),
                sub,
                sub_x as i32 + 2,
                cursor_y as i32 + 2,
                [0, 0, 0],
                160,
            );
        }
        blend_mask(
            &mut rgb,
            (width, height),
            sub,
            sub_x as i32,
            cursor_y as i32,
            colors.subtitle,
            255,
        );
    }

    Ok(rgb)
}

/// Draw optional per-photo caption and capture date onto an RGB8 photo frame.
pub(crate) fn overlay_photo_text(
    rgb: &mut [u8],
    (width, height): (u32, u32),
    caption: Option<&str>,
    capture_label: Option<&str>,
) -> Result<(), Error> {
    let caption = caption.map(str::trim).filter(|s| !s.is_empty());
    let capture_label = capture_label.map(str::trim).filter(|s| !s.is_empty());
    if caption.is_none() && capture_label.is_none() {
        return Ok(());
    }

    let portrait = height > width;

    if let Some(text) = caption {
        let font_px = if portrait { 40 } else { 44 };
        let max_w = (width as f32 * 0.84) as u32;
        let mask = rasterize_text(text, font_px, FW_SEMIBOLD, max_w, DT_CENTER | DT_WORDBREAK)?;
        let bottom_margin = if portrait { 72_u32 } else { 46_u32 };
        let band_height = (mask.height + bottom_margin + 72).min(height / 3);
        let band_start = height.saturating_sub(band_height);
        for y in band_start..height {
            let progress = (y - band_start) as f32 / band_height.max(1) as f32;
            // Smooth ease-in bottom scrim up to ~64% black opacity.
            let alpha = (progress * progress * 165.0) as u8;
            if alpha == 0 {
                continue;
            }
            let row =
                &mut rgb[y as usize * width as usize * 3..(y as usize + 1) * width as usize * 3];
            let inv = 255 - u32::from(alpha);
            for px in row.chunks_exact_mut(3) {
                px[0] = ((u32::from(px[0]) * inv) / 255) as u8;
                px[1] = ((u32::from(px[1]) * inv) / 255) as u8;
                px[2] = ((u32::from(px[2]) * inv) / 255) as u8;
            }
        }
        let x = width.saturating_sub(mask.width) / 2;
        let y = height.saturating_sub(mask.height + bottom_margin);
        // Subtle drop shadow for crisp legibility on bright photos.
        blend_mask(
            rgb,
            (width, height),
            &mask,
            x as i32 + 2,
            y as i32 + 2,
            [0, 0, 0],
            190,
        );
        blend_mask(
            rgb,
            (width, height),
            &mask,
            x as i32,
            y as i32,
            [255, 255, 255],
            255,
        );
    }

    if let Some(date_text) = capture_label {
        let font_px = if portrait { 28 } else { 30 };
        let mask = rasterize_text(
            date_text,
            font_px,
            FW_SEMIBOLD,
            width / 2,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER,
        )?;
        let pad_x = 16_u32;
        let pad_y = 8_u32;
        let pill_w = mask.width + pad_x * 2;
        let pill_h = mask.height + pad_y * 2;
        let edge_margin = if portrait { 36_u32 } else { 32_u32 };
        let pill_x = width.saturating_sub(pill_w + edge_margin);
        // Place at top-right when a bottom caption is present so they never overlap.
        let pill_y = if caption.is_some() {
            edge_margin
        } else {
            height.saturating_sub(pill_h + edge_margin)
        };
        fill_rounded_rect_alpha(
            rgb,
            (width, height),
            pill_x,
            pill_y,
            pill_w,
            pill_h,
            10,
            [18, 22, 20],
            150,
        );
        blend_mask(
            rgb,
            (width, height),
            &mask,
            (pill_x + pad_x) as i32,
            (pill_y + pad_y) as i32,
            [248, 250, 248],
            245,
        );
    }

    Ok(())
}

/// Overlay a bold cover title and optional subtitle over a photo frame with a
/// smooth dark bottom gradient scrim for clean legibility on any photo.
pub(crate) fn overlay_cover_title(
    rgb: &mut [u8],
    (width, height): (u32, u32),
    title: &str,
    subtitle: &str,
) -> Result<(), Error> {
    let title = title.trim();
    let subtitle = subtitle.trim();
    if title.is_empty() && subtitle.is_empty() {
        return Ok(());
    }

    let portrait = height > width;
    let margin_x = (width as f32 * 0.08) as u32;
    let max_text_w = width.saturating_sub(margin_x * 2).max(64);
    let title_px = if portrait { 62 } else { 76 };
    let subtitle_px = if portrait { 32 } else { 38 };

    let title_mask = if title.is_empty() {
        None
    } else {
        Some(rasterize_text(
            title,
            title_px,
            FW_BOLD,
            max_text_w,
            DT_CENTER | DT_WORDBREAK,
        )?)
    };
    let subtitle_mask = if subtitle.is_empty() {
        None
    } else {
        Some(rasterize_text(
            subtitle,
            subtitle_px,
            FW_SEMIBOLD,
            max_text_w,
            DT_CENTER | DT_WORDBREAK,
        )?)
    };

    let bar_w = if portrait { 96_u32 } else { 128_u32 };
    let bar_h = 4_u32;
    let gap = 18_u32;
    let bottom_margin = if portrait { 110_u32 } else { 72_u32 };

    let mut block_h = 0_u32;
    if let Some(t) = &title_mask {
        block_h += t.height;
    }
    if title_mask.is_some() && subtitle_mask.is_some() {
        block_h += gap + bar_h + gap;
    }
    if let Some(s) = &subtitle_mask {
        block_h += s.height;
    }

    let band_height = (block_h + bottom_margin + 180).min((height * 60) / 100);
    let band_start = height.saturating_sub(band_height);
    for y in band_start..height {
        let progress = (y - band_start) as f32 / band_height.max(1) as f32;
        let alpha = (progress * progress * 195.0) as u8;
        if alpha == 0 {
            continue;
        }
        let row = &mut rgb[y as usize * width as usize * 3..(y as usize + 1) * width as usize * 3];
        let inv = 255 - u32::from(alpha);
        for px in row.chunks_exact_mut(3) {
            px[0] = ((u32::from(px[0]) * inv) / 255) as u8;
            px[1] = ((u32::from(px[1]) * inv) / 255) as u8;
            px[2] = ((u32::from(px[2]) * inv) / 255) as u8;
        }
    }

    let mut cursor_y = height.saturating_sub(block_h + bottom_margin);
    if let Some(t) = &title_mask {
        let tx = width.saturating_sub(t.width) / 2;
        blend_mask(
            rgb,
            (width, height),
            t,
            tx as i32 + 3,
            cursor_y as i32 + 3,
            [0, 0, 0],
            200,
        );
        blend_mask(
            rgb,
            (width, height),
            t,
            tx as i32,
            cursor_y as i32,
            [255, 255, 255],
            255,
        );
        cursor_y += t.height;
    }
    if title_mask.is_some() && subtitle_mask.is_some() {
        cursor_y += gap;
        let bar_x = width.saturating_sub(bar_w) / 2;
        fill_rect_alpha(
            rgb,
            (width, height),
            bar_x,
            cursor_y,
            bar_w,
            bar_h,
            [164, 214, 180],
            235,
        );
        cursor_y += bar_h + gap;
    }
    if let Some(s) = &subtitle_mask {
        let sx = width.saturating_sub(s.width) / 2;
        blend_mask(
            rgb,
            (width, height),
            s,
            sx as i32 + 2,
            cursor_y as i32 + 2,
            [0, 0, 0],
            180,
        );
        blend_mask(
            rgb,
            (width, height),
            s,
            sx as i32,
            cursor_y as i32,
            [236, 240, 238],
            250,
        );
    }

    Ok(())
}

fn lerp_u8(a: u8, b: u8, num: u32, denom: u32) -> u8 {
    let a = i32::from(a);
    let b = i32::from(b);
    (a + ((b - a) * num as i32) / denom as i32).clamp(0, 255) as u8
}

fn blend_pixel(dst: &mut [u8], color: [u8; 3], alpha: u8) {
    let a = u32::from(alpha);
    let inv = 255 - a;
    dst[0] = ((u32::from(dst[0]) * inv + u32::from(color[0]) * a + 127) / 255) as u8;
    dst[1] = ((u32::from(dst[1]) * inv + u32::from(color[1]) * a + 127) / 255) as u8;
    dst[2] = ((u32::from(dst[2]) * inv + u32::from(color[2]) * a + 127) / 255) as u8;
}

fn blend_mask(
    rgb: &mut [u8],
    (width, height): (u32, u32),
    mask: &MaskSurface,
    origin_x: i32,
    origin_y: i32,
    color: [u8; 3],
    opacity: u8,
) {
    for my in 0..mask.height {
        let dy = origin_y + my as i32;
        if dy < 0 || dy >= height as i32 {
            continue;
        }
        let dst_row = dy as usize * width as usize * 3;
        let src_row = my as usize * mask.width as usize;
        for mx in 0..mask.width {
            let raw_alpha = mask.alpha[src_row + mx as usize];
            if raw_alpha == 0 {
                continue;
            }
            let dx = origin_x + mx as i32;
            if dx < 0 || dx >= width as i32 {
                continue;
            }
            let alpha = ((u32::from(raw_alpha) * u32::from(opacity) + 127) / 255) as u8;
            let idx = dst_row + dx as usize * 3;
            blend_pixel(&mut rgb[idx..idx + 3], color, alpha);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_rect_alpha(
    rgb: &mut [u8],
    (width, height): (u32, u32),
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    color: [u8; 3],
    alpha: u8,
) {
    let x_end = (x + w).min(width);
    let y_end = (y + h).min(height);
    for py in y..y_end {
        let row = py as usize * width as usize * 3;
        for px in x..x_end {
            let idx = row + px as usize * 3;
            blend_pixel(&mut rgb[idx..idx + 3], color, alpha);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_rounded_rect_alpha(
    rgb: &mut [u8],
    (width, height): (u32, u32),
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    radius: u32,
    color: [u8; 3],
    alpha: u8,
) {
    let r = radius.min(w / 2).min(h / 2) as i32;
    let r_sq = r * r;
    let x_end = (x + w).min(width);
    let y_end = (y + h).min(height);
    for py in y..y_end {
        let ly = (py - y) as i32;
        let row = py as usize * width as usize * 3;
        for px in x..x_end {
            let lx = (px - x) as i32;
            let dx = if lx < r {
                r - lx
            } else if lx >= w as i32 - r {
                lx - (w as i32 - r - 1)
            } else {
                0
            };
            let dy = if ly < r {
                r - ly
            } else if ly >= h as i32 - r {
                ly - (h as i32 - r - 1)
            } else {
                0
            };
            if dx * dx + dy * dy <= r_sq {
                let idx = row + px as usize * 3;
                blend_pixel(&mut rgb[idx..idx + 3], color, alpha);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_japanese_title_slides_for_all_themes_and_orientations() {
        for theme in [
            SlideTheme::Dark,
            SlideTheme::Warm,
            SlideTheme::Forest,
            SlideTheme::PhotoBlur,
        ] {
            let slide = TitleSlide {
                title: "2026年 夏の思い出".into(),
                subtitle: "家族で行った海と山の記録".into(),
                duration_ms: 3000,
                theme,
            };
            for dims in [(1920, 1080), (1080, 1920)] {
                let rgb = render_title_slide(&slide, dims).unwrap();
                assert_eq!(rgb.len(), dims.0 as usize * dims.1 as usize * 3);
                // Ensure text pixels actually differ from the background top/bottom colors.
                let colors = palette(theme);
                let has_text_pixels = rgb.chunks_exact(3).any(|px| {
                    let dr = (i32::from(px[0]) - i32::from(colors.title[0])).abs();
                    let dg = (i32::from(px[1]) - i32::from(colors.title[1])).abs();
                    let db = (i32::from(px[2]) - i32::from(colors.title[2])).abs();
                    dr + dg + db < 40
                });
                assert!(
                    has_text_pixels,
                    "expected title pixels for {theme:?} {dims:?}"
                );
            }
        }
    }

    #[test]
    fn reads_a_top_down_text_mask_with_a_clear_background() {
        let mask = rasterize_text("Travel 2026", 40, FW_BOLD, 320, DT_SINGLELINE).unwrap();
        let width = mask.width as usize;
        assert_eq!(mask.alpha.len(), width * mask.height as usize);
        assert!(mask.alpha[..width * 6].iter().all(|&alpha| alpha == 0));
        assert!(mask.alpha.iter().any(|&alpha| alpha > 200));
    }

    #[test]
    fn overlays_caption_and_capture_date_without_changing_plain_photos() {
        let dims = (640, 360);
        let plain = vec![120_u8; dims.0 as usize * dims.1 as usize * 3];
        let mut untouched = plain.clone();
        overlay_photo_text(&mut untouched, dims, None, None).unwrap();
        assert_eq!(untouched, plain);

        let mut overlaid = plain.clone();
        overlay_photo_text(
            &mut overlaid,
            dims,
            Some("はじめての海！"),
            Some("2026/07/19"),
        )
        .unwrap();
        assert_ne!(overlaid, plain);
        // Bright white text pixels should appear in both caption and date areas.
        assert!(
            overlaid
                .chunks_exact(3)
                .any(|px| px[0] > 230 && px[1] > 230 && px[2] > 230)
        );
    }
}
