//! From a text laid out by egui to the glyphs DirectWrite draws for it.

use std::collections::HashMap;
use std::sync::Arc;

use egui::epaint::TextShape;
use egui::{Color32, FontData, FontDefinitions, FontFamily, Rect, Stroke};
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::Result;

use crate::atlas::Atlas;
use crate::gpu::{Sprite, Upload, quad};

/// First size of the atlas.
const START: u32 = 1024;
/// Positions of a glyph inside a pixel.
const STEPS: f32 = 4.0;
/// Frames before a full atlas may ask for another frame again, or a page with too many glyphs would repaint for ever.
const RESET_FRAMES: u64 = 60;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    face: usize,
    glyph: u16,
    size: u32,
    step: u8,
}

/// The glyphs drawn by DirectWrite, and where they are in the atlas.
pub struct Glyphs {
    factory: IDWriteFactory5,
    loader: IDWriteInMemoryFontFileLoader,
    params: IDWriteRenderingParams,
    fonts: FontDefinitions,
    /// By the address of the font in `fonts.font_data`, opened when first needed. `None` when DirectWrite refuses it.
    faces: HashMap<usize, Option<IDWriteFontFace>>,
    characters: HashMap<FontFamily, HashMap<char, Option<(usize, u16)>>>,
    sprites: HashMap<Key, Sprite>,
    atlas: Atlas,
    full: bool,
    /// Frames before the atlas may be emptied again.
    wait: u64,
    pub uploads: Vec<Upload>,
}

impl Glyphs {
    pub fn new() -> Result<Self> {
        // SAFETY: plain COM calls.
        unsafe {
            // Isolated: the loader does not show in the factory the rest of the process shares.
            let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_ISOLATED)?;
            let params = factory.CreateRenderingParams()?;
            let loader = factory.CreateInMemoryFontFileLoader()?;
            factory.RegisterFontFileLoader(&loader)?;
            Ok(Self {
                factory,
                loader,
                params,
                fonts: FontDefinitions::empty(),
                faces: HashMap::new(),
                characters: HashMap::new(),
                sprites: HashMap::new(),
                atlas: Atlas::new(START),
                full: false,
                wait: 0,
                uploads: Vec::new(),
            })
        }
    }

    /// The screen has no subpixels in a row.
    pub fn flat(&self) -> bool {
        // SAFETY: a plain COM call.
        unsafe { self.params.GetPixelGeometry() == DWRITE_PIXEL_GEOMETRY_FLAT }
    }

    /// The gamma and the contrast of the user's settings.
    pub fn correction(&self) -> (f32, f32) {
        // SAFETY: plain COM calls.
        unsafe { (self.params.GetGamma(), self.params.GetEnhancedContrast()) }
    }

    /// Forgets everything when the fonts have changed.
    pub fn set_fonts(&mut self, fonts: &FontDefinitions) {
        let old = &self.fonts;
        // By address: comparing the files would take too long on every frame.
        let same = old.families == fonts.families && old.font_data.len() == fonts.font_data.len() && old.font_data.iter().zip(&fonts.font_data).all(|(a, b)| a.0 == b.0 && Arc::ptr_eq(a.1, b.1));
        if !same {
            self.fonts = fonts.clone();
            self.faces.clear();
            self.characters.clear();
            self.reset(self.atlas.size);
        }
    }

    /// Makes room if the last frame ran out of it. No callback of that frame is painted any more.
    pub fn start_frame(&mut self, max_atlas: u32) {
        self.wait = self.wait.saturating_sub(1);
        if self.wants_another_frame() {
            self.wait = RESET_FRAMES;
            self.reset((self.atlas.size * 2).min(max_atlas));
        }
    }

    /// Some text went back to egui for lack of room, and the next frame can make some.
    pub fn wants_another_frame(&self) -> bool {
        self.full && self.wait == 0
    }

    fn reset(&mut self, size: u32) {
        self.atlas = Atlas::new(size);
        self.full = false;
        self.sprites.clear();
        self.uploads.clear();
        self.uploads.push(Upload::Reset(size));
    }

    /// Two triangles per glyph, in physical pixels. `None` when egui must draw this text itself.
    ///
    /// shortcut: the rows out of sight are not checked, so a long text can change hands as an emoji scrolls into view; hide the
    /// glyphs row by row if that shows.
    pub fn vertices(&mut self, text: &TextShape, clip: Rect, scale: f32) -> Option<Vec<u8>> {
        let galley = &text.galley;
        if text.angle != 0.0 || galley.pixels_per_point != scale || text.opacity_factor <= 0.0 {
            return None;
        }
        // As the tessellator does.
        let origin = (text.pos.to_vec2() * scale).round();
        let sections = &galley.job.sections;
        let mut out = Vec::new();
        let (mut offset, mut index) = (0, 0);
        for row in &galley.rows {
            let row_origin = origin + row.pos.to_vec2() * scale;
            let bounds = row.visuals.mesh_bounds.translate(row_origin / scale);
            if row.visuals.mesh.is_empty() || !clip.intersects(bounds) {
                offset += row.glyphs.iter().map(|glyph| glyph.chr.len_utf8()).sum::<usize>() + usize::from(row.ends_with_newline);
                continue;
            }
            let mut cursor = 0.0;
            for glyph in &row.glyphs {
                while sections.get(index + 1).is_some_and(|next| next.byte_range.start.0 <= offset) {
                    index += 1;
                }
                let section = sections.get(index)?;
                let format = &section.format;
                if offset != section.byte_range.start.0 {
                    cursor += format.extra_letter_spacing * scale;
                }
                offset += glyph.chr.len_utf8();
                // egui keeps whole pixels only: the advances give the fraction back, until something else moved the glyph. The
                // limits are those of its two ways to round, to the nearest pixel or to the quarter below the next one.
                let snapped = glyph.pos.x * scale;
                if !(-0.51..0.88).contains(&(cursor - snapped)) {
                    cursor = snapped;
                }
                let x = row_origin.x + cursor;
                cursor += glyph.advance_width * scale;
                let empty = glyph.uv_rect.is_nothing();
                if empty && glyph.chr.is_whitespace() {
                    continue;
                }
                // An empty glyph here had its letter drawn by the one before (ligature, accent).
                if empty || glyph.is_color || format.italics || !format.coords.as_ref().is_empty() || shaped(glyph.chr) {
                    return None;
                }
                let own = row.visuals.mesh.vertices.get(glyph.first_vertex as usize)?.color;
                let mut color = text.override_text_color.unwrap_or(if own == Color32::PLACEHOLDER { text.fallback_color } else { own });
                if text.opacity_factor < 1.0 {
                    color = color.gamma_multiply(text.opacity_factor);
                }
                let steps = (x * STEPS).round();
                let left = (steps / STEPS).floor();
                let sprite = self.sprite(&format.font_id.family, glyph.chr, format.font_id.size * scale, (steps - left * STEPS) as u8)?;
                if sprite.width > 0 {
                    let top = (row_origin.y + glyph.pos.y * scale).round() + sprite.top as f32;
                    quad(&mut out, left + sprite.left as f32, top, sprite, color);
                }
            }
            offset += usize::from(row.ends_with_newline);
        }
        Some(out)
    }

    /// `None` when the font cannot draw it, or when the atlas is full.
    fn sprite(&mut self, family: &FontFamily, chr: char, size: f32, step: u8) -> Option<Sprite> {
        let (id, glyph) = self.find(family, chr)?;
        let key = Key { face: id, glyph, size: size.to_bits(), step };
        if let Some(known) = self.sprites.get(&key) {
            return Some(*known);
        }
        let face = self.faces.get(&id)?.as_ref()?;
        if self.full {
            return None;
        }
        let (mut sprite, rgba) = self.draw(face, glyph, size, f32::from(step) / STEPS).ok()?;
        if sprite.width > 0 {
            let Some(place) = self.atlas.place(sprite.width, sprite.height) else {
                self.full = true;
                return None;
            };
            (sprite.x, sprite.y) = place;
            self.uploads.push(Upload::Glyph(sprite, rgba));
        }
        self.sprites.insert(key, sprite);
        Some(sprite)
    }

    /// The first font of the family that has the character, as egui picks it, and its glyph.
    fn find(&mut self, family: &FontFamily, chr: char) -> Option<(usize, u16)> {
        if let Some(known) = self.characters.get(family).and_then(|characters| characters.get(&chr)) {
            return *known;
        }
        let mut found = None;
        for name in self.fonts.families.get(family)? {
            let Some(data) = self.fonts.font_data.get(name) else { continue };
            let id = Arc::as_ptr(data) as usize;
            let face = self.faces.entry(id).or_insert_with(|| open(&self.factory, &self.loader, data).ok());
            // A font only egui can read may be the one it picked.
            let Some(face) = face else { break };
            let mut glyph = 0;
            // SAFETY: one code point in, one index out.
            if unsafe { face.GetGlyphIndices(&u32::from(chr), 1, &mut glyph) }.is_ok() && glyph != 0 {
                found = (!tweaked(data)).then_some((id, glyph));
                break;
            }
        }
        self.characters.entry(family.clone()).or_default().insert(chr, found);
        found
    }

    fn draw(&self, face: &IDWriteFontFace, glyph: u16, size: f32, x: f32) -> Result<(Sprite, Vec<u8>)> {
        let mut run = DWRITE_GLYPH_RUN {
            fontFace: std::mem::ManuallyDrop::new(Some(face.clone())),
            fontEmSize: size,
            glyphCount: 1,
            glyphIndices: &glyph,
            ..Default::default()
        };
        // SAFETY: `run` and the glyph it points to outlive the calls, and the buffer has the size of the bounds.
        unsafe {
            let mode = match face.GetRecommendedRenderingMode(size, 1.0, DWRITE_MEASURING_MODE_NATURAL, &self.params) {
                Ok(mode @ (DWRITE_RENDERING_MODE_NATURAL | DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC)) => mode,
                _ => DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
            };
            let factory: &IDWriteFactory = &self.factory;
            let analysis = factory.CreateGlyphRunAnalysis(&run, 1.0, None, mode, DWRITE_MEASURING_MODE_NATURAL, x, 0.0);
            std::mem::ManuallyDrop::drop(&mut run.fontFace);
            let analysis = analysis?;
            let bounds = analysis.GetAlphaTextureBounds(DWRITE_TEXTURE_CLEARTYPE_3x1)?;
            let (width, height) = ((bounds.right - bounds.left).max(0) as u32, (bounds.bottom - bounds.top).max(0) as u32);
            let mut rgb = vec![0; (width * height * 3) as usize];
            if !rgb.is_empty() {
                analysis.CreateAlphaTexture(DWRITE_TEXTURE_CLEARTYPE_3x1, &bounds, &mut rgb)?;
            }
            let bgr = self.params.GetPixelGeometry() == DWRITE_PIXEL_GEOMETRY_BGR;
            let rgba = rgb.as_chunks::<3>().0.iter().flat_map(|&[r, g, b]| if bgr { [b, g, r, 255] } else { [r, g, b, 255] }).collect();
            let sprite = Sprite {
                left: bounds.left,
                top: bounds.top,
                width,
                height,
                ..Default::default()
            };
            Ok((sprite, rgba))
        }
    }
}

impl Drop for Glyphs {
    fn drop(&mut self) {
        self.faces.clear();
        // SAFETY: the loader was registered with this factory. A failure only leaks it until the factory goes.
        let _ = unsafe { self.factory.UnregisterFontFileLoader(&self.loader) };
    }
}

fn open(factory: &IDWriteFactory5, loader: &IDWriteInMemoryFontFileLoader, data: &FontData) -> Result<IDWriteFontFace> {
    let bytes = (*data.font).as_ref();
    // SAFETY: without an owner, the loader copies the bytes. The out parameters live through the calls.
    unsafe {
        let file = loader.CreateInMemoryFontFileReference(factory, bytes.as_ptr().cast(), bytes.len() as u32, None)?;
        let (mut supported, mut file_type, mut face_type, mut count) = (false.into(), DWRITE_FONT_FILE_TYPE_UNKNOWN, DWRITE_FONT_FACE_TYPE_UNKNOWN, 0);
        file.Analyze(&mut supported, &mut file_type, Some(&mut face_type), &mut count)?;
        factory.CreateFontFace(face_type, &[Some(file)], data.index, DWRITE_FONT_SIMULATIONS_NONE)
    }
}

/// No background, line or selection: egui has nothing left to draw once the glyphs are hidden.
pub fn only_glyphs(text: &TextShape) -> bool {
    text.underline == Stroke::NONE && text.galley.rows.iter().all(|row| row.visuals.glyph_vertex_range.len() == row.visuals.mesh.vertices.len())
}

/// Not drawn at the size or the place of the text.
fn tweaked(data: &FontData) -> bool {
    let tweak = &data.tweak;
    tweak.scale != 1.0 || tweak.y_offset != 0.0 || tweak.y_offset_factor != 0.0 || !tweak.coords.as_ref().is_empty()
}

/// Combining marks, and the scripts whose glyphs depend on their neighbors: the character does not give the glyph.
fn shaped(chr: char) -> bool {
    matches!(u32::from(chr),
        0x0300..=0x036F | 0x0590..=0x109F | 0x1700..=0x1CFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xA800..=0xABFF | 0xFB00..=0xFDFF | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0xFE70..=0xFEFF | 0x10800..=0x11FFF | 0x1E000..=0x1EFFF)
}

#[cfg(test)]
mod tests {
    use egui::text::{LayoutJob, TextFormat};
    use egui::{Context, FontId, Shape, WidgetText};

    use super::*;
    use crate::gpu::VERTEX;

    /// The text of a label at 100%, as egui hands it to the painter.
    fn label(text: impl Into<WidgetText>) -> TextShape {
        let (ctx, text) = (Context::default(), text.into());
        let mut found = None;
        for _ in 0..2 {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                ui.label(text.clone());
            });
            // egui panics on textures dropped without being painted.
            output.textures_delta.clear();
            found = output.shapes.into_iter().find_map(|clipped| match clipped.shape {
                Shape::Text(text) => Some(text),
                _ => None,
            });
        }
        found.unwrap()
    }

    fn glyphs() -> Glyphs {
        let mut glyphs = Glyphs::new().unwrap();
        glyphs.set_fonts(&FontDefinitions::default());
        glyphs.uploads.clear();
        glyphs
    }

    fn vertices(glyphs: &mut Glyphs, text: &TextShape) -> Option<Vec<u8>> {
        glyphs.vertices(text, Rect::EVERYTHING, 1.0)
    }

    fn drawn(vertices: &[u8]) -> usize {
        vertices.len() / VERTEX / 6
    }

    #[test]
    fn every_letter_is_drawn_with_its_own_subpixels() {
        let mut glyphs = glyphs();
        let text = vertices(&mut glyphs, &label("Réglages du poste")).unwrap();
        assert_eq!(drawn(&text), 15);
        assert!(glyphs.uploads.iter().any(|upload| matches!(upload, Upload::Glyph(_, rgba) if rgba.chunks(4).any(|p| p[0] != p[2]))));
    }

    /// The left edges must follow egui's own glyphs, whatever way it rounds.
    #[test]
    fn letters_stay_where_egui_puts_them() {
        let text = label("Minimum illumination, widely spaced words");
        let mut glyphs = glyphs();
        let vertices = vertices(&mut glyphs, &text).unwrap();
        let lefts = vertices.chunks(VERTEX * 6).map(|quad| f32::from_ne_bytes(quad[..4].try_into().unwrap()));
        let row = &text.galley.rows[0];
        let expected = row.glyphs.iter().filter(|glyph| !glyph.uv_rect.is_nothing()).map(|glyph| text.pos.x.round() + row.pos.x + glyph.pos.x + glyph.uv_rect.offset.x);
        for (left, expected) in lefts.zip(expected) {
            assert!((left - expected).abs() <= 2.0, "{left} instead of {expected}");
        }
    }

    #[test]
    fn each_section_has_its_color_and_font() {
        let mut job = LayoutJob::default();
        for (text, font, color) in [("é", FontId::proportional(14.0), Color32::RED), ("\nb", FontId::monospace(20.0), Color32::BLUE)] {
            job.append(text, 0.0, TextFormat::simple(font, color));
        }
        let mut glyphs = glyphs();
        let vertices = vertices(&mut glyphs, &label(job)).unwrap();
        let colors: Vec<_> = vertices.chunks(VERTEX * 6).map(|quad| quad[16..20].to_vec()).collect();
        assert_eq!(colors, [Color32::RED.to_array(), Color32::BLUE.to_array()]);
        let sizes: Vec<_> = glyphs.sprites.keys().map(|key| f32::from_bits(key.size)).collect();
        assert!(sizes.contains(&14.0) && sizes.contains(&20.0));
    }

    #[test]
    fn known_glyphs_are_not_drawn_again() {
        let mut glyphs = glyphs();
        let text = label("Printers");
        vertices(&mut glyphs, &text).unwrap();
        glyphs.uploads.clear();
        vertices(&mut glyphs, &text).unwrap();
        assert!(glyphs.uploads.is_empty());
    }

    #[test]
    fn what_directwrite_cannot_draw_alike_is_left_to_egui() {
        let mut glyphs = glyphs();
        for text in ["Print \u{1F5A8}", "e\u{301}", "\u{645}\u{631}\u{62D}"] {
            assert!(vertices(&mut glyphs, &label(text)).is_none(), "{text}");
        }
        assert!(vertices(&mut glyphs, &label(egui::RichText::new("Print").italics())).is_none());
        let mut rotated = label("Print");
        rotated.angle = 0.5;
        assert!(vertices(&mut glyphs, &rotated).is_none());
    }

    #[test]
    fn backgrounds_and_lines_stay_with_egui() {
        let rich = || egui::RichText::new("Print");
        assert!(only_glyphs(&label(rich())));
        for decorated in [rich().underline(), rich().strikethrough(), rich().background_color(Color32::RED)] {
            assert!(!only_glyphs(&label(decorated)));
        }
        let mut selected = label(rich());
        let all = egui::text_selection::CCursorRange::select_all(&selected.galley);
        egui::text_selection::visuals::paint_text_selection(&mut selected.galley, &egui::Visuals::dark(), &all, None);
        assert!(!only_glyphs(&selected));
    }

    #[test]
    fn rows_out_of_sight_are_skipped() {
        let text = label("one\ntwo\nthree");
        let second = text.galley.rows[1].rect().translate(text.pos.to_vec2()).shrink(4.0);
        assert_eq!(drawn(&glyphs().vertices(&text, second, 1.0).unwrap()), 3);
    }

    #[test]
    fn a_full_atlas_grows_on_the_next_frame() {
        let mut glyphs = glyphs();
        glyphs.atlas = Atlas::new(16);
        glyphs.start_frame(64);
        let text = label("Printers");
        assert!(vertices(&mut glyphs, &text).is_none());
        assert!(glyphs.wants_another_frame());
        glyphs.start_frame(64);
        assert!(matches!(glyphs.uploads[..], [Upload::Reset(32)]));
        // Full again at once: no endless repaint.
        glyphs.full = true;
        assert!(!glyphs.wants_another_frame());
    }

    #[test]
    fn new_fonts_replace_the_old_ones() {
        let mut glyphs = glyphs();
        vertices(&mut glyphs, &label("a")).unwrap();
        glyphs.set_fonts(&glyphs.fonts.clone());
        assert!(!glyphs.sprites.is_empty());
        glyphs.set_fonts(&FontDefinitions::empty());
        assert!(glyphs.sprites.is_empty());
        assert!(vertices(&mut glyphs, &label("a")).is_none());
    }
}
