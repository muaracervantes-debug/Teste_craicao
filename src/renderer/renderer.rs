use std::{collections::HashMap, mem::size_of};

use bytemuck::{Pod, Zeroable};
use glam::Mat4;
use wgpu::util::DeviceExt;
use winit::window::Window;

use super::hud::HudOverlay;
use crate::{
    mesh::{ChunkMesh, Vertex},
    world::{ChunkCoord, WorldConfig},
    zombies::ZombieRenderInstance,
};

struct GpuChunk {
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    index_count: u32,
    vertex_bytes: usize,
    index_bytes: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CameraUniform {
    view_projection: [[f32; 4]; 4],
}

const ZOMBIE_INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32, 2 => Float32x3];

fn zombie_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: size_of::<ZombieRenderInstance>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &ZOMBIE_INSTANCE_ATTRIBUTES,
    }
}

struct DepthTarget {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}

impl DepthTarget {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("chunk-world-depth"),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth24Plus,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        Self {
            _texture: texture,
            view,
        }
    }
}

/// Recursos gráficos compartilhados e malhas enviadas à GPU.
pub struct Renderer {
    pipeline: wgpu::RenderPipeline,
    zombie_pipeline: wgpu::RenderPipeline,
    border_pipeline: wgpu::RenderPipeline,
    border_buffer: Option<wgpu::Buffer>,
    border_vertex_count: u32,
    border_memory_bytes: usize,
    show_chunk_borders: bool,
    camera_buffer: wgpu::Buffer,
    camera_bind_group: wgpu::BindGroup,
    depth: DepthTarget,
    chunks: HashMap<ChunkCoord, GpuChunk>,
    triangle_count: usize,
    gpu_memory_bytes: usize,
    hud: HudOverlay,
    zombie_buffer: wgpu::Buffer,
    zombie_instance_count: u32,
    zombie_buffer_capacity_instances: usize,
    zombie_buffer_bytes: usize,
}

impl Renderer {
    pub fn new(
        device: &wgpu::Device,
        surface_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Self {
        let camera_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("chunk-world-camera-uniform"),
            contents: bytemuck::bytes_of(&CameraUniform::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("chunk-world-camera-layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(size_of::<CameraUniform>() as u64),
                },
                count: None,
            }],
        });

        let camera_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("chunk-world-camera-bind-group"),
            layout: &camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            }],
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("chunk-world-terrain-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/terrain.wgsl").into()),
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("chunk-world-pipeline-layout"),
            bind_group_layouts: &[Some(&camera_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("chunk-world-terrain-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(Vertex::layout())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth24Plus,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: surface_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let border_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("chunk-world-borders-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(Vertex::layout())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth24Plus,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: surface_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let zombie_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("zombie-instanced-disc-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/zombies.wgsl").into()),
        });
        let zombie_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("zombie-instanced-disc-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &zombie_shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(zombie_instance_layout())],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth24Plus,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &zombie_shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: surface_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let zombie_buffer_capacity_instances = 1;
        let zombie_buffer_bytes =
            zombie_buffer_capacity_instances * size_of::<ZombieRenderInstance>();
        let zombie_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("zombie-instanced-disc-data"),
            size: zombie_buffer_bytes as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            pipeline,
            zombie_pipeline,
            border_pipeline,
            border_buffer: None,
            border_vertex_count: 0,
            border_memory_bytes: 0,
            show_chunk_borders: true,
            camera_buffer,
            camera_bind_group,
            depth: DepthTarget::new(device, width, height),
            chunks: HashMap::new(),
            triangle_count: 0,
            gpu_memory_bytes: 0,
            hud: HudOverlay::new(device, surface_format),
            zombie_buffer,
            zombie_instance_count: 0,
            zombie_buffer_capacity_instances,
            zombie_buffer_bytes,
        }
    }

    pub fn upload_chunk(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        coord: ChunkCoord,
        mesh: &ChunkMesh,
    ) {
        self.remove_chunk(coord);
        if mesh.is_empty() {
            return;
        }

        let vertex_contents = bytemuck::cast_slice(&mesh.vertices);
        let index_contents = bytemuck::cast_slice(&mesh.indices);

        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("chunk-terrain-vertices"),
            size: vertex_contents.len() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let index_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("chunk-terrain-indices"),
            size: index_contents.len() as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // Os writes ficam enfileirados e são submetidos antes do próximo draw.
        queue.write_buffer(&vertex_buffer, 0, vertex_contents);
        queue.write_buffer(&index_buffer, 0, index_contents);

        let vertex_bytes = mesh.vertices.len() * size_of::<Vertex>();
        let index_bytes = mesh.indices.len() * size_of::<u32>();
        self.triangle_count += mesh.triangle_count();
        self.gpu_memory_bytes += vertex_bytes + index_bytes;
        self.chunks.insert(
            coord,
            GpuChunk {
                vertex_buffer,
                index_buffer,
                index_count: mesh.indices.len() as u32,
                vertex_bytes,
                index_bytes,
            },
        );
    }

    /// Atualiza o buffer de instâncias; cada registro descreve um disco e o quad é gerado no shader.
    pub fn update_zombies(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        instances: &[ZombieRenderInstance],
    ) {
        const MAX_INSTANCES: usize = 10_001;
        let count = instances.len().min(MAX_INSTANCES);

        if count > self.zombie_buffer_capacity_instances {
            let capacity = count.next_power_of_two().min(MAX_INSTANCES);
            self.zombie_buffer_bytes = capacity * size_of::<ZombieRenderInstance>();
            self.zombie_buffer_capacity_instances = capacity;
            self.zombie_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("zombie-instanced-disc-data"),
                size: self.zombie_buffer_bytes as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }

        if count > 0 {
            queue.write_buffer(
                &self.zombie_buffer,
                0,
                bytemuck::cast_slice(&instances[..count]),
            );
        }
        self.zombie_instance_count = count as u32;
    }

    /// Remove os buffers de um chunk e atualiza as estimativas de GPU.
    pub fn remove_chunk(&mut self, coord: ChunkCoord) {
        if let Some(chunk) = self.chunks.remove(&coord) {
            self.triangle_count = self
                .triangle_count
                .saturating_sub(chunk.index_count as usize / 3);
            self.gpu_memory_bytes = self
                .gpu_memory_bytes
                .saturating_sub(chunk.vertex_bytes + chunk.index_bytes);
        }
    }

    pub fn set_chunk_borders_visible(&mut self, visible: bool) {
        self.show_chunk_borders = visible;
    }

    pub fn zombie_buffer_capacity_bytes(&self) -> usize {
        self.zombie_buffer_bytes
    }

    /// Gera e envia uma grade 3D única para delimitar os volumes dos chunks.
    /// Toda a grade usa um único buffer e uma única chamada de desenho.
    pub fn set_chunk_borders(
        &mut self,
        device: &wgpu::Device,
        config: WorldConfig,
        center: ChunkCoord,
    ) {
        let vertices = build_chunk_border_vertices(config, center);
        self.border_vertex_count = vertices.len() as u32;
        self.border_memory_bytes = std::mem::size_of_val(vertices.as_slice());

        self.border_buffer = if vertices.is_empty() {
            None
        } else {
            Some(
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("chunk-world-borders-vertices"),
                    contents: bytemuck::cast_slice(&vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                }),
            )
        };
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.depth = DepthTarget::new(device, width, height);
        }
    }

    /// Descarta todas as malhas do mundo anterior antes de reconstruir o terreno.
    pub fn clear_chunks(&mut self) {
        self.chunks.clear();
        self.triangle_count = 0;
        self.gpu_memory_bytes = 0;
        self.border_buffer = None;
        self.border_vertex_count = 0;
        self.border_memory_bytes = 0;
    }

    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    pub fn triangle_count(&self) -> usize {
        self.triangle_count
    }

    /// Estimativa dos buffers de geometria do terreno/bordas e das instâncias dos zumbis.
    /// Não inclui alocação interna, alinhamento ou recursos auxiliares do driver.
    pub fn gpu_memory_bytes(&self) -> usize {
        self.gpu_memory_bytes + self.border_memory_bytes + self.zombie_buffer_bytes
    }

    /// Renderiza o terreno carregado e o lote de zumbis em uma textura offscreen.
    /// O benchmark usa esse caminho sem janela, HUD ou sincronização de apresentação.
    pub fn render_offscreen(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_view: &wgpu::TextureView,
        view_projection: Mat4,
    ) -> wgpu::SubmissionIndex {
        let camera_uniform = CameraUniform {
            view_projection: view_projection.to_cols_array_2d(),
        };
        queue.write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&camera_uniform));

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("chunk-world-offscreen-benchmark-encoder"),
        });
        {
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("chunk-world-offscreen-benchmark-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.42,
                            g: 0.57,
                            b: 0.66,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth.view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            render_pass.set_pipeline(&self.pipeline);
            render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
            for chunk in self.chunks.values() {
                render_pass.set_vertex_buffer(0, chunk.vertex_buffer.slice(..));
                render_pass
                    .set_index_buffer(chunk.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                render_pass.draw_indexed(0..chunk.index_count, 0, 0..1);
            }
            if self.zombie_instance_count > 0 {
                render_pass.set_pipeline(&self.zombie_pipeline);
                render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
                render_pass.set_vertex_buffer(0, self.zombie_buffer.slice(..));
                render_pass.draw(0..6, 0..self.zombie_instance_count);
            }
        }

        queue.submit([encoder.finish()])
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_view: &wgpu::TextureView,
        surface_texture: wgpu::SurfaceTexture,
        window: &Window,
        view_projection: Mat4,
        hud_lines: &[String],
        menu: Option<&super::hud::MenuVisual>,
        scale_factor: f32,
    ) {
        let camera_uniform = CameraUniform {
            view_projection: view_projection.to_cols_array_2d(),
        };
        queue.write_buffer(&self.camera_buffer, 0, bytemuck::bytes_of(&camera_uniform));

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("chunk-world-render-encoder"),
        });

        {
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("chunk-world-render-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.42,
                            g: 0.57,
                            b: 0.66,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth.view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            render_pass.set_pipeline(&self.pipeline);
            render_pass.set_bind_group(0, &self.camera_bind_group, &[]);

            for chunk in self.chunks.values() {
                render_pass.set_vertex_buffer(0, chunk.vertex_buffer.slice(..));
                render_pass
                    .set_index_buffer(chunk.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
                render_pass.draw_indexed(0..chunk.index_count, 0, 0..1);
            }

            if self.zombie_instance_count > 0 {
                render_pass.set_pipeline(&self.zombie_pipeline);
                render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
                render_pass.set_vertex_buffer(0, self.zombie_buffer.slice(..));
                render_pass.draw(0..6, 0..self.zombie_instance_count);
            }

            if self.show_chunk_borders {
                if let Some(border_buffer) = &self.border_buffer {
                    render_pass.set_pipeline(&self.border_pipeline);
                    render_pass.set_bind_group(0, &self.camera_bind_group, &[]);
                    render_pass.set_vertex_buffer(0, border_buffer.slice(..));
                    render_pass.draw(0..self.border_vertex_count, 0..1);
                }
            }
        }

        let window_size = window.inner_size();
        self.hud.draw(
            device,
            queue,
            &mut encoder,
            target_view,
            window_size.width,
            window_size.height,
            scale_factor,
            hud_lines,
            menu,
        );

        queue.submit([encoder.finish()]);
        window.pre_present_notify();
        queue.present(surface_texture);
    }
}

fn build_chunk_border_vertices(config: WorldConfig, center: ChunkCoord) -> Vec<Vertex> {
    let chunk_size = config.chunk_size;
    let side_chunks = config.chunk_radius * 2 + 1;
    let vertical_chunks = config.vertical_chunk_count() as i32;

    let min_x = (center.x - config.chunk_radius) * chunk_size;
    let max_x = (center.x + config.chunk_radius + 1) * chunk_size;
    let min_z = (center.z - config.chunk_radius) * chunk_size;
    let max_z = (center.z + config.chunk_radius + 1) * chunk_size;
    let max_y = vertical_chunks * chunk_size;
    let color = [1.0, 0.72, 0.16];
    let mut vertices = Vec::new();

    // Arestas verticais nos cruzamentos da grade horizontal.
    for grid_x in 0..=side_chunks {
        let x = (min_x + grid_x * chunk_size) as f32;
        for grid_z in 0..=side_chunks {
            let z = (min_z + grid_z * chunk_size) as f32;
            vertices.push(Vertex::new([x, 0.0, z], color));
            vertices.push(Vertex::new([x, max_y as f32, z], color));
        }
    }

    // Linhas horizontais nos planos que separam as camadas verticais.
    for grid_y in 0..=vertical_chunks {
        let y = (grid_y * chunk_size) as f32;

        for grid_z in 0..=side_chunks {
            let z = (min_z + grid_z * chunk_size) as f32;
            vertices.push(Vertex::new([min_x as f32, y, z], color));
            vertices.push(Vertex::new([max_x as f32, y, z], color));
        }

        for grid_x in 0..=side_chunks {
            let x = (min_x + grid_x * chunk_size) as f32;
            vertices.push(Vertex::new([x, y, min_z as f32], color));
            vertices.push(Vertex::new([x, y, max_z as f32], color));
        }
    }

    vertices
}

#[cfg(test)]
mod border_tests {
    use super::*;

    #[test]
    fn default_world_border_grid_has_expected_vertex_count() {
        let vertices =
            build_chunk_border_vertices(WorldConfig::default(), ChunkCoord::new(0, 0, 0));

        // 100 arestas verticais + 40 horizontais, dois vértices por aresta.
        assert_eq!(vertices.len(), 280);
        assert_eq!(vertices.len() % 2, 0);
    }

    #[test]
    fn border_grid_covers_all_vertical_chunk_layers() {
        let config = WorldConfig {
            chunk_size: 4,
            layer_height: 9,
            chunk_radius: 1,
        };
        let vertices = build_chunk_border_vertices(config, ChunkCoord::new(0, 0, 0));

        // 16 arestas verticais + 32 horizontais, dois vértices por aresta.
        assert_eq!(vertices.len(), 96);
        assert!(vertices.iter().any(|vertex| vertex.position[1] == 12.0));
        assert!(vertices.iter().any(|vertex| vertex.position[0] == -4.0));
        assert!(vertices.iter().any(|vertex| vertex.position[0] == 8.0));
    }
}
