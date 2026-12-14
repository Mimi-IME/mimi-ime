/// Logical dimensions used by the native candidate popup renderer.
///
/// SHM pool slots reserve the maximum height, while individual wl_buffers are
/// created at the exact candidate-list height so the compositor sees tight
/// popup surface bounds.
pub const POPUP_WIDTH: u32 = 420;
pub const POPUP_MAX_HEIGHT: u32 = 336;
pub const MAX_VISIBLE_CANDIDATES: usize = 8;

pub const OUTER_PADDING: f32 = 10.0;
pub const ROW_HEIGHT: f32 = 38.0;
pub const ROW_RADIUS: f32 = 9.0;
pub const POPUP_RADIUS: f32 = 14.0;
pub const TEXT_LEFT: f32 = 22.0;
pub const TEXT_TOP: f32 = 1.0;
pub const FONT_SIZE: f32 = 16.0;
pub const LINE_HEIGHT: f32 = 36.0;

pub fn content_height(candidate_count: usize) -> f32 {
    let rows = candidate_count.min(MAX_VISIBLE_CANDIDATES) as f32;
    OUTER_PADDING * 2.0 + rows * ROW_HEIGHT
}

pub fn row_top(index: usize) -> f32 {
    OUTER_PADDING + index as f32 * ROW_HEIGHT
}
