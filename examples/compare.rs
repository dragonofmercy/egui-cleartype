//! The same page with ClearType and with egui's own text: `cargo run --example compare`.

use std::sync::Arc;

use eframe::egui::{self, FontData, FontDefinitions, FontFamily, RichText};

struct Compare {
    status: String,
    cleartype: bool,
    text: String,
}

fn main() -> eframe::Result {
    eframe::run_native(
        "egui-cleartype",
        eframe::NativeOptions::default(),
        Box::new(|cc| {
            // The font of Windows, where there is one.
            if let Ok(segoe) = std::fs::read("C:/Windows/Fonts/segoeui.ttf") {
                let mut fonts = FontDefinitions::default();
                fonts.font_data.insert("segoe".into(), Arc::new(FontData::from_owned(segoe)));
                fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "segoe".into());
                cc.egui_ctx.set_fonts(fonts);
            }
            let status = match &cc.gl {
                Some(gl) => egui_cleartype::install(&cc.egui_ctx, gl).map_or_else(|e| e.to_string(), |()| "ClearType is available".into()),
                None => "No OpenGL".into(),
            };
            Ok(Box::new(Compare {
                status,
                cleartype: true,
                text: "Type here, select, scroll...\n".repeat(30),
            }))
        }),
    )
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
