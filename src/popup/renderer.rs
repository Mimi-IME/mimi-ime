use cosmic_text::{
    Attrs, Buffer, Color as TextColor, Family, FontSystem, Metrics, Shaping, SwashCache,
};
use tiny_skia::{FillRule, Paint, Path, PathBuilder, PixmapMut, Transform};

use crate::candidate::Candidate;

use super::{layout, theme::PopupTheme};

pub struct RenderOptions {
    pub selected_index: usize,
    pub highlight_top: f32,
    pub opacity: f32,
}

/// CPU renderer for the IME popup. It produces premultiplied RGBA bytes;
/// `PopupSurface` converts those bytes to the mandatory Wayland ARGB8888
/// little-endian memory layout before attaching the SHM buffer.
pub struct PopupRenderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
    theme: PopupTheme,
}

impl PopupRenderer {
    /// Construct once and retain for the whole input-method connection.
    /// Font discovery is intentionally not performed for every keystroke.
    pub fn new() -> Self {
        Self {
            font_system: FontSystem::new(),
            swash_cache: SwashCache::new(),
            theme: PopupTheme::default(),
        }
    }

    pub fn set_theme(&mut self, theme: PopupTheme) {
        self.theme = theme;
    }

    pub fn theme(&self) -> PopupTheme {
        self.theme
    }

    /// Render into a `width * height * 4` premultiplied RGBA buffer.
    pub fn render(
        &mut self,
        bytes: &mut [u8],
        width: u32,
        height: u32,
        candidates: &[Candidate],
        options: RenderOptions,
    ) -> bool {
        let Some(mut pixmap) = PixmapMut::from_bytes(bytes, width, height) else {
            return false;
        };
        pixmap.fill(tiny_skia::Color::TRANSPARENT);

        let rows = candidates.len().min(layout::MAX_VISIBLE_CANDIDATES);
        if rows == 0 || options.opacity <= 0.0 {
            return true;
        }

        let theme = self.theme;
        let card_height = layout::content_height(rows).min(height as f32);
        draw_rounded_rect(
            &mut pixmap,
            0.5,
            0.5,
            width as f32 - 1.0,
            card_height - 1.0,
            theme.corner_radius,
            with_opacity(theme.background, options.opacity),
        );

        let selected_top = options.highlight_top.clamp(
            layout::OUTER_PADDING,
            layout::OUTER_PADDING + rows.saturating_sub(1) as f32 * layout::ROW_HEIGHT,
        );
        draw_rounded_rect(
            &mut pixmap,
            7.0,
            selected_top + 1.0,
            width as f32 - 14.0,
            layout::ROW_HEIGHT - 2.0,
            theme.row_radius,
            with_opacity(theme.selected_background, options.opacity),
        );

        // Keep a very subtle one-pixel outline to visually separate the popup
        // from bright application backgrounds.
        draw_border(
            &mut pixmap,
            width as f32,
            card_height,
            theme.corner_radius,
            with_opacity(theme.border, options.opacity),
        );

        // cosmic-text reports glyph coverage in the callback color alpha.
        // Blend directly into tiny-skia's premultiplied RGBA byte buffer.
        let pixel_data = pixmap.data_mut();
        for (index, candidate) in candidates.iter().take(rows).enumerate() {
            let is_selected = index == options.selected_index;
            let color = if is_selected {
                theme.selected_foreground
            } else {
                theme.foreground
            };

            let mut buffer = Buffer::new(
                &mut self.font_system,
                Metrics::new(theme.font_size, layout::LINE_HEIGHT),
            );
            buffer.set_size(
                Some(width as f32 - layout::TEXT_LEFT - 18.0),
                Some(layout::ROW_HEIGHT),
            );
            buffer.set_text(
                &candidate.text,
                &Attrs::new().family(Family::SansSerif),
                Shaping::Advanced,
                None,
            );

            let origin_x = layout::TEXT_LEFT.round() as i32;
            let origin_y = (layout::row_top(index) + layout::TEXT_TOP).round() as i32;
            let text_color = TextColor::rgba(color[0], color[1], color[2], color[3]);
            buffer.draw(
                &mut self.font_system,
                &mut self.swash_cache,
                text_color,
                |x, y, glyph_width, glyph_height, glyph_color| {
                    blend_glyph_rect(
                        pixel_data,
                        width,
                        height,
                        origin_x + x,
                        origin_y + y,
                        glyph_width,
                        glyph_height,
                        glyph_color,
                        options.opacity,
                    );
                },
            );
        }

        true
    }
}

impl Default for PopupRenderer {
    fn default() -> Self {
        Self::new()
    }
}

fn with_opacity(mut color: [u8; 4], opacity: f32) -> [u8; 4] {
    color[3] = ((color[3] as f32) * opacity.clamp(0.0, 1.0)).round() as u8;
    color
}

fn rounded_rect_path(x: f32, y: f32, width: f32, height: f32, radius: f32) -> Option<Path> {
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let r = radius.max(0.0).min(width * 0.5).min(height * 0.5);
    let right = x + width;
    let bottom = y + height;

    let mut builder = PathBuilder::new();
    builder.move_to(x + r, y);
    builder.line_to(right - r, y);
    builder.quad_to(right, y, right, y + r);
    builder.line_to(right, bottom - r);
    builder.quad_to(right, bottom, right - r, bottom);
    builder.line_to(x + r, bottom);
    builder.quad_to(x, bottom, x, bottom - r);
    builder.line_to(x, y + r);
    builder.quad_to(x, y, x + r, y);
    builder.close();
    builder.finish()
}

fn draw_rounded_rect(
    pixmap: &mut PixmapMut<'_>,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
    color: [u8; 4],
) {
    let Some(path) = rounded_rect_path(x, y, width, height, radius) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color_rgba8(color[0], color[1], color[2], color[3]);
    paint.anti_alias = true;
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

fn draw_border(pixmap: &mut PixmapMut<'_>, width: f32, height: f32, radius: f32, color: [u8; 4]) {
    let Some(path) = rounded_rect_path(0.5, 0.5, width - 1.0, height - 1.0, radius) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color_rgba8(color[0], color[1], color[2], color[3]);
    paint.anti_alias = true;
    let stroke = tiny_skia::Stroke {
        width: 1.0,
        ..Default::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

#[allow(clippy::too_many_arguments)]
fn blend_glyph_rect(
    pixels: &mut [u8],
    surface_width: u32,
    surface_height: u32,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    color: TextColor,
    opacity: f32,
) {
    let mut alpha = ((color.a() as f32) * opacity.clamp(0.0, 1.0)).round() as u32;
    if alpha == 0 {
        return;
    }
    alpha = alpha.min(255);
    let inverse_alpha = 255 - alpha;
    let source = [
        (color.r() as u32 * alpha + 127) / 255,
        (color.g() as u32 * alpha + 127) / 255,
        (color.b() as u32 * alpha + 127) / 255,
    ];

    for row in 0..height as i32 {
        let py = y + row;
        if py < 0 || py >= surface_height as i32 {
            continue;
        }
        for column in 0..width as i32 {
            let px = x + column;
            if px < 0 || px >= surface_width as i32 {
                continue;
            }
            let offset = ((py as usize * surface_width as usize) + px as usize) * 4;
            if offset + 3 >= pixels.len() {
                continue;
            }
            for channel in 0..3 {
                let destination = pixels[offset + channel] as u32;
                pixels[offset + channel] =
                    (source[channel] + (destination * inverse_alpha + 127) / 255).min(255) as u8;
            }
            let destination_alpha = pixels[offset + 3] as u32;
            pixels[offset + 3] =
                (alpha + (destination_alpha * inverse_alpha + 127) / 255).min(255) as u8;
        }
    }
}
