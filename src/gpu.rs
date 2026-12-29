//! What the renderers share: the atlas uploads and the vertices.

use std::sync::Arc;

use egui::epaint::PaintCallback;
use egui::mutex::Mutex;
use egui::{Color32, Rect};

#[cfg(feature = "glow")]
pub mod gl;
#[cfg(feature = "wgpu")]
pub mod wgpu;

/// Bytes of a vertex: position and texel (4 floats), then color.
pub const VERTEX: usize = 20;
const MAX_ATLAS: u32 = 4096;

/// A glyph in the atlas, in pixels. `left` and `top` are from its origin on the baseline.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sprite {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub x: u32,
    pub y: u32,
}

pub enum Upload {
    /// The atlas starts again, with this size.
    Reset(u32),
    Glyph(Sprite, Vec<u8>),
}

/// Done by the first callback of the frame.
pub type Uploads = Arc<Mutex<Vec<Upload>>>;

/// The callback that draws these vertices, inside this rectangle.
pub type Paint = Box<dyn Fn(Rect, Vec<u8>) -> PaintCallback + Send + Sync>;

/// The six vertices of a glyph, as the vertex attributes of each `Gpu::new` read them.
pub fn quad(out: &mut Vec<u8>, left: f32, top: f32, sprite: Sprite, color: Color32) {
    let (width, height) = (sprite.width as f32, sprite.height as f32);
    for (x, y) in [(0.0, 0.0), (width, 0.0), (0.0, height), (0.0, height), (width, 0.0), (width, height)] {
        let [a, b, c, d] = [left + x, top + y, sprite.x as f32 + x, sprite.y as f32 + y].map(f32::to_ne_bytes);
        out.extend_from_slice([a, b, c, d, color.to_array()].as_flattened());
    }
}

/// DirectWrite's table for gamma 1.0 to 2.2, as published in Windows Terminal (MIT).
fn gamma_ratios(gamma: f32) -> [f32; 4] {
    const RATIOS: [[f32; 4]; 13] = [
        [0.0, 0.0, 0.0, 0.0],
        [0.0166, -0.0807, 0.2227, -0.0751],
        [0.0350, -0.1760, 0.4325, -0.1370],
        [0.0543, -0.2821, 0.6302, -0.1876],
        [0.0739, -0.3963, 0.8167, -0.2287],
        [0.0933, -0.5161, 0.9926, -0.2616],
        [0.1121, -0.6395, 1.1588, -0.2877],
        [0.1300, -0.7649, 1.3159, -0.3080],
        [0.1469, -0.8911, 1.4644, -0.3234],
        [0.1627, -1.0170, 1.6051, -0.3347],
        [0.1773, -1.1420, 1.7385, -0.3426],
        [0.1908, -1.2652, 1.8650, -0.3476],
        [0.2031, -1.3864, 1.9851, -0.3501],
    ];
    let [x, y, z, w] = RATIOS[((gamma * 10.0).round() as usize).clamp(10, 22) - 10];
    let (even, odd) = (65536.0 / 65025.0, 256.0 / 255.0);
    [x * even, y * odd, z * even, w * odd]
}
