use bytemuck::{Pod, Zeroable};

#[derive(Clone, Debug)]
pub struct MenuVisual {
    pub layer_height: String,
    pub chunk_size: String,
    pub chunk_radius: String,
    pub zombie_count: String,
    pub show_chunk_grid: bool,
    pub focused_field: usize,
    pub select_all: bool,
    pub total_chunks: u64,
    pub solid_blocks: u64,
    pub storage_mib: u64,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuTarget {
    Field(usize),
    Apply,
    Cancel,
    ToggleGrid,
}

#[derive(Clone, Copy)]
struct Rect {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl Rect {
    fn contains(self, x: f64, y: f64) -> bool {
        x >= self.x as f64
            && y >= self.y as f64
            && x < (self.x + self.width) as f64
            && y < (self.y + self.height) as f64
    }
}

struct MenuLayout {
    panel: Rect,
    fields: [Rect; 4],
    toggle_grid: Rect,
    apply: Rect,
    cancel: Rect,
    glyph_scale: f32,
}

fn menu_layout(width: u32, height: u32, scale_factor: f32) -> MenuLayout {
    let glyph_scale = (2.0 * scale_factor).clamp(1.0, 3.0);
    let screen_width = width as f32;
    let screen_height = height as f32;
    let panel_width = (460.0 * glyph_scale).min(screen_width * 0.92);
    let panel_height = (300.0 * glyph_scale).min(screen_height * 0.92);
    let panel = Rect {
        x: (screen_width - panel_width) * 0.5,
        y: (screen_height - panel_height) * 0.5,
        width: panel_width,
        height: panel_height,
    };

    let field_x = panel.x + panel.width - 112.0 * glyph_scale;
    let field_width = 96.0 * glyph_scale;
    let field_height = 20.0 * glyph_scale;
    let fields = std::array::from_fn(|index| Rect {
        x: field_x,
        y: panel.y + (54.0 + index as f32 * 27.0) * glyph_scale,
        width: field_width,
        height: field_height,
    });
    let toggle_grid = Rect {
        x: panel.x + 14.0 * glyph_scale,
        y: panel.y + 225.0 * glyph_scale,
        width: 300.0 * glyph_scale,
        height: 20.0 * glyph_scale,
    };

    let button_width = 68.0 * glyph_scale;
    let button_height = 20.0 * glyph_scale;
    let button_y = panel.y + 270.0 * glyph_scale;
    let apply = Rect {
        x: panel.x + panel.width * 0.5 - 76.0 * glyph_scale,
        y: button_y,
        width: button_width,
        height: button_height,
    };
    let cancel = Rect {
        x: panel.x + panel.width * 0.5 + 8.0 * glyph_scale,
        y: button_y,
        width: button_width,
        height: button_height,
    };

    MenuLayout {
        panel,
        fields,
        toggle_grid,
        apply,
        cancel,
        glyph_scale,
    }
}

pub fn menu_hit_test(
    width: u32,
    height: u32,
    scale_factor: f32,
    x: f64,
    y: f64,
) -> Option<MenuTarget> {
    let layout = menu_layout(width, height, scale_factor);
    for (index, rect) in layout.fields.iter().enumerate() {
        if rect.contains(x, y) {
            return Some(MenuTarget::Field(index));
        }
    }
    if layout.toggle_grid.contains(x, y) {
        return Some(MenuTarget::ToggleGrid);
    }
    if layout.apply.contains(x, y) {
        return Some(MenuTarget::Apply);
    }
    if layout.cancel.contains(x, y) {
        return Some(MenuTarget::Cancel);
    }
    None
}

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
        menu: Option<&MenuVisual>,
    ) {
        if width == 0 || height == 0 || lines.is_empty() {
            return;
        }

        let vertices = build_hud_vertices(width, height, scale_factor, lines, menu);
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
    menu: Option<&MenuVisual>,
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

    if let Some(menu) = menu {
        draw_menu(&mut vertices, width_f, height_f, scale_factor, menu);
    }

    vertices
}

fn draw_menu(
    vertices: &mut Vec<HudVertex>,
    screen_width: f32,
    screen_height: f32,
    scale_factor: f32,
    menu: &MenuVisual,
) {
    let layout = menu_layout(screen_width as u32, screen_height as u32, scale_factor);
    let panel = layout.panel;
    let scale = layout.glyph_scale;

    push_rect(
        vertices,
        panel.x,
        panel.y,
        panel.width,
        panel.height,
        screen_width,
        screen_height,
        [0.93, 0.95, 0.96, 0.99],
    );
    let border = 2.0 * scale;
    push_rect(
        vertices,
        panel.x,
        panel.y,
        panel.width,
        border,
        screen_width,
        screen_height,
        [0.08, 0.10, 0.12, 1.0],
    );
    push_rect(
        vertices,
        panel.x,
        panel.y + panel.height - border,
        panel.width,
        border,
        screen_width,
        screen_height,
        [0.08, 0.10, 0.12, 1.0],
    );
    push_rect(
        vertices,
        panel.x,
        panel.y,
        border,
        panel.height,
        screen_width,
        screen_height,
        [0.08, 0.10, 0.12, 1.0],
    );
    push_rect(
        vertices,
        panel.x + panel.width - border,
        panel.y,
        border,
        panel.height,
        screen_width,
        screen_height,
        [0.08, 0.10, 0.12, 1.0],
    );

    let text_x = panel.x + 14.0 * scale;
    push_text(
        vertices,
        text_x,
        panel.y + 12.0 * scale,
        scale,
        "CONFIGURACAO DO MUNDO - PAUSADO",
        screen_width,
        screen_height,
        [0.02, 0.03, 0.04, 1.0],
    );
    push_text(
        vertices,
        text_x,
        panel.y + 31.0 * scale,
        scale,
        "DIGITE OS VALORES. ENTER APLICA. ESC RETOMA",
        screen_width,
        screen_height,
        [0.12, 0.15, 0.17, 1.0],
    );

    let labels = [
        "ALTURA DO TERRENO:",
        "TAMANHO DO CHUNK:",
        "RAIO DE CHUNKS:",
        "QUANTIDADE DE ZUMBIS:",
    ];
    let values = [
        &menu.layer_height,
        &menu.chunk_size,
        &menu.chunk_radius,
        &menu.zombie_count,
    ];

    for index in 0..4 {
        let field = layout.fields[index];
        let focused = index == menu.focused_field;
        push_text(
            vertices,
            text_x,
            field.y + 6.0 * scale,
            scale,
            labels[index],
            screen_width,
            screen_height,
            [0.02, 0.03, 0.04, 1.0],
        );

        let field_fill = if focused && menu.select_all {
            [0.86, 0.91, 0.98, 1.0]
        } else {
            [1.0, 1.0, 1.0, 1.0]
        };
        push_rect(
            vertices,
            field.x,
            field.y,
            field.width,
            field.height,
            screen_width,
            screen_height,
            field_fill,
        );
        let field_border = if focused {
            [0.05, 0.18, 0.43, 1.0]
        } else {
            [0.35, 0.38, 0.40, 1.0]
        };
        let thickness = if focused { 2.0 * scale } else { scale };
        push_rect(
            vertices,
            field.x,
            field.y,
            field.width,
            thickness,
            screen_width,
            screen_height,
            field_border,
        );
        push_rect(
            vertices,
            field.x,
            field.y + field.height - thickness,
            field.width,
            thickness,
            screen_width,
            screen_height,
            field_border,
        );
        push_rect(
            vertices,
            field.x,
            field.y,
            thickness,
            field.height,
            screen_width,
            screen_height,
            field_border,
        );
        push_rect(
            vertices,
            field.x + field.width - thickness,
            field.y,
            thickness,
            field.height,
            screen_width,
            screen_height,
            field_border,
        );

        let value = if focused {
            format!("{}_", values[index])
        } else {
            values[index].clone()
        };
        push_text(
            vertices,
            field.x + 6.0 * scale,
            field.y + 6.0 * scale,
            scale,
            &value,
            screen_width,
            screen_height,
            [0.02, 0.03, 0.04, 1.0],
        );
    }

    push_text(
        vertices,
        text_x,
        panel.y + 165.0 * scale,
        scale,
        &format!("TOTAL DE CHUNKS: {}", menu.total_chunks),
        screen_width,
        screen_height,
        [0.02, 0.03, 0.04, 1.0],
    );
    push_text(
        vertices,
        text_x,
        panel.y + 181.0 * scale,
        scale,
        &format!("BLOCOS SOLIDOS: {}", menu.solid_blocks),
        screen_width,
        screen_height,
        [0.02, 0.03, 0.04, 1.0],
    );
    push_text(
        vertices,
        text_x,
        panel.y + 197.0 * scale,
        scale,
        &format!("MEMORIA DOS BLOCOS: {} MIB EST", menu.storage_mib),
        screen_width,
        screen_height,
        [0.02, 0.03, 0.04, 1.0],
    );

    if let Some(error) = &menu.error {
        let error_text: String = error.chars().take(55).collect();
        push_text(
            vertices,
            text_x,
            panel.y + 211.0 * scale,
            scale,
            &error_text,
            screen_width,
            screen_height,
            [0.65, 0.04, 0.04, 1.0],
        );
    }

    // Opção persistente de visualização da grade de chunks.
    let toggle = layout.toggle_grid;
    push_rect(
        vertices,
        toggle.x,
        toggle.y,
        18.0 * scale,
        18.0 * scale,
        screen_width,
        screen_height,
        [1.0, 1.0, 1.0, 1.0],
    );
    let toggle_color = [0.08, 0.12, 0.16, 1.0];
    push_rect(
        vertices,
        toggle.x,
        toggle.y,
        18.0 * scale,
        scale,
        screen_width,
        screen_height,
        toggle_color,
    );
    push_rect(
        vertices,
        toggle.x,
        toggle.y + 18.0 * scale - scale,
        18.0 * scale,
        scale,
        screen_width,
        screen_height,
        toggle_color,
    );
    push_rect(
        vertices,
        toggle.x,
        toggle.y,
        scale,
        18.0 * scale,
        screen_width,
        screen_height,
        toggle_color,
    );
    push_rect(
        vertices,
        toggle.x + 18.0 * scale - scale,
        toggle.y,
        scale,
        18.0 * scale,
        screen_width,
        screen_height,
        toggle_color,
    );
    if menu.show_chunk_grid {
        push_rect(
            vertices,
            toggle.x + 4.0 * scale,
            toggle.y + 4.0 * scale,
            10.0 * scale,
            10.0 * scale,
            screen_width,
            screen_height,
            [0.10, 0.42, 0.68, 1.0],
        );
    }
    push_text(
        vertices,
        toggle.x + 26.0 * scale,
        toggle.y + 6.0 * scale,
        scale,
        "MOSTRAR GRADE DE CHUNKS",
        screen_width,
        screen_height,
        [0.02, 0.03, 0.04, 1.0],
    );
    push_text(
        vertices,
        toggle.x + 205.0 * scale,
        toggle.y + 6.0 * scale,
        scale,
        if menu.show_chunk_grid {
            "ATIVADA"
        } else {
            "DESATIVADA"
        },
        screen_width,
        screen_height,
        [0.02, 0.03, 0.04, 1.0],
    );

    push_rect(
        vertices,
        layout.apply.x,
        layout.apply.y,
        layout.apply.width,
        layout.apply.height,
        screen_width,
        screen_height,
        [0.16, 0.32, 0.47, 1.0],
    );
    push_text(
        vertices,
        layout.apply.x + 12.0 * scale,
        layout.apply.y + 6.0 * scale,
        scale,
        "APLICAR",
        screen_width,
        screen_height,
        [1.0, 1.0, 1.0, 1.0],
    );

    push_rect(
        vertices,
        layout.cancel.x,
        layout.cancel.y,
        layout.cancel.width,
        layout.cancel.height,
        screen_width,
        screen_height,
        [0.72, 0.74, 0.76, 1.0],
    );
    push_text(
        vertices,
        layout.cancel.x + 7.0 * scale,
        layout.cancel.y + 6.0 * scale,
        scale,
        "CANCELAR",
        screen_width,
        screen_height,
        [0.02, 0.03, 0.04, 1.0],
    );
}

fn push_text(
    vertices: &mut Vec<HudVertex>,
    x: f32,
    y: f32,
    scale: f32,
    text: &str,
    screen_width: f32,
    screen_height: f32,
    color: [f32; 4],
) {
    for (character_index, character) in text.chars().enumerate() {
        let glyph = glyph_rows(character);
        let character_x = x + character_index as f32 * 6.0 * scale;

        for (row_index, row_bits) in glyph.iter().enumerate() {
            for column_index in 0..5 {
                if *row_bits & (1_u8 << (4 - column_index)) != 0 {
                    push_rect(
                        vertices,
                        character_x + column_index as f32 * scale,
                        y + row_index as f32 * scale,
                        scale,
                        scale,
                        screen_width,
                        screen_height,
                        color,
                    );
                }
            }
        }
    }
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
