//! ClearType text for [egui](https://docs.rs/egui) on Windows.
//!
//! egui smooths its text in shades of gray. This plugin hides the glyphs egui paints and draws them again from DirectWrite's
//! own, with one coverage per subpixel and the settings of Windows' ClearType tuner. egui still does everything else: layout,
//! selection, backgrounds, underlines, accessibility. No widget changes.
//!
//! Install the plugin for the renderer of your app, in the closure eframe creates the app with. The crate has
//! one feature for each, and none by default. With glow, the `glow` feature:
//!
//! ```no_run
//! # struct App;
//! # impl eframe::App for App { fn ui(&mut self, _: &mut egui::Ui, _: &mut eframe::Frame) {} }
//! # #[cfg(not(feature = "glow"))]
//! # fn main() {}
//! # #[cfg(feature = "glow")]
//! # fn main() -> eframe::Result {
//! // eframe uses wgpu by default, and `cc.gl` is then `None`.
//! let options = eframe::NativeOptions { renderer: eframe::Renderer::Glow, ..Default::default() };
//! eframe::run_native("app", options, Box::new(|cc| {
//!     if let Some(gl) = &cc.gl
//!         && let Err(e) = egui_cleartype::install(&cc.egui_ctx, gl)
//!     {
//!         eprintln!("egui's own text: {e}");
//!     }
//!     Ok(Box::new(App))
//! }))
//! # }
//! ```
//!
//! With wgpu, eframe's default renderer, the `wgpu` feature:
//!
//! ```no_run
//! # struct App;
//! # impl eframe::App for App { fn ui(&mut self, _: &mut egui::Ui, _: &mut eframe::Frame) {} }
//! # #[cfg(not(feature = "wgpu"))]
//! # fn main() {}
//! # #[cfg(feature = "wgpu")]
//! # fn main() -> eframe::Result {
//! eframe::run_native("app", eframe::NativeOptions::default(), Box::new(|cc| {
//!     // The options of egui's renderer: see `install_wgpu` if the app sets multisampling or a depth buffer.
//!     if let Some(state) = &cc.wgpu_render_state
//!         && let Err(e) = egui_cleartype::install_wgpu(&cc.egui_ctx, state, Default::default())
//!     {
//!         eprintln!("egui's own text: {e}");
//!     }
//!     Ok(Box::new(App))
//! }))
//! # }
//! ```
//!
//! `glow` needs OpenGL 3.3, and `wgpu` an `Rgba8Unorm` or `Bgra8Unorm` target. Where ClearType is not available, installing returns an [`Error`]
//! and egui's own text stays.
//!
//! A text the plugin cannot draw alike stays with egui as a whole: emoji, italics, rotated text, combining marks, scripts whose
//! letters change shape (Arabic, Devanagari...), variable font coordinates, fonts with a scale or an offset in their
//! [`FontTweak`](egui::FontTweak).

#[cfg(not(any(feature = "glow", feature = "wgpu")))]
compile_error!("name the renderer of your app: egui-cleartype = { version = \"...\", features = [\"wgpu\"] }, or \"glow\"");

use egui::Context;
#[cfg(feature = "glow")]
use egui_glow::glow;

#[cfg(windows)]
mod atlas;
#[cfg(windows)]
mod glyphs;
#[cfg(windows)]
mod gpu;
#[cfg(windows)]
mod plugin;

/// Why there is no ClearType. egui's own text stays.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// Not on Windows.
    Platform,
    /// The user turned ClearType off, or the screen has no subpixels in a row.
    Disabled,
    /// OpenGL is too old, or refused the shader.
    OpenGl(String),
    /// wgpu draws in another format than `Rgba8Unorm` or `Bgra8Unorm`, or refused the pipelines.
    Wgpu(String),
    /// DirectWrite failed. It needs Windows 10 1703.
    DirectWrite(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Platform => f.write_str("ClearType only exists on Windows"),
            Self::Disabled => f.write_str("ClearType is off in Windows"),
            Self::OpenGl(details) => write!(f, "OpenGL: {details}"),
            Self::Wgpu(details) => write!(f, "wgpu: {details}"),
            Self::DirectWrite(details) => write!(f, "DirectWrite: {details}"),
        }
    }
}

impl std::error::Error for Error {}

/// Draws the text of `ctx` with ClearType from now on.
///
/// Call it once per context while `gl` is current, as in the closure eframe creates the app with. The fonts can be set before or
/// after. The settings of Windows are read here only.
///
/// # Errors
/// When ClearType is not available. The text is then egui's own, so the error can be ignored.
#[cfg(feature = "glow")]
pub fn install(ctx: &Context, gl: &glow::Context) -> Result<(), Error> {
    #[cfg(windows)]
    return plugin::install(ctx, gl);
    #[cfg(not(windows))]
    {
        let _ = (ctx, gl);
        Err(Error::Platform)
    }
}

/// Draws the text of `ctx` with ClearType from now on, in an app that uses the wgpu renderer.
///
/// Call it once per context, with the `wgpu_render_state` of the closure eframe creates the app with. The fonts can be set before
/// or after. The settings of Windows are read here only.
///
/// `options` must be those of egui's renderer. When they differ, this still succeeds, but wgpu panics on the first text.
/// [`RendererOptions::default()`](egui_wgpu::RendererOptions) is right unless the app sets `multisampling`, `depth_buffer` or
/// `stencil_buffer` in its `NativeOptions`.
///
/// # Errors
/// When ClearType is not available. The text is then egui's own, so the error can be ignored.
#[cfg(feature = "wgpu")]
pub fn install_wgpu(ctx: &Context, state: &egui_wgpu::RenderState, options: egui_wgpu::RendererOptions) -> Result<(), Error> {
    #[cfg(windows)]
    return plugin::install_wgpu(ctx, state, options);
    #[cfg(not(windows))]
    {
        let _ = (ctx, state, options);
        Err(Error::Platform)
    }
}

/// Goes back to egui's own text, or to ClearType again. Does nothing if the plugin is not installed.
pub fn set_enabled(ctx: &Context, enabled: bool) {
    #[cfg(windows)]
    plugin::set_enabled(ctx, enabled);
    #[cfg(not(windows))]
    let _ = (ctx, enabled);
}
