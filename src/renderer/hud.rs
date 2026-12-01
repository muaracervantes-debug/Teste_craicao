use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct HudVertex {
    position: [f32; 2],
    color: [f32; 4],
}

pub struct HudOverlay {
    pipeline: wgpu::RenderPipeline,
    vertex_buffer: wgpu::Buffer,
    vertex_capacity: u64,
}

impl HudOverlay {
    pub fn new(device: &wgpu::Device, surface_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("performance-hud-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/hud.wgsl").into()),
        });

        let attributes = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("performance-hud-pipeline"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<HudVertex>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attributes,
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: surface_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let vertex_capacity = 1024 * 1024;
        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("performance-hud-vertices"),
            size: vertex_capacity,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            pipeline,
            vertex_buffer,
            vertex_capacity,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        scale_factor: f32,
        lines: &[String],
    ) {
        if width == 0 || height == 0 || lines.is_empty() {
            return;
        }

        let vertices = build_hud_vertices(width, height, scale_factor, lines);
        if vertices.is_empty() {
            return;
        }

        let vertex_bytes = bytemuck::cast_slice(&vertices);
        let required_capacity = vertex_bytes.len() as u64;
        if required_capacity > self.vertex_capacity {
            self.vertex_capacity = required_capacity.next_power_of_two();
            self.vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("performance-hud-vertices"),
                size: self.vertex_capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }

        queue.write_buffer(&self.vertex_buffer, 0, vertex_bytes);

        let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("performance-hud-render-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        render_pass.set_pipeline(&self.pipeline);
        render_pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        render_pass.draw(0..vertices.len() as u32, 0..1);
    }
}

fn build_hud_vertices(
    width: u32,
    height: u32,
    scale_factor: f32,
    lines: &[String],
) -> Vec<HudVertex> {
    let width_f = width as f32;
    let height_f = height as f32;
    let scale = (2.0 * scale_factor).clamp(1.0, 4.0);
    let padding = 6.0 * scale;
    let character_step = 6.0 * scale;
    let line_height = 9.0 * scale;
    let maximum_characters = ((width_f - padding * 2.0) / character_step)
        .floor()
        .max(1.0) as usize;

    let mut wrapped_lines = Vec::new();
    for line in lines {
        let characters: Vec<char> = line.chars().collect();
        if characters.is_empty() {
            wrapped_lines.push(String::new());
            continue;
        }

        for chunk in characters.chunks(maximum_characters) {
            wrapped_lines.push(chunk.iter().collect::<String>());
        }
    }

    let panel_height = padding * 2.0 + line_height * wrapped_lines.len() as f32;
    let mut vertices = Vec::with_capacity(16_384);

    push_rect(
        &mut vertices,
        0.0,
        0.0,
        width_f,
        panel_height,
        width_f,
        height_f,
        [0.92, 0.94, 0.95, 0.96],
    );

    for (line_index, line) in wrapped_lines.iter().enumerate() {
        let y = padding + line_index as f32 * line_height;
        for (character_index, character) in line.chars().enumerate() {
            let x = padding + character_index as f32 * character_step;
            let glyph = glyph_rows(character);

            for (row_index, row_bits) in glyph.iter().enumerate() {
                for column_index in 0..5 {
                    let mask = 1 << (4 - column_index);
                    if *row_bits & (1_u8 << (4 - column_index)) != 0 {
                        push_rect(
                            &mut vertices,
                            x + column_index as f32 * scale,
                            y + row_index as f32 * scale,
                            scale,
                            scale,
                            width_f,
                            height_f,
                            [0.015, 0.02, 0.025, 1.0],
                        );
                    }
                }
            }
        }
    }

    vertices
}

fn push_rect(
    vertices: &mut Vec<HudVertex>,
    x: f32,
    y: f32,
    rect_width: f32,
    rect_height: f32,
    screen_width: f32,
    screen_height: f32,
    color: [f32; 4],
) {
    let left = (x / screen_width) * 2.0 - 1.0;
    let right = ((x + rect_width) / screen_width) * 2.0 - 1.0;
    let top = 1.0 - (y / screen_height) * 2.0;
    let bottom = 1.0 - ((y + rect_height) / screen_height) * 2.0;

    let top_left = HudVertex {
        position: [left, top],
        color,
    };
    let top_right = HudVertex {
        position: [right, top],
        color,
    };
    let bottom_left = HudVertex {
        position: [left, bottom],
        color,
    };
    let bottom_right = HudVertex {
        position: [right, bottom],
        color,
    };

    vertices.extend_from_slice(&[
        top_left,
        bottom_left,
        top_right,
        top_right,
        bottom_left,
        bottom_right,
    ]);
}

fn glyph_rows(character: char) -> [u8; 7] {
    match character.to_ascii_uppercase() {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 15],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'J' => [7, 2, 2, 2, 2, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 21, 19, 17, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 21, 10],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 16, 30, 1, 1, 30],
        '6' => [14, 16, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 1, 14],
        ':' => [0, 4, 4, 0, 4, 4, 0],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        '%' => [17, 2, 4, 8, 17, 0, 0],
        '/' => [1, 2, 2, 4, 8, 8, 16],
        '|' => [4, 4, 4, 4, 4, 4, 4],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '_' => [0, 0, 0, 0, 0, 0, 31],
        '(' => [2, 4, 8, 8, 8, 4, 2],
        ')' => [8, 4, 2, 2, 2, 4, 8],
        '=' => [0, 31, 0, 31, 0, 0, 0],
        '+' => [0, 4, 4, 31, 4, 4, 0],
        '*' => [0, 17, 10, 4, 10, 17, 0],
        '?' => [14, 17, 1, 2, 4, 0, 4],
        ',' => [0, 0, 0, 0, 4, 4, 8],
        ' ' => [0; 7],
        _ => [14, 17, 1, 2, 4, 0, 4],
    }
}
