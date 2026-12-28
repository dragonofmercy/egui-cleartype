# egui-cleartype

ClearType text for [egui](https://github.com/emilk/egui) on Windows.

egui smooths its text in shades of gray. This plugin draws the same text with DirectWrite's ClearType glyphs, one coverage per subpixel, with the contrast and gamma set in Windows. egui still does the layout, the selection, the backgrounds and the accessibility, so no widget changes.

## Use

```toml
[dependencies]
egui-cleartype = { git = "https://github.com/dragonofmercy/egui-cleartype" }
```

```rust
eframe::run_native("app", eframe::NativeOptions::default(), Box::new(|cc| {
    if let Some(gl) = &cc.gl
        && let Err(e) = egui_cleartype::install(&cc.egui_ctx, gl)
    {
        eprintln!("egui's own text: {e}");
    }
    Ok(Box::new(App::default()))
}))
```

It draws the fonts egui has, set before or after. `set_enabled` goes back to egui's own text and to ClearType again.

To compare both: `cargo run --example compare`.

## Needs

- Windows 10 1703 or later, with ClearType on. On other systems the crate builds, and `install` returns an error.
- The `glow` renderer of eframe and OpenGL 3.3. There is no `wgpu` support.
- egui 0.38. The plugin depends on how egui lays out its text, so each version follows one minor version of egui: 0.38.x is for egui 0.38.

When something is missing, egui's own text stays.

## Limits

- These stay with egui, for the whole text they are in: emoji, italics, rotated text, combining marks, scripts whose letters change shape (Arabic, Devanagari and others), variable font coordinates, and fonts with a scale or an offset in their `FontTweak`.
- The ligatures and alternates that keep one glyph per letter, as in some programming fonts, are drawn as plain letters.
- The window must be opaque behind the text.
- The settings of Windows are read by `install`, for the main screen.

## License

MIT, see `LICENSE`.

The contrast and gamma correction in `src/gpu.rs` comes from [Windows Terminal](https://github.com/microsoft/terminal), MIT license, Copyright (c) Microsoft Corporation. All rights reserved.
