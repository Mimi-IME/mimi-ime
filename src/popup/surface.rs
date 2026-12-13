use std::{
    fs::{self, File, OpenOptions},
    io,
    os::fd::AsFd,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use memmap2::{MmapMut, MmapOptions};
use wayland_client::{
    QueueHandle,
    protocol::{
        wl_buffer::WlBuffer,
        wl_callback::WlCallback,
        wl_compositor::WlCompositor,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_v2::ZwpInputMethodV2, zwp_input_popup_surface_v2::ZwpInputPopupSurfaceV2,
};

use crate::candidate::{Candidate, CandidateState};

use super::{
    animation::{Easing, ScalarAnimation},
    layout,
    renderer::PopupRenderer,
};

const BUFFER_COUNT: usize = 3;
const FADE_IN: Duration = Duration::from_millis(120);
const FADE_OUT: Duration = Duration::from_millis(100);
const HIGHLIGHT_DURATION: Duration = Duration::from_millis(120);

struct BufferSlot {
    proxy: WlBuffer,
    offset: usize,
    busy: bool,
    height: u32,
}

/// Owns one compositor-managed input-popup surface and its SHM buffers.
///
/// The compositor automatically makes this surface visible on input-method
/// activation and invisible on deactivation. Therefore this object should be
/// kept for the lifetime of the `zwp_input_method_v2` object, not recreated on
/// every focus change.
pub struct PopupSurface {
    surface: WlSurface,
    role: ZwpInputPopupSurfaceV2,
    _pool: WlShmPool,
    _file: File,
    mmap: MmapMut,
    buffers: Vec<BufferSlot>,
    frame_callback: Option<WlCallback>,
    frame_callback_id: Option<u64>,
    next_frame_id: u64,
    dirty: bool,
    visible: bool,
    pending_unmap: bool,
    displayed_candidates: Vec<Candidate>,
    selected_index: usize,
    target_height: u32,
    opacity: f32,
    opacity_animation: Option<ScalarAnimation>,
    highlight_y: f32,
    highlight_animation: Option<ScalarAnimation>,
}

impl PopupSurface {
    pub fn new<D>(
        compositor: &WlCompositor,
        shm: &WlShm,
        input_method: &ZwpInputMethodV2,
        qh: &QueueHandle<D>,
    ) -> io::Result<Self>
    where
        D: wayland_client::Dispatch<WlSurface, ()>
            + wayland_client::Dispatch<WlShmPool, ()>
            + wayland_client::Dispatch<WlBuffer, usize>
            + wayland_client::Dispatch<ZwpInputPopupSurfaceV2, ()>
            + 'static,
    {
        let width = layout::POPUP_WIDTH as usize;
        let height = layout::POPUP_MAX_HEIGHT as usize;
        let stride = width
            .checked_mul(4)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "popup stride overflow"))?;
        let frame_bytes = stride.checked_mul(height).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "popup frame size overflow")
        })?;
        let pool_bytes = frame_bytes.checked_mul(BUFFER_COUNT).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "popup SHM pool size overflow")
        })?;
        let pool_size = i32::try_from(pool_bytes).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "popup SHM pool exceeds Wayland limit",
            )
        })?;

        let file = create_shm_file(pool_bytes)?;
        // SAFETY: the file is created exclusively for this pool, sized before
        // mapping, and its pathname is unlinked immediately. Neither this
        // process nor another process truncates it while the mapping is alive.
        let mmap = unsafe { MmapOptions::new().len(pool_bytes).map_mut(&file)? };
        let pool = shm.create_pool(file.as_fd(), pool_size, qh, ());

        let mut buffers = Vec::with_capacity(BUFFER_COUNT);
        for index in 0..BUFFER_COUNT {
            let offset = frame_bytes * index;
            let offset_i32 = i32::try_from(offset).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, "popup SHM offset overflow")
            })?;
            let buffer = pool.create_buffer(
                offset_i32,
                layout::POPUP_WIDTH as i32,
                layout::POPUP_MAX_HEIGHT as i32,
                stride as i32,
                wl_shm::Format::Argb8888,
                qh,
                index,
            );
            buffers.push(BufferSlot {
                proxy: buffer,
                offset,
                busy: false,
                height: layout::POPUP_MAX_HEIGHT,
            });
        }

        let surface = compositor.create_surface(qh, ());
        let role = input_method.get_input_popup_surface(&surface, qh, ());

        Ok(Self {
            surface,
            role,
            _pool: pool,
            _file: file,
            mmap,
            buffers,
            frame_callback: None,
            frame_callback_id: None,
            next_frame_id: 1,
            dirty: false,
            visible: false,
            pending_unmap: false,
            displayed_candidates: Vec::new(),
            selected_index: 0,
            target_height: layout::POPUP_MAX_HEIGHT,
            opacity: 0.0,
            opacity_animation: None,
            highlight_y: layout::OUTER_PADDING,
            highlight_animation: None,
        })
    }

    /// Update visible suggestions. Empty results fade the previous popup out;
    /// a non-empty result fades it in and animates the selected-row highlight.
    pub fn update<D>(
        &mut self,
        candidate_state: &CandidateState,
        renderer: &mut PopupRenderer,
        qh: &QueueHandle<D>,
    ) where
        D: wayland_client::Dispatch<WlCallback, u64>
            + wayland_client::Dispatch<WlBuffer, usize>
            + 'static,
    {
        let now = Instant::now();
        let incoming = candidate_state.candidates();

        if incoming.is_empty() {
            if self.visible && !self.pending_unmap {
                let from = self.current_opacity(now);
                self.opacity = from;
                self.opacity_animation = Some(ScalarAnimation::new(
                    from,
                    0.0,
                    FADE_OUT,
                    Easing::EaseOutCubic,
                ));
                self.pending_unmap = true;
                self.dirty = true;
                self.render_if_possible(renderer, qh);
            }
            return;
        }

        let new_selected = candidate_state.selected_index().unwrap_or(0);
        if !self.visible {
            self.visible = true;
            self.pending_unmap = false;
            let from = self.current_opacity(now);
            self.opacity = from;
            self.opacity_animation = Some(ScalarAnimation::new(
                from,
                1.0,
                FADE_IN,
                Easing::EaseOutCubic,
            ));
            self.highlight_y = layout::row_top(new_selected);
        } else if self.pending_unmap {
            let from = self.current_opacity(now);
            self.opacity = from;
            self.opacity_animation = Some(ScalarAnimation::new(
                from,
                1.0,
                FADE_IN,
                Easing::EaseOutCubic,
            ));
            self.pending_unmap = false;
        }

        if new_selected != self.selected_index {
            let from = self.current_highlight_y(now);
            self.highlight_y = from;
            self.highlight_animation = Some(ScalarAnimation::new(
                from,
                layout::row_top(new_selected),
                HIGHLIGHT_DURATION,
                Easing::EaseInOutCubic,
            ));
        }

        self.selected_index = new_selected;
        self.displayed_candidates = incoming
            .iter()
            .take(layout::MAX_VISIBLE_CANDIDATES)
            .cloned()
            .collect();
        self.target_height = layout::content_height(self.displayed_candidates.len())
            .ceil()
            .clamp(1.0, layout::POPUP_MAX_HEIGHT as f32) as u32;
        self.resize_idle_buffers(qh);
        self.dirty = true;
        self.render_if_possible(renderer, qh);
    }

    /// Immediately detach the current buffer when the input method is
    /// deactivated. The compositor also hides input-popup surfaces while
    /// inactive; detaching prevents stale candidates flashing on next activate.
    pub fn hide_immediately(&mut self) {
        self.surface.attach(None, 0, 0);
        self.surface.commit();
        self.frame_callback.take();
        self.frame_callback_id = None;
        self.visible = false;
        self.pending_unmap = false;
        self.displayed_candidates.clear();
        self.opacity = 0.0;
        self.opacity_animation = None;
        self.highlight_animation = None;
        self.highlight_y = layout::OUTER_PADDING;
        self.dirty = false;
    }

    pub fn on_frame<D>(
        &mut self,
        callback_id: u64,
        renderer: &mut PopupRenderer,
        qh: &QueueHandle<D>,
    ) where
        D: wayland_client::Dispatch<WlCallback, u64> + 'static,
    {
        // Ignore a callback queued before an immediate hide/reset.
        if self.frame_callback_id != Some(callback_id) {
            return;
        }
        self.frame_callback = None;
        self.frame_callback_id = None;
        self.advance_animations(Instant::now());

        if self.pending_unmap && self.opacity_animation.is_none() && self.opacity <= 0.0 {
            self.surface.attach(None, 0, 0);
            self.surface.commit();
            self.visible = false;
            self.pending_unmap = false;
            self.displayed_candidates.clear();
            self.dirty = false;
            return;
        }

        if self.visible {
            self.dirty = true;
            self.render_if_possible(renderer, qh);
        }
    }

    pub fn on_buffer_release<D>(
        &mut self,
        index: usize,
        renderer: &mut PopupRenderer,
        qh: &QueueHandle<D>,
    ) where
        D: wayland_client::Dispatch<WlCallback, u64>
            + wayland_client::Dispatch<WlBuffer, usize>
            + 'static,
    {
        if let Some(slot) = self.buffers.get_mut(index) {
            slot.busy = false;
        }
        self.resize_idle_buffers(qh);
        if self.dirty {
            self.render_if_possible(renderer, qh);
        }
    }

    /// Destroy the role before destroying its underlying wl_surface, as
    /// required by zwp_input_popup_surface_v2.
    pub fn destroy(mut self) {
        self.surface.attach(None, 0, 0);
        self.surface.commit();
        self.role.destroy();
        self.surface.destroy();
        self.frame_callback.take();
        for slot in self.buffers.drain(..) {
            slot.proxy.destroy();
        }
        self._pool.destroy();
        // Keep mmap and file alive until after the destroy requests have been
        // queued. The compositor has its own fd/mapping for the SHM pool.
    }

    fn current_opacity(&self, now: Instant) -> f32 {
        self.opacity_animation
            .map(|animation| animation.sample(now))
            .unwrap_or(self.opacity)
    }

    fn current_highlight_y(&self, now: Instant) -> f32 {
        self.highlight_animation
            .map(|animation| animation.sample(now))
            .unwrap_or(self.highlight_y)
    }

    fn advance_animations(&mut self, now: Instant) {
        if let Some(animation) = self.opacity_animation {
            self.opacity = animation.sample(now);
            if animation.finished(now) {
                self.opacity = animation.target();
                self.opacity_animation = None;
            }
        }
        if let Some(animation) = self.highlight_animation {
            self.highlight_y = animation.sample(now);
            if animation.finished(now) {
                self.highlight_y = animation.target();
                self.highlight_animation = None;
            }
        }
    }

    fn is_animating(&self) -> bool {
        self.opacity_animation.is_some() || self.highlight_animation.is_some()
    }

    fn request_frame<D>(&mut self, qh: &QueueHandle<D>)
    where
        D: wayland_client::Dispatch<WlCallback, u64> + 'static,
    {
        if self.frame_callback.is_none() {
            let callback_id = self.next_frame_id;
            self.next_frame_id = self.next_frame_id.wrapping_add(1).max(1);
            self.frame_callback_id = Some(callback_id);
            self.frame_callback = Some(self.surface.frame(qh, callback_id));
        }
    }

    /// Recreate idle wl_buffers at the exact current popup height. This keeps
    /// the input-popup surface bounds tight instead of exposing a transparent
    /// 336px-tall surface when only one or two candidates are present.
    fn resize_idle_buffers<D>(&mut self, qh: &QueueHandle<D>)
    where
        D: wayland_client::Dispatch<WlBuffer, usize> + 'static,
    {
        for index in 0..self.buffers.len() {
            if self.buffers[index].busy || self.buffers[index].height == self.target_height {
                continue;
            }

            let offset = self.buffers[index].offset;
            self.buffers[index].proxy.destroy();
            let replacement = self._pool.create_buffer(
                offset as i32,
                layout::POPUP_WIDTH as i32,
                self.target_height as i32,
                (layout::POPUP_WIDTH * 4) as i32,
                wl_shm::Format::Argb8888,
                qh,
                index,
            );
            self.buffers[index].proxy = replacement;
            self.buffers[index].height = self.target_height;
        }
    }

    fn render_if_possible<D>(&mut self, renderer: &mut PopupRenderer, qh: &QueueHandle<D>)
    where
        D: wayland_client::Dispatch<WlCallback, u64> + 'static,
    {
        if !self.dirty {
            return;
        }
        let Some(index) = self
            .buffers
            .iter()
            .position(|slot| !slot.busy && slot.height == self.target_height)
        else {
            // All SHM buffers are still owned by the compositor. The latest
            // candidate state remains dirty and is rendered on wl_buffer.release.
            return;
        };

        self.advance_animations(Instant::now());
        let frame_bytes = layout::POPUP_WIDTH as usize * self.target_height as usize * 4;
        let start = self.buffers[index].offset;
        let end = start + frame_bytes;
        let highlight_y = self.current_highlight_y(Instant::now());
        let rendered = renderer.render(
            &mut self.mmap[start..end],
            layout::POPUP_WIDTH,
            self.target_height,
            &self.displayed_candidates,
            self.selected_index,
            highlight_y,
            self.opacity,
        );
        if !rendered {
            return;
        }

        // tiny-skia writes premultiplied RGBA; WL_SHM_FORMAT_ARGB8888 is
        // little-endian BGRA in memory. Alpha and premultiplication are kept.
        #[cfg(target_endian = "little")]
        for pixel in self.mmap[start..end].chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        #[cfg(target_endian = "big")]
        for pixel in self.mmap[start..end].chunks_exact_mut(4) {
            let [red, green, blue, alpha] = [pixel[0], pixel[1], pixel[2], pixel[3]];
            pixel.copy_from_slice(&[alpha, red, green, blue]);
        }

        if self.is_animating() {
            self.request_frame(qh);
        }

        let buffer = self.buffers[index].proxy.clone();
        self.surface.attach(Some(&buffer), 0, 0);
        self.surface
            .damage(0, 0, layout::POPUP_WIDTH as i32, self.target_height as i32);
        self.surface.commit();
        self.buffers[index].busy = true;
        self.dirty = false;
    }
}

fn create_shm_file(size: usize) -> io::Result<File> {
    static NEXT_ID: AtomicU64 = AtomicU64::new(0);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let filename = format!("mimiime-popup-{}-{id}.shm", std::process::id());

    let preferred_dir = PathBuf::from("/dev/shm");
    let directories = if preferred_dir.is_dir() {
        vec![preferred_dir, std::env::temp_dir()]
    } else {
        vec![std::env::temp_dir()]
    };

    let mut last_error = None;
    for directory in directories {
        let path = directory.join(&filename);
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => {
                if let Err(error) = file.set_len(size as u64) {
                    let _ = fs::remove_file(&path);
                    return Err(error);
                }
                if let Err(error) = fs::remove_file(&path) {
                    return Err(error);
                }
                return Ok(file);
            }
            Err(error) => last_error = Some(error),
        }
    }

    Err(last_error
        .unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no usable SHM directory")))
}
