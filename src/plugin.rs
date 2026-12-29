//! The egui plugin: replaces each text of the output by a callback that draws its glyphs, over a hidden copy if egui has more to draw.

use egui::emath::TSTransform;
use egui::{Color32, Context, FullOutput, Plugin, Rect, Shape};
#[cfg(feature = "glow")]
use egui_glow::{CallbackFn, glow};
use windows::Win32::UI::WindowsAndMessaging::{FE_FONTSMOOTHINGCLEARTYPE, SPI_GETFONTSMOOTHING, SPI_GETFONTSMOOTHINGTYPE, SYSTEM_PARAMETERS_INFO_ACTION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};

use crate::Error;
use crate::glyphs::{Glyphs, only_glyphs};
use crate::gpu::{Paint, Uploads};

#[cfg(feature = "glow")]
pub fn install(ctx: &Context, gl: &glow::Context) -> Result<(), Error> {
    use std::sync::Arc;

    use egui::epaint::PaintCallback;

    add(ctx, |gamma, contrast, uploads| {
        let gpu = Arc::new(crate::gpu::gl::Gpu::new(gl, gamma, contrast).map_err(Error::OpenGl)?);
        let max_atlas = gpu.max_atlas;
        let paint: Paint = Box::new(move |rect, vertices| {
            let (gpu, uploads) = (gpu.clone(), uploads.clone());
            PaintCallback {
                rect,
                callback: Arc::new(CallbackFn::new(move |info, painter| {
                    let mut uploads = uploads.lock();
                    gpu.paint(painter.gl(), info.screen_size_px, uploads.drain(..), &vertices);
                })),
            }
        });
        Ok((paint, max_atlas))
    })
}

#[cfg(feature = "wgpu")]
pub fn install_wgpu(ctx: &Context, state: &egui_wgpu::RenderState, options: egui_wgpu::RendererOptions) -> Result<(), Error> {
    use std::sync::Arc;

    add(ctx, |gamma, contrast, uploads| {
        let gpu = crate::gpu::wgpu::Gpu::new(&state.device, state.target_format, options, gamma, contrast, uploads);
        let gpu = Arc::new(gpu.map_err(Error::Wgpu)?);
        let max_atlas = gpu.max_atlas;
        let paint: Paint = Box::new(move |rect, vertices| gpu.callback(rect, vertices));
        Ok((paint, max_atlas))
    })
}

/// Adds the plugin with what `backend` makes of the gamma, the contrast and the uploads: its `Paint` and largest atlas.
fn add(ctx: &Context, backend: impl FnOnce(f32, f32, Uploads) -> Result<(Paint, u32), Error>) -> Result<(), Error> {
    if !enabled_in_windows() {
        return Err(Error::Disabled);
    }
    let glyphs = Glyphs::new().map_err(|e| Error::DirectWrite(e.to_string()))?;
    if glyphs.flat() {
        return Err(Error::Disabled);
    }
    let (gamma, contrast) = glyphs.correction();
    let uploads = Uploads::default();
    let (paint, max_atlas) = backend(gamma, contrast, uploads.clone())?;
    ctx.add_plugin(ClearType {
        glyphs,
        paint,
        max_atlas,
        uploads,
        enabled: true,
    });
    Ok(())
}

pub fn set_enabled(ctx: &Context, enabled: bool) {
    ctx.with_plugin(|plugin: &mut ClearType| plugin.enabled = enabled);
    ctx.request_repaint();
}

fn enabled_in_windows() -> bool {
    let read = |action: SYSTEM_PARAMETERS_INFO_ACTION| {
        let mut value = 0u32;
        // SAFETY: both actions write one 32-bit value.
        unsafe { SystemParametersInfoW(action, 0, Some((&raw mut value).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.map_or(0, |()| value)
    };
    read(SPI_GETFONTSMOOTHING) != 0 && read(SPI_GETFONTSMOOTHINGTYPE) == FE_FONTSMOOTHINGCLEARTYPE
}

struct ClearType {
    glyphs: Glyphs,
    paint: Paint,
    max_atlas: u32,
    uploads: Uploads,
    enabled: bool,
}

impl Plugin for ClearType {
    fn debug_name(&self) -> &'static str {
        "cleartype"
    }

    fn output_hook(&mut self, ctx: &Context, output: &mut FullOutput) {
        if !self.enabled || output.shapes.is_empty() {
            return;
        }
        ctx.fonts(|fonts| self.glyphs.set_fonts(fonts.definitions()));
        self.glyphs.start_frame(self.max_atlas);
        let scale = output.pixels_per_point;
        for clipped in &mut output.shapes {
            if clipped.transform_after_tessellation == TSTransform::IDENTITY {
                self.replace(&mut clipped.shape, clipped.clip_rect, scale);
            }
        }
        self.uploads.lock().append(&mut self.glyphs.uploads);
        if self.glyphs.wants_another_frame() {
            ctx.request_repaint();
        }
    }
}

impl ClearType {
    fn replace(&mut self, shape: &mut Shape, clip: Rect, scale: f32) {
        match shape {
            Shape::Vec(shapes) => shapes.iter_mut().for_each(|shape| self.replace(shape, clip, scale)),
            Shape::Text(text) => {
                let Some(vertices) = self.glyphs.vertices(text, clip, scale).filter(|vertices| !vertices.is_empty()) else { return };
                let callback = (self.paint)(text.visual_bounding_rect().expand(2.0), vertices);
                if only_glyphs(text) {
                    *shape = Shape::Callback(callback);
                    return;
                }
                // Only the glyphs take this color: backgrounds and lines stay.
                let mut hidden = text.clone();
                hidden.override_text_color = Some(Color32::TRANSPARENT);
                *shape = Shape::Vec(vec![Shape::Text(hidden), Shape::Callback(callback)]);
            }
            _ => {}
        }
    }
}
