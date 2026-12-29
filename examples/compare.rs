//! The same page with ClearType and with egui's own text: `cargo run --example compare`, which draws with glow. With wgpu:
//! `cargo run --example compare --features wgpu -- wgpu`.

use eframe::egui::{self, FontData, FontFamily, FontInsert, FontPriority, InsertFontFamily, RichText};

struct Compare {
    status: String,
    cleartype: bool,
    text: String,
}

fn main() -> eframe::Result {
    let wgpu = std::env::args().nth(1).as_deref() == Some("wgpu");
    if wgpu && !cfg!(feature = "wgpu") {
        eprintln!("The `wgpu` argument needs the `wgpu` feature: cargo run --example compare --features wgpu -- wgpu");
        std::process::exit(1);
    }
    let renderer = if wgpu { eframe::Renderer::Wgpu } else { eframe::Renderer::Glow };
    eframe::run_native(
        "egui-cleartype",
        eframe::NativeOptions { renderer, ..Default::default() },
        Box::new(|cc| {
            // The font of Windows, where there is one.
            if let Ok(segoe) = std::fs::read("C:/Windows/Fonts/segoeui.ttf") {
                let first = InsertFontFamily {
                    family: FontFamily::Proportional,
                    priority: FontPriority::Highest,
                };
                cc.egui_ctx.add_font(FontInsert::new("segoe", FontData::from_owned(segoe), vec![first]));
            }
            Ok(Box::new(Compare {
                status: install(cc),
                cleartype: true,
                text: "Type here, select, scroll...\n".repeat(30),
            }))
        }),
    )
}

/// Installs the plugin for the renderer eframe runs. Returns the status line.
fn install(cc: &eframe::CreationContext) -> String {
    let status = |renderer: &str, result: Result<(), egui_cleartype::Error>| match result {
        Ok(()) => format!("{renderer}: ClearType is available"),
        Err(e) => format!("{renderer}: {e}"),
    };
    if let Some(gl) = &cc.gl {
        return status("glow", egui_cleartype::install(&cc.egui_ctx, gl));
    }
    #[cfg(feature = "wgpu")]
    if let Some(state) = &cc.wgpu_render_state {
        // The default options match the default `NativeOptions`.
        return status("wgpu", egui_cleartype::install_wgpu(&cc.egui_ctx, state, Default::default()));
    }
    "No renderer".into()
}

impl eframe::App for Compare {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui.checkbox(&mut self.cleartype, "ClearType").changed() {
                    egui_cleartype::set_enabled(ui.ctx(), self.cleartype);
                }
                egui::widgets::global_theme_preference_buttons(ui);
                ui.weak(&self.status);
            });
            ui.separator();
            for size in [10.0, 12.0, 14.0, 18.0, 28.0] {
                ui.label(RichText::new(format!("{size}: The quick brown fox jumps over the lazy dog, déjà vu")).size(size));
            }
            ui.horizontal(|ui| {
                ui.colored_label(egui::Color32::from_rgb(0xdc, 0x26, 0x26), "Red");
                ui.colored_label(egui::Color32::from_rgb(0x25, 0x63, 0xeb), "Blue");
                ui.weak("Weak");
                ui.label(RichText::new("Highlighted").background_color(egui::Color32::YELLOW).color(egui::Color32::BLACK));
                ui.label(RichText::new("Underlined").underline());
                ui.label(RichText::new("Italics, drawn by egui").italics());
                ui.monospace("fn main() {}");
            });
            egui::ScrollArea::vertical().show(ui, |ui| ui.add_sized(ui.available_size(), egui::TextEdit::multiline(&mut self.text)));
        });
    }
}
