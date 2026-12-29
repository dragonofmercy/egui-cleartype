//! The wgpu side.

use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll, Waker};

use egui::Rect;
use egui::epaint::{PaintCallback, PaintCallbackInfo};
use egui::mutex::Mutex;
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, RendererOptions, ScreenDescriptor, wgpu};

use super::{MAX_ATLAS, Upload, Uploads, VERTEX, gamma_ratios};

pub struct Gpu {
    /// Red, green, then blue.
    pipelines: [wgpu::RenderPipeline; 3],
    layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    gamma: [f32; 4],
    contrast: f32,
    uploads: Uploads,
    frame: Mutex<Frame>,
    pub max_atlas: u32,
}

struct Frame {
    /// The vertices of all the texts, until `finish_prepare` sends them.
    pending: Vec<u8>,
    screen: [u32; 2],
    buffer: wgpu::Buffer,
    /// `Upload::Reset` makes it, before the first glyph.
    atlas: Option<(wgpu::Texture, wgpu::BindGroup)>,
}

/// Bytes of `Uniforms` in the shader.
const UNIFORMS: u64 = 32;

// A device without any feature has no blending by subpixel: one pipeline per channel, that writes only this one and has its
// coverage as alpha. Contrast and gamma are DirectWrite's own correction, as published in Windows Terminal (MIT).
const SHADER: &str = "
struct Uniforms {
    gamma: vec4<f32>,
    screen: vec2<f32>,
    contrast: f32,
}
@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(0) @binding(1) var atlas: texture_2d<f32>;
override channel: u32;

struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) texel: vec2<f32>,
    @location(1) @interpolate(flat) color: vec4<f32>,
}

@vertex
fn vertex(@location(0) position: vec2<f32>, @location(1) texel: vec2<f32>, @location(2) color: vec4<f32>) -> Vertex {
    let screen = uniforms.screen;
    return Vertex(vec4(2.0 * position.x / screen.x - 1.0, 1.0 - 2.0 * position.y / screen.y, 0.0, 1.0), texel, color);
}

@fragment
fn fragment(in: Vertex) -> @location(0) vec4<f32> {
    let gamma = uniforms.gamma;
    var color = vec3(0.0);
    if in.color.a > 0.0 {
        color = in.color.rgb / in.color.a;
    }
    let k = uniforms.contrast * clamp(4.0 * (0.75 - dot(color, vec3(0.30, 0.59, 0.11))), 0.0, 1.0);
    var a = textureLoad(atlas, vec2<i32>(in.texel), 0).rgb;
    a = a * (k + 1.0) / (a * k + 1.0);
    a += a * (1.0 - a) * ((gamma.x * color + gamma.y) * a + (gamma.z * color + gamma.w));
    return vec4(vec3(in.color[channel] * a[channel]), in.color.a * a[channel]);
}";

impl Gpu {
    /// `options` are those of egui's renderer: the pipelines must match its render pass.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, options: RendererOptions, gamma: f32, contrast: f32, uploads: Uploads) -> Result<Self, String> {
        if !matches!(format, wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm) {
            return Err(format!("target {format:?} instead of Rgba8Unorm or Bgra8Unorm"));
        }
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        // A driver that cannot compile the pipelines.
        let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cleartype"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry { binding, visibility, ty, count: None };
        let uniforms = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let atlas = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cleartype"),
            entries: &[entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT, uniforms), entry(1, wgpu::ShaderStages::FRAGMENT, atlas)],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cleartype"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let blend = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline = |channel: u8, write_mask| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("cleartype"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: VERTEX as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4],
                    })],
                },
                primitive: Default::default(),
                depth_stencil: options.depth_stencil_format.map(|format| wgpu::DepthStencilState {
                    format,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: options.msaa_samples.max(1),
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fragment"),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &[("channel", channel.into())],
                        ..Default::default()
                    },
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState { color: blend, alpha: blend }),
                        write_mask,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let gpu = Self {
            pipelines: [pipeline(0, wgpu::ColorWrites::RED), pipeline(1, wgpu::ColorWrites::GREEN), pipeline(2, wgpu::ColorWrites::BLUE)],
            layout,
            uniforms: buffer(device, wgpu::BufferUsages::UNIFORM, UNIFORMS),
            gamma: gamma_ratios(gamma),
            contrast,
            uploads,
            frame: Mutex::new(Frame {
                pending: Vec::new(),
                screen: [0; 2],
                buffer: buffer(device, wgpu::BufferUsages::VERTEX, 0),
                atlas: None,
            }),
            max_atlas: device.limits().max_texture_dimension_2d.min(MAX_ATLAS),
        };
        // The last scope first. Outside of a browser, the answers are ready at once.
        for error in [internal.pop(), validation.pop()] {
            if let Poll::Ready(Some(error)) = pin!(error).poll(&mut Context::from_waker(Waker::noop())) {
                return Err(error.to_string());
            }
        }
        Ok(gpu)
    }

    pub fn callback(self: &Arc<Self>, rect: Rect, vertices: Vec<u8>) -> PaintCallback {
        let text = Text {
            gpu: self.clone(),
            vertices,
            offset: AtomicU64::new(0),
        };
        Callback::new_paint_callback(rect, text)
    }

    fn upload(&self, device: &wgpu::Device, queue: &wgpu::Queue, atlas: &mut Option<(wgpu::Texture, wgpu::BindGroup)>, upload: Upload) {
        match upload {
            Upload::Reset(size) => {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("cleartype"),
                    size: extent(size, size),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                let view = texture.create_view(&Default::default());
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("cleartype"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.uniforms.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                    ],
                });
                *atlas = Some((texture, bind_group));
            }
            Upload::Glyph(sprite, rgba) => {
                let Some((texture, _)) = atlas else { return };
                let mut place = texture.as_image_copy();
                place.origin = wgpu::Origin3d { x: sprite.x, y: sprite.y, z: 0 };
                let layout = wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * sprite.width),
                    rows_per_image: None,
                };
                queue.write_texture(place, &rgba, layout, extent(sprite.width, sprite.height));
            }
        }
    }
}

fn buffer(device: &wgpu::Device, usage: wgpu::BufferUsages, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("cleartype"),
        size,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d { width, height, depth_or_array_layers: 1 }
}

struct Text {
    gpu: Arc<Gpu>,
    vertices: Vec<u8>,
    /// Of its vertices, in the buffer of the frame.
    offset: AtomicU64,
}

impl CallbackTrait for Text {
    fn prepare(&self, device: &wgpu::Device, queue: &wgpu::Queue, screen: &ScreenDescriptor, _: &mut wgpu::CommandEncoder, _: &mut CallbackResources) -> Vec<wgpu::CommandBuffer> {
        let mut frame = self.gpu.frame.lock();
        for upload in self.gpu.uploads.lock().drain(..) {
            self.gpu.upload(device, queue, &mut frame.atlas, upload);
        }
        frame.screen = screen.size_in_pixels;
        self.offset.store(frame.pending.len() as u64, Ordering::Relaxed);
        frame.pending.extend_from_slice(&self.vertices);
        Vec::new()
    }

    /// The first text sends the vertices of all.
    fn finish_prepare(&self, device: &wgpu::Device, queue: &wgpu::Queue, _: &mut wgpu::CommandEncoder, _: &mut CallbackResources) -> Vec<wgpu::CommandBuffer> {
        let mut frame = self.gpu.frame.lock();
        if frame.pending.is_empty() {
            return Vec::new();
        }
        let needed = frame.pending.len() as u64;
        if frame.buffer.size() < needed {
            frame.buffer = buffer(device, wgpu::BufferUsages::VERTEX, needed.max(2 * frame.buffer.size()));
        }
        queue.write_buffer(&frame.buffer, 0, &frame.pending);
        frame.pending.clear();
        let ([x, y, z, w], [width, height]) = (self.gpu.gamma, frame.screen);
        let uniforms = [x, y, z, w, width as f32, height as f32, self.gpu.contrast, 0.0].map(f32::to_ne_bytes);
        queue.write_buffer(&self.gpu.uniforms, 0, uniforms.as_flattened());
        Vec::new()
    }

    /// egui sets its own state again afterwards, and has already set the clip rectangle.
    fn paint(&self, info: PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, _: &CallbackResources) {
        let frame = self.gpu.frame.lock();
        let Some((_, bind_group)) = &frame.atlas else { return };
        let [width, height] = info.screen_size_px;
        pass.set_viewport(0.0, 0.0, width as f32, height as f32, 0.0, 1.0);
        pass.set_bind_group(0, bind_group, &[]);
        let (start, length) = (self.offset.load(Ordering::Relaxed), self.vertices.len());
        pass.set_vertex_buffer(0, frame.buffer.slice(start..start + length as u64));
        for pipeline in &self.gpu.pipelines {
            pass.set_pipeline(pipeline);
            pass.draw(0..(length / VERTEX) as u32, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use egui::epaint::{ClippedPrimitive, Primitive};
    use egui::{Color32, pos2};
    use egui_wgpu::{Renderer, ScreenDescriptor};

    use super::super::{Sprite, quad};
    use super::*;

    const SIZE: u32 = 8;

    /// What a frame uploads, then the vertices of each of its texts.
    type Texts = (Vec<Upload>, Vec<Vec<u8>>);

    /// WARP: in every Windows, and the same pixels on every machine.
    fn device() -> (wgpu::Device, wgpu::Queue) {
        let options = wgpu::RequestAdapterOptions {
            force_fallback_adapter: true,
            ..Default::default()
        };
        let adapter = pollster::block_on(wgpu::Instance::default().request_adapter(&options)).unwrap();
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap()
    }

    /// The pixels after the last frame, painted by egui's own renderer. An error of validation panics.
    fn draw(options: RendererOptions, gamma: f32, contrast: f32, background: wgpu::Color, frames: Vec<Texts>) -> Vec<[u8; 4]> {
        let (device, queue) = device();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let uploads = Uploads::default();
        let gpu = Arc::new(Gpu::new(&device, format, options, gamma, contrast, uploads.clone()).unwrap());
        let mut renderer = Renderer::new(&device, format, options);
        let texture = |format, sample_count, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: extent(SIZE, SIZE),
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let target = texture(format, 1, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let target_view = target.create_view(&Default::default());
        let samples = (options.msaa_samples > 1).then(|| texture(format, options.msaa_samples, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default()));
        let depth = options
            .depth_stencil_format
            .map(|format| texture(format, options.msaa_samples.max(1), wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default()));
        let pixels = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT * SIZE),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let screen = ScreenDescriptor {
            size_in_pixels: [SIZE, SIZE],
            pixels_per_point: 1.0,
        };
        for (new, texts) in frames {
            uploads.lock().extend(new);
            // Smaller than the screen, as the rectangle of a text is.
            let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(7.0, 7.0));
            let jobs: Vec<_> = texts
                .into_iter()
                .map(|vertices| ClippedPrimitive {
                    clip_rect: rect,
                    primitive: Primitive::Callback(gpu.callback(rect, vertices)),
                })
                .collect();
            let mut encoder = device.create_command_encoder(&Default::default());
            renderer.update_buffers(&device, &queue, &mut encoder, &jobs, &screen);
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: samples.as_ref().unwrap_or(&target_view),
                    depth_slice: None,
                    resolve_target: samples.as_ref().map(|_| &target_view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(background),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: depth.as_ref().map(|view| wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
            let copy = wgpu::TexelCopyBufferInfo {
                buffer: &pixels,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT),
                    rows_per_image: None,
                },
            };
            encoder.copy_texture_to_buffer(target.as_image_copy(), copy, extent(SIZE, SIZE));
            queue.submit([encoder.finish()]);
        }
        pixels.map_async(wgpu::MapMode::Read, .., |mapped| mapped.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let bytes = pixels.get_mapped_range(..).unwrap();
        let rows = bytes.chunks(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
        rows.flat_map(|row| row[..SIZE as usize * 4].as_chunks().0.to_vec()).collect()
    }

    /// A glyph of one pixel.
    fn glyph(x: u32, y: u32, [red, green, blue]: [u8; 3]) -> (Sprite, Upload) {
        let sprite = Sprite { width: 1, height: 1, x, y, ..Default::default() };
        (sprite, Upload::Glyph(sprite, vec![red, green, blue, 0]))
    }

    /// The glyph, in the pixel (2, 3).
    fn one_glyph(color: Color32, coverage: [u8; 3]) -> Vec<Texts> {
        let (sprite, upload) = glyph(5, 6, coverage);
        let mut vertices = Vec::new();
        quad(&mut vertices, 2.0, 3.0, sprite, color);
        vec![(vec![Upload::Reset(16), upload], vec![vertices])]
    }

    #[track_caller]
    fn assert_pixel(pixels: &[[u8; 4]], x: u32, y: u32, expected: [u8; 4]) {
        let pixel = pixels[(y * SIZE + x) as usize];
        assert!(pixel.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1), "({x}, {y}) is {pixel:?} instead of {expected:?}");
    }

    #[test]
    fn each_subpixel_has_its_own_coverage() {
        let pixels = draw(RendererOptions::default(), 1.0, 0.0, wgpu::Color::WHITE, one_glyph(Color32::BLACK, [255, 128, 0]));
        assert_pixel(&pixels, 2, 3, [0, 127, 255, 255]);
        assert_pixel(&pixels, 3, 3, [255; 4]);
    }

    #[test]
    fn corrects_the_gamma_and_the_contrast() {
        let (gamma, contrast) = (1.8, 0.5);
        let (color, coverage) = ([200, 150, 90], [200, 128, 60]);
        let text = one_glyph(Color32::from_rgb(color[0], color[1], color[2]), coverage);
        let pixels = draw(RendererOptions::default(), gamma, contrast, wgpu::Color::WHITE, text);

        // The formula of the shader, on the CPU.
        let [x, y, z, w] = gamma_ratios(gamma);
        let [red, green, blue] = color.map(|c| f32::from(c) / 255.0);
        let k = contrast * (4.0 * (0.75 - (0.30 * red + 0.59 * green + 0.11 * blue))).clamp(0.0, 1.0);
        let on_white = |c: f32, coverage: u8| {
            let a = f32::from(coverage) / 255.0;
            let a = a * (k + 1.0) / (a * k + 1.0);
            let a = a + a * (1.0 - a) * ((x * c + y) * a + (z * c + w));
            (255.0 * (c * a + 1.0 - a)).round() as u8
        };
        assert_pixel(&pixels, 2, 3, [on_white(red, coverage[0]), on_white(green, coverage[1]), on_white(blue, coverage[2]), 255]);
    }

    #[test]
    fn translucent_text_keeps_the_alpha_of_the_window() {
        let background = wgpu::Color { a: 0.5, ..wgpu::Color::WHITE };
        let frames = one_glyph(Color32::from_rgba_premultiplied(0, 0, 0, 128), [255; 3]);
        assert_pixel(&draw(RendererOptions::default(), 1.0, 0.0, background, frames), 2, 3, [127, 127, 127, 128]);
    }

    #[test]
    fn texts_share_the_buffer_and_the_atlas_grows() {
        let mut frames = one_glyph(Color32::BLACK, [255; 3]);
        // Outside the first atlas.
        let (sprite, upload) = glyph(40, 50, [255; 3]);
        let (mut red, mut blue) = (Vec::new(), Vec::new());
        for _ in 0..1000 {
            quad(&mut red, 1.0, 1.0, sprite, Color32::RED);
        }
        quad(&mut blue, 5.0, 4.0, sprite, Color32::BLUE);
        frames.push((vec![Upload::Reset(64), upload], vec![red, blue]));
        let pixels = draw(RendererOptions::default(), 1.0, 0.0, wgpu::Color::WHITE, frames);
        assert_pixel(&pixels, 1, 1, [255, 0, 0, 255]);
        assert_pixel(&pixels, 5, 4, [0, 0, 255, 255]);
        assert_pixel(&pixels, 2, 3, [255; 4]);
    }

    #[test]
    fn matches_the_options_of_the_renderer() {
        let options = RendererOptions {
            msaa_samples: 4,
            depth_stencil_format: Some(wgpu::TextureFormat::Depth24Plus),
            ..Default::default()
        };
        let pixels = draw(options, 1.0, 0.0, wgpu::Color::WHITE, one_glyph(Color32::BLACK, [255, 128, 0]));
        assert_pixel(&pixels, 2, 3, [0, 127, 255, 255]);
    }

    #[test]
    fn refuses_an_srgb_target() {
        let format = wgpu::TextureFormat::Bgra8UnormSrgb;
        assert!(Gpu::new(&device().0, format, RendererOptions::default(), 1.0, 0.0, Uploads::default()).is_err());
    }
}
