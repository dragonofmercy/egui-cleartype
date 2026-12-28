//! The OpenGL side.

use egui::Color32;
use egui_glow::glow::{self, HasContext};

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

/// Its objects go with the context, when the last window closes.
pub struct Gpu {
    program: glow::Program,
    screen: Option<glow::UniformLocation>,
    array: glow::VertexArray,
    buffer: glow::Buffer,
    texture: glow::Texture,
    pub max_atlas: u32,
}

const VERTEX_SHADER: &str = "#version 330
uniform vec2 screen;
layout(location = 0) in vec2 position;
layout(location = 1) in vec2 texel;
layout(location = 2) in vec4 color;
out vec2 v_texel;
flat out vec4 v_color;
void main() {
    gl_Position = vec4(2.0 * position.x / screen.x - 1.0, 1.0 - 2.0 * position.y / screen.y, 0.0, 1.0);
    v_texel = texel;
    v_color = color;
}";

// The second output is the coverage of each of the three subpixels. Contrast and gamma are DirectWrite's own correction, as
// published in Windows Terminal (MIT).
const FRAGMENT_SHADER: &str = "#version 330
uniform sampler2D atlas;
uniform vec4 gamma;
uniform float contrast;
in vec2 v_texel;
flat in vec4 v_color;
layout(location = 0, index = 0) out vec4 ink;
layout(location = 0, index = 1) out vec4 coverage;
void main() {
    vec3 color = v_color.a > 0.0 ? v_color.rgb / v_color.a : vec3(0.0);
    float k = contrast * clamp(4.0 * (0.75 - dot(color, vec3(0.30, 0.59, 0.11))), 0.0, 1.0);
    vec3 a = texelFetch(atlas, ivec2(v_texel), 0).rgb;
    a = a * (k + 1.0) / (a * k + 1.0);
    a += a * (1.0 - a) * ((gamma.x * color + gamma.y) * a + (gamma.z * color + gamma.w));
    ink = vec4(v_color.rgb * a, 0.0);
    coverage = vec4(v_color.a * a, 0.0);
}";

impl Gpu {
    pub fn new(gl: &glow::Context, gamma: f32, contrast: f32) -> Result<Self, String> {
        let version = gl.version();
        if version.is_embedded || (version.major, version.minor) < (3, 3) {
            return Err(format!("version {}.{} instead of 3.3", version.major, version.minor));
        }
        // SAFETY: the caller made the context current, and every pointer is an offset in the bound buffer.
        unsafe {
            let program = gl.create_program()?;
            for (kind, source) in [(glow::VERTEX_SHADER, VERTEX_SHADER), (glow::FRAGMENT_SHADER, FRAGMENT_SHADER)] {
                let shader = gl.create_shader(kind)?;
                gl.shader_source(shader, source);
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    return Err(gl.get_shader_info_log(shader));
                }
                gl.attach_shader(program, shader);
                gl.delete_shader(shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program));
            }
            gl.use_program(Some(program));
            gl.uniform_1_i32(gl.get_uniform_location(program, "atlas").as_ref(), 0);
            gl.uniform_4_f32_slice(gl.get_uniform_location(program, "gamma").as_ref(), &gamma_ratios(gamma));
            gl.uniform_1_f32(gl.get_uniform_location(program, "contrast").as_ref(), contrast);
            gl.use_program(None);

            // `Upload::Reset` gives it its size, before the first glyph.
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            // No mipmaps, or the texture is incomplete.
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
            gl.bind_texture(glow::TEXTURE_2D, None);

            let array = gl.create_vertex_array()?;
            let buffer = gl.create_buffer()?;
            gl.bind_vertex_array(Some(array));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            for (index, size, kind, offset) in [(0, 2, glow::FLOAT, 0), (1, 2, glow::FLOAT, 8), (2, 4, glow::UNSIGNED_BYTE, 16)] {
                gl.enable_vertex_attrib_array(index);
                gl.vertex_attrib_pointer_f32(index, size, kind, kind == glow::UNSIGNED_BYTE, VERTEX as i32, offset);
            }
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            Ok(Self {
                screen: gl.get_uniform_location(program, "screen"),
                program,
                array,
                buffer,
                texture,
                max_atlas: (gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) as u32).min(MAX_ATLAS),
            })
        }
    }

    /// egui sets its own state again afterwards, and has already set the clip rectangle.
    pub fn paint(&self, gl: &glow::Context, [width, height]: [u32; 2], uploads: impl Iterator<Item = Upload>, vertices: &[u8]) {
        // SAFETY: called by egui's painter with the context current; the slices have the sizes given.
        unsafe {
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
            for upload in uploads {
                match upload {
                    Upload::Reset(size) => gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, size as i32, size as i32, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(None)),
                    Upload::Glyph(sprite, rgba) => {
                        let (x, y, width, height) = (sprite.x as i32, sprite.y as i32, sprite.width as i32, sprite.height as i32);
                        gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, x, y, width, height, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(&rgba)));
                    }
                }
            }
            gl.viewport(0, 0, width as i32, height as i32);
            gl.use_program(Some(self.program));
            gl.uniform_2_f32(self.screen.as_ref(), width as f32, height as f32);
            // Each subpixel is mixed by its own coverage. The alpha of the window does not change.
            gl.blend_func_separate(glow::ONE, glow::ONE_MINUS_SRC1_COLOR, glow::ZERO, glow::ONE);
            gl.bind_vertex_array(Some(self.array));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.buffer));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, vertices, glow::STREAM_DRAW);
            gl.draw_arrays(glow::TRIANGLES, 0, (vertices.len() / VERTEX) as i32);
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
        }
    }
}

/// The six vertices of a glyph, as the attributes of `Gpu::new` read them.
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
