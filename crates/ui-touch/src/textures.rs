//! The pictures on screen, as GPU textures, within a memory budget.
//!
//! Every picture is kept at the size it was asked for (a grid cell or the screen), never the
//! original's. Pictures not drawn in the last frame are dropped, least recently drawn first, once
//! the total is over [`BUDGET`].

use std::collections::HashMap;

use lightcraft_engine::media::RenderResult;

use crate::worker::Want;

/// Bytes of textures kept beyond what the current frame draws: about 30 screen-sized pictures on a
/// 1170 × 2532 phone, or several hundred grid thumbnails.
pub const BUDGET: usize = 96 << 20;

struct Held {
    texture: egui::TextureHandle,
    size: [usize; 2],
    drawn: u64,
    /// When it arrived: the newest picture of a photo is the one to show while another is on its way.
    arrived: u64,
}

impl Held {
    fn bytes(&self) -> usize {
        self.size[0] * self.size[1] * 4
    }
}

/// A picture ready to draw.
#[derive(Clone, Copy)]
pub struct Picture {
    pub id: egui::TextureId,
    /// Its size in pixels.
    pub size: egui::Vec2,
}

#[derive(Default)]
pub struct Textures {
    held: HashMap<Want, Held>,
    frame: u64,
    arrivals: u64,
}

impl Textures {
    /// Keep a finished render as a texture. A failed render is logged and leaves nothing.
    pub fn receive(&mut self, ctx: &egui::Context, want: Want, result: RenderResult) {
        let image = match result.rendered {
            Ok(rendered) => rendered.image,
            Err(e) => {
                log::warn!("touch: photo {} did not render: {e}", want.photo);
                return;
            }
        };
        let size = [image.width, image.height];
        let pixels = egui::ColorImage::from_rgba_unmultiplied(size, image.data.as_flattened());
        let texture = ctx.load_texture(format!("touch-{}-{}x{}", want.photo, want.width, want.height), pixels, egui::TextureOptions::LINEAR);
        // the same view of an earlier edit is stale now
        self.held.retain(|w, _| {
            !(w.photo == want.photo && w.width == want.width && w.height == want.height && w.before == want.before && w.edit != want.edit)
        });
        self.arrivals += 1;
        self.held.insert(want, Held { texture, size, drawn: self.frame, arrived: self.arrivals });
    }

    /// The picture for `want`, if it has arrived; marks it drawn this frame.
    pub fn get(&mut self, want: &Want) -> Option<Picture> {
        let frame = self.frame;
        self.held.get_mut(want).map(|h| {
            h.drawn = frame;
            Picture { id: h.texture.id(), size: egui::vec2(h.size[0] as f32, h.size[1] as f32) }
        })
    }

    /// The newest picture of `photo` (`before`: of its unedited look) there is, whatever size it
    /// was asked for: what shows until the one asked for arrives (a thumbnail before the
    /// screen-sized picture, a slider drag's draft before the finished render).
    pub fn best(&mut self, photo: u64, before: bool) -> Option<Picture> {
        let want = self.held.iter().filter(|(w, _)| w.photo == photo && w.before == before).max_by_key(|(_, h)| h.arrived).map(|(w, _)| *w)?;
        self.get(&want)
    }

    /// End of a frame: drop pictures not drawn in it, oldest first, while over the budget.
    pub fn evict(&mut self, frame: u64) {
        let mut spare: Vec<(u64, Want, usize)> =
            self.held.iter().filter(|(_, h)| h.drawn < self.frame).map(|(w, h)| (h.drawn, *w, h.bytes())).collect();
        let mut total = self.bytes();
        spare.sort_by_key(|(drawn, _, _)| *drawn);
        for (_, want, bytes) in spare {
            if total <= BUDGET {
                break;
            }
            self.held.remove(&want);
            total -= bytes;
        }
        self.frame = frame + 1;
    }

    pub fn clear(&mut self) {
        self.held.clear();
    }

    /// The size in pixels of the largest picture held.
    pub fn largest(&self) -> [usize; 2] {
        self.held.values().map(|h| h.size).max_by_key(|s| s[0] * s[1]).unwrap_or([0, 0])
    }

    pub fn bytes(&self) -> usize {
        self.held.values().map(Held::bytes).sum()
    }
}
