/// RGBA theme colors. The first version uses a built-in dark theme; user
/// configurable TOML themes can be added without changing the renderer API.
#[derive(Debug, Clone, Copy)]
pub struct PopupTheme {
    pub background: [u8; 4],
    pub foreground: [u8; 4],
    pub selected_background: [u8; 4],
    pub selected_foreground: [u8; 4],
    pub border: [u8; 4],
    pub corner_radius: f32,
    pub row_radius: f32,
    pub font_size: f32,
}

impl Default for PopupTheme {
    fn default() -> Self {
        Self {
            background: [27, 29, 36, 246],
            foreground: [226, 229, 237, 255],
            selected_background: [74, 92, 133, 255],
            selected_foreground: [255, 255, 255, 255],
            border: [93, 100, 119, 180],
            corner_radius: 14.0,
            row_radius: 9.0,
            font_size: 16.0,
        }
    }
}
