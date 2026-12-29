# egui-cleartype

[![crates.io](https://img.shields.io/crates/v/egui-cleartype.svg)](https://crates.io/crates/egui-cleartype)
[![docs.rs](https://img.shields.io/docsrs/egui-cleartype)](https://docs.rs/egui-cleartype)
[![Latest egui](https://github.com/dragonofmercy/egui-cleartype/actions/workflows/egui.yml/badge.svg)](https://github.com/dragonofmercy/egui-cleartype/actions/workflows/egui.yml)
[![License: MIT](https://img.shields.io/crates/l/egui-cleartype.svg)](LICENSE)

Sharper text for your [egui](https://github.com/emilk/egui) app on Windows, drawn with ClearType like in other Windows programs.

egui smooths its text in shades of gray, which can look blurry at small sizes on an ordinary screen. This plugin draws the same text with Windows' own ClearType, using the contrast and gamma the user chose in the ClearType tuner. You install it once at startup and your widgets stay as they are, because egui still handles the layout, the selection and accessibility.

## Getting started

eframe can draw with wgpu, its default, or with glow (OpenGL). Follow the part that matches your app.

The crate has one feature for each: `glow`, on by default, and `wgpu`. If you turn off its default features, you must name `glow` or `wgpu`.

### With wgpu

```toml
[dependencies]
eframe = "0.38"
egui-cleartype = { version = "0.38", default-features = false, features = ["wgpu"] }
```

Install the plugin when the app is created:

```rust
use eframe::egui;

struct App;

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| ui.label("Hello, ClearType!"));
    }
}

fn main() -> eframe::Result {
    eframe::run_native("My app", eframe::NativeOptions::default(), Box::new(|cc| {
        if let Some(state) = &cc.wgpu_render_state
            && let Err(e) = egui_cleartype::install_wgpu(&cc.egui_ctx, state, Default::default())
        {
            eprintln!("ClearType is not available: {e}");
        }
        Ok(Box::new(App))
    }))
}
```

The last argument of `install_wgpu` is the `RendererOptions` of egui's renderer. The default is right unless you set `multisampling`, `depth_buffer` or `stencil_buffer` in `NativeOptions`. If you do, pass the same values. When they differ, `install_wgpu` still succeeds, but wgpu panics on the first text:

```rust,ignore
let options = eframe::egui_wgpu::RendererOptions {
    msaa_samples: 4, // your `multisampling`
    depth_stencil_format: eframe::egui_wgpu::depth_format_from_bits(24, 0), // your `depth_buffer` and `stencil_buffer`
    ..Default::default()
};
```

### With glow

Add the crate, and turn on the `glow` feature of eframe:

```toml
[dependencies]
eframe = { version = "0.38", features = ["glow"] }
egui-cleartype = "0.38"
```

Then choose the `glow` renderer and install the plugin when the app is created:

```rust
use eframe::egui;

struct App;

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| ui.label("Hello, ClearType!"));
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions { renderer: eframe::Renderer::Glow, ..Default::default() };
    eframe::run_native("My app", options, Box::new(|cc| {
        if let Some(gl) = &cc.gl
            && let Err(e) = egui_cleartype::install(&cc.egui_ctx, gl)
        {
            eprintln!("ClearType is not available: {e}");
        }
        Ok(Box::new(App))
    }))
}
```

### In both cases

If `install` or `install_wgpu` returns an error, you can ignore it: the app keeps egui's normal text. On Linux and macOS they always return one.

To let your users choose, `egui_cleartype::set_enabled(ctx, false)` goes back to egui's text and `true` brings ClearType back. Your own fonts work too, whether you set them before or after installing the plugin.

## See the difference

Clone this repository and run the example. It has a checkbox to switch between ClearType and egui's own text:

```sh
cargo run --example compare                                  # with glow
cargo run --example compare --features wgpu -- wgpu          # with wgpu
```

## Requirements

- Windows 10 version 1703 or later, with ClearType turned on.
- eframe with the `wgpu` renderer, or with the `glow` renderer and OpenGL 3.3.
- egui 0.38. The plugin follows egui's version numbers: use 0.38.x with egui 0.38.

## I don't see any change

Check that you install the plugin for the renderer your app uses. With `wgpu`, eframe's default, `cc.gl` is `None`. With `glow`, `cc.wgpu_render_state` is `None`. In both cases the code above then skips the installation and prints no error. Use `install_wgpu` with `wgpu`, and `install` with `glow`.

If `install` says that ClearType is off, search for "ClearType" in the Start menu to turn it on, then restart the app. The Windows settings are only read at startup, for the main screen.

## Known limits

Some text is still drawn by egui. When a label contains one of these, the whole label stays in egui's style:

- emoji, italics, rotated text and combining marks
- scripts whose letters change shape, such as Arabic or Devanagari
- variable font coordinates, and fonts with a scale or an offset in their `FontTweak`

Programming ligatures that keep one glyph per letter are drawn as plain letters. The window also has to be opaque behind the text.

With `wgpu`, egui must draw to an `Rgba8Unorm` or `Bgra8Unorm` target: `install_wgpu` refuses any other, such as an sRGB one.

## License

MIT, see [LICENSE](LICENSE).

The contrast and gamma correction in `src/gpu.rs` and `src/gpu/` comes from [Windows Terminal](https://github.com/microsoft/terminal), MIT license, Copyright (c) Microsoft Corporation. All rights reserved.
