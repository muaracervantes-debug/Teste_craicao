use std::{
    fs::File,
    io::{BufWriter, Write},
    time::{Duration, Instant},
};

use glam::{Mat4, Vec3, camera::rh};

use crate::{
    mesh::{ChunkMesh, MeshingMode},
    renderer::Renderer,
    world::{ChunkCoord, WorldConfig},
};

use super::{BenchmarkTerrain, MeshTotals, median};

const RENDER_WIDTH: u32 = 960;
const RENDER_HEIGHT: u32 = 540;
const RADII: [i32; 3] = [1, 2, 4];
const MODES: [MeshingMode; 4] = [
    MeshingMode::FaceCulling,
    MeshingMode::Greedy,
    MeshingMode::BinaryGreedy,
    MeshingMode::StreamingBinaryGreedy,
];
const GPU_TIMEOUT: Duration = Duration::from_secs(60);

pub(super) fn run(repeats: usize, terrain: BenchmarkTerrain) -> Result<(), String> {
    eprintln!("[benchmark-rendering] inicializando adaptador gráfico.");
    let (instance, adapter, device, queue) = pollster::block_on(create_device())?;
    let adapter_info = adapter.get_info();

    let config = terrain.apply_config(WorldConfig {
        chunk_size: 16,
        layer_height: 64,
        chunk_radius: 1,
    })?;
    let shape = terrain.world_shape(config)?;
    let world = terrain.generate_world(config)?;

    let color_texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("terrain-render-benchmark-color-target"),
        size: wgpu::Extent3d {
            width: RENDER_WIDTH,
            height: RENDER_HEIGHT,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let color_view = color_texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut renderer = Renderer::new(
        &device,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        RENDER_WIDTH,
        RENDER_HEIGHT,
    );
    let view_projection = camera_matrix();

    let file = File::create("benchmark_rendering.csv")
        .map_err(|error| format!("Não foi possível criar benchmark_rendering.csv: {error}"))?;
    let mut csv = BufWriter::new(file);
    let header = "radius_chunks,chunk_size,layer_height,terrain_mode,terrain_seed,world_width_blocks,world_depth_blocks,world_height_blocks,chunks_x,chunks_z,chunks_y,total_chunks,visible_chunks,mode,repeats,render_width,render_height,adapter,backend,vertices,triangles,geometry_bytes,cpu_mesh_median_ms,gpu_upload_median_ms,offscreen_frame_median_ms,equivalent_fps";
    println!("{header}");
    writeln!(csv, "{header}").map_err(|error| format!("Erro ao escrever cabeçalho: {error}"))?;

    for radius in RADII {
        let mut visible_chunks: Vec<_> = world
            .chunks()
            .filter(|chunk| {
                let coord = chunk.coord();
                coord.x.abs() <= radius && coord.z.abs() <= radius
            })
            .collect();
        visible_chunks.sort_unstable_by_key(|chunk| {
            let coord = chunk.coord();
            (coord.y, coord.z, coord.x)
        });

        for mode in MODES {
            renderer.clear_chunks();
            let mut mesh_samples = Vec::with_capacity(repeats);
            let mut upload_samples = Vec::with_capacity(repeats);
            let mut frame_samples = Vec::with_capacity(repeats);
            let mut totals = MeshTotals::default();

            // Repete a criação das malhas e o envio à GPU para registrar a mediana.
            // As malhas permanecem residentes durante as medições de quadro.
            for pass in 0..repeats {
                renderer.clear_chunks();
                let mesh_started = Instant::now();
                let mut current_totals = MeshTotals::default();
                let mut meshes = Vec::with_capacity(visible_chunks.len());
                for chunk in &visible_chunks {
                    let mesh = ChunkMesh::build_with_mode(chunk, &world, mode);
                    current_totals.vertices += mesh.vertices.len();
                    current_totals.indices += mesh.indices.len();
                    current_totals.triangles += mesh.triangle_count();
                    current_totals.geometry_bytes += mesh.geometry_bytes();
                    meshes.push((chunk.coord(), mesh));
                }
                mesh_samples.push(mesh_started.elapsed());
                totals = current_totals;

                let upload_started = Instant::now();
                for (coord, mesh) in &meshes {
                    renderer.upload_chunk(&device, &queue, *coord, mesh);
                }
                let submission = queue.submit(std::iter::empty::<wgpu::CommandBuffer>());
                wait_for_gpu(&device, submission)?;
                upload_samples.push(upload_started.elapsed());

                eprintln!(
                    "[benchmark-rendering] raio={} {}: preparação {}/{}",
                    radius,
                    mode.as_str(),
                    pass + 1,
                    repeats
                );
            }

            // Uma execução de aquecimento, descartada das estatísticas.
            let warmup = renderer.render_offscreen(&device, &queue, &color_view, view_projection);
            wait_for_gpu(&device, warmup)?;

            for frame in 0..repeats {
                let started = Instant::now();
                let submission =
                    renderer.render_offscreen(&device, &queue, &color_view, view_projection);
                wait_for_gpu(&device, submission)?;
                frame_samples.push(started.elapsed());
                eprintln!(
                    "[benchmark-rendering] raio={} {}: quadro {}/{}",
                    radius,
                    mode.as_str(),
                    frame + 1,
                    repeats
                );
            }

            let mesh_ms = median(mesh_samples).as_secs_f64() * 1000.0;
            let upload_ms = median(upload_samples).as_secs_f64() * 1000.0;
            let frame_ms = median(frame_samples).as_secs_f64() * 1000.0;
            let equivalent_fps = if frame_ms > 0.0 {
                1000.0 / frame_ms
            } else {
                0.0
            };
            let row = format!(
                "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{:.3},{:.3},{:.3},{:.2}",
                radius,
                config.chunk_size,
                config.layer_height,
                terrain.mode_name(),
                terrain.seed(),
                shape.width_blocks,
                shape.depth_blocks,
                shape.height_blocks,
                shape.chunks_x,
                shape.chunks_z,
                shape.chunks_y,
                shape.total_chunks(),
                renderer.chunk_count(),
                mode.as_str(),
                repeats,
                RENDER_WIDTH,
                RENDER_HEIGHT,
                csv_escape(&adapter_info.name),
                format!("{:?}", adapter_info.backend),
                totals.vertices,
                totals.triangles,
                totals.geometry_bytes,
                mesh_ms,
                upload_ms,
                frame_ms,
                equivalent_fps
            );
            println!("{row}");
            writeln!(csv, "{row}")
                .map_err(|error| format!("Erro ao escrever resultado: {error}"))?;
        }
    }

    csv.flush()
        .map_err(|error| format!("Erro ao finalizar CSV: {error}"))?;
    eprintln!(
        "[benchmark-rendering] adaptador={} backend={:?}; resultados em benchmark_rendering.csv",
        adapter_info.name, adapter_info.backend
    );
    drop(renderer);
    drop(queue);
    drop(device);
    drop(adapter);
    drop(instance);
    Ok(())
}

async fn create_device()
-> Result<(wgpu::Instance, wgpu::Adapter, wgpu::Device, wgpu::Queue), String> {
    let default_backends = if cfg!(target_os = "windows") {
        wgpu::Backends::DX12
    } else {
        wgpu::Backends::all()
    };
    let backends = wgpu::Backends::from_env().unwrap_or(default_backends);
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            ..Default::default()
        })
        .await
        .map_err(|error| {
            format!("Não foi possível encontrar adaptador para renderização: {error}")
        })?;
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("terrain-render-benchmark-device"),
            ..Default::default()
        })
        .await
        .map_err(|error| {
            format!("Não foi possível criar dispositivo para renderização: {error}")
        })?;
    Ok((instance, adapter, device, queue))
}

fn camera_matrix() -> Mat4 {
    let eye = Vec3::new(170.0, 145.0, 170.0);
    let target = Vec3::new(0.0, 18.0, 0.0);
    let view = rh::view::look_at_mat4(eye, target, Vec3::Y);
    let projection = rh::proj::directx::perspective(
        48.0_f32.to_radians(),
        RENDER_WIDTH as f32 / RENDER_HEIGHT as f32,
        0.1,
        600.0,
    );
    projection * view
}

fn wait_for_gpu(device: &wgpu::Device, submission: wgpu::SubmissionIndex) -> Result<(), String> {
    device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(GPU_TIMEOUT),
        })
        .map_err(|error| format!("A renderização offscreen não concluiu: {error}"))?;
    Ok(())
}

fn csv_escape(value: &str) -> String {
    value.replace(',', "_").replace('"', "_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_camera_matrix_is_finite() {
        assert!(
            camera_matrix()
                .to_cols_array()
                .iter()
                .all(|value| value.is_finite())
        );
    }

    #[test]
    fn visible_radius_counts_expected_chunks_in_benchmark_world() {
        let shape =
            super::super::BenchmarkTerrain::new(crate::world::TerrainMode::Flat, 2026, None)
                .world_shape(WorldConfig {
                    chunk_size: 16,
                    layer_height: 64,
                    chunk_radius: 1,
                })
                .unwrap();
        assert_eq!(shape.total_chunks(), 256);
        let counts: Vec<usize> = RADII
            .iter()
            .map(|radius| {
                let side = (2 * radius + 1).min(8) as usize;
                side * side * shape.chunks_y
            })
            .collect();
        assert_eq!(counts, vec![36, 100, 256]);
    }
}
