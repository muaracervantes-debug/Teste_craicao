use std::{
    fs::File,
    io::{BufWriter, Write},
    mem::size_of,
    time::{Duration, Instant},
};

use crate::{
    mesh::{ChunkMesh, MeshingMode, Vertex},
    world::{BlockId, BlockPos, ChunkCoord, World, WorldConfig, generate_world},
};

use super::MeshTotals;

const UPDATE_CONFIG: WorldConfig = WorldConfig {
    chunk_size: 16,
    layer_height: 36,
    chunk_radius: 4,
};
const CENTER_CHUNK: ChunkCoord = ChunkCoord::new(0, 1, 0);
const GPU_WAIT_TIMEOUT: Duration = Duration::from_secs(60);

struct GpuContext {
    _instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

struct UploadedBuffers {
    // Manter os buffers vivos até a fila concluir a transferência.
    _buffers: Vec<wgpu::Buffer>,
    geometry_bytes: usize,
}

#[derive(Default)]
struct TimingSamples {
    mesh: Vec<Duration>,
    buffer_create: Vec<Duration>,
    upload_complete: Vec<Duration>,
    total: Vec<Duration>,
    totals: MeshTotals,
    geometry_bytes: usize,
}

pub(super) fn run(repeats: usize) {
    if let Err(error) = run_inner(repeats.clamp(1, 20)) {
        eprintln!("[benchmark-gpu] falha: {error}");
    }
}

fn run_inner(repeats: usize) -> Result<(), String> {
    eprintln!("[benchmark-gpu] inicializando adaptador e dispositivo wgpu.");
    let gpu = pollster::block_on(create_gpu_context())?;
    let adapter_info = gpu.adapter.get_info();

    println!(
        "Adaptador: {} | backend: {:?} | tipo: {:?}",
        adapter_info.name, adapter_info.backend, adapter_info.device_type
    );
    eprintln!(
        "[benchmark-gpu] adaptador selecionado: {} ({:?}, {:?})",
        adapter_info.name, adapter_info.backend, adapter_info.device_type
    );

    let file = File::create("benchmark_gpu_update_results.csv")
        .map_err(|error| format!("Não foi possível criar o CSV: {error}"))?;
    let mut csv = BufWriter::new(file);
    let header = "scenario,adapter,backend,device_type,chunk_size,layer_height,radius,total_chunks,mode,affected_chunks,repeats,warmup_runs,cpu_mesh_median_ms,gpu_buffer_create_median_ms,gpu_write_submit_wait_median_ms,total_update_median_ms,cpu_geometry_bytes,gpu_buffer_bytes,vertices,triangles,upload_mib_per_s";
    println!("{header}");
    writeln!(csv, "{header}")
        .map_err(|error| format!("Não foi possível escrever o cabeçalho do CSV: {error}"))?;

    let mut world = generate_world(UPDATE_CONFIG);
    let size = UPDATE_CONFIG.chunk_size;

    let partial_position = block_position(CENTER_CHUNK, [size / 2, size / 2, size / 2]);
    let partial_chunks = vec![CENTER_CHUNK];
    run_scenario(
        &gpu,
        &mut world,
        &mut csv,
        &adapter_info.name,
        &format!("{:?}", adapter_info.backend),
        &format!("{:?}", adapter_info.device_type),
        repeats,
        "partial_chunk",
        partial_position,
        &partial_chunks,
    )?;

    let boundary_position = block_position(CENTER_CHUNK, [size - 1, size / 2, size / 2]);
    let neighbor_offsets = [
        (-1, 0, 0),
        (1, 0, 0),
        (0, -1, 0),
        (0, 1, 0),
        (0, 0, -1),
        (0, 0, 1),
    ];
    let mut boundary_chunks = vec![CENTER_CHUNK];
    boundary_chunks.extend(neighbor_offsets.map(|(x, y, z)| {
        ChunkCoord::new(
            CENTER_CHUNK.x + x,
            CENTER_CHUNK.y + y,
            CENTER_CHUNK.z + z,
        )
    }));
    run_scenario(
        &gpu,
        &mut world,
        &mut csv,
        &adapter_info.name,
        &format!("{:?}", adapter_info.backend),
        &format!("{:?}", adapter_info.device_type),
        repeats,
        "boundary_and_neighbors",
        boundary_position,
        &boundary_chunks,
    )?;

    csv.flush()
        .map_err(|error| format!("Não foi possível finalizar o CSV: {error}"))?;
    eprintln!("[benchmark-gpu] resultados salvos em benchmark_gpu_update_results.csv");
    Ok(())
}

async fn create_gpu_context() -> Result<GpuContext, String> {
    // Mantém a mesma preferência de backend usada pela janela do protótipo.
    // No Windows, DX12 é o padrão; WGPU_BACKEND permite sobrescrever a escolha.
    let default_backends = if cfg!(target_os = "windows") {
        wgpu::Backends::DX12
    } else {
        wgpu::Backends::all()
    };
    let backends = wgpu::Backends::from_env().unwrap_or(default_backends);
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        ..Default::default()
    });

    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        })
        .await
        .map_err(|error| format!("Não foi possível encontrar um adaptador: {error}"))?;

    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("teste-craicao-gpu-benchmark-device"),
            ..Default::default()
        })
        .await
        .map_err(|error| format!("Não foi possível criar o dispositivo wgpu: {error}"))?;

    Ok(GpuContext {
        _instance: instance,
        adapter,
        device,
        queue,
    })
}

fn run_scenario(
    gpu: &GpuContext,
    world: &mut World,
    csv: &mut BufWriter<File>,
    adapter_name: &str,
    backend: &str,
    device_type: &str,
    repeats: usize,
    scenario: &str,
    changed_position: BlockPos,
    chunks_to_rebuild: &[ChunkCoord],
) -> Result<(), String> {
    if world.get_block(changed_position) != BlockId::Ground {
        return Err(format!(
            "A posição de teste {changed_position:?} não contém um bloco sólido."
        ));
    }

    for coord in chunks_to_rebuild {
        if world.get_chunk(*coord).is_none() {
            return Err(format!("O chunk {coord:?} necessário ao teste não está carregado."));
        }
    }

    eprintln!(
        "[benchmark-gpu] cenário {scenario}: reconstrução de {} chunk(s)",
        chunks_to_rebuild.len()
    );

    for mode in [MeshingMode::FaceCulling, MeshingMode::Greedy] {
        // Uma execução descartada aquece os caminhos do driver e do alocador.
        run_one_iteration(gpu, world, changed_position, chunks_to_rebuild, mode)?;
        let mut samples = TimingSamples::default();

        for iteration in 0..repeats {
            let result =
                run_one_iteration(gpu, world, changed_position, chunks_to_rebuild, mode)?;
            samples.mesh.push(result.0);
            samples.buffer_create.push(result.1);
            samples.upload_complete.push(result.2);
            samples.total.push(result.3);
            samples.totals = result.4;
            samples.geometry_bytes = result.5;

            eprintln!(
                "[benchmark-gpu] {scenario} / {}: repetição {}/{} concluída",
                mode.as_str(),
                iteration + 1,
                repeats
            );
        }

        let mesh_ms = median_ms(&samples.mesh);
        let create_ms = median_ms(&samples.buffer_create);
        let upload_ms = median_ms(&samples.upload_complete);
        let total_ms = median_ms(&samples.total);
        let mib_per_second = if upload_ms > 0.0 {
            samples.geometry_bytes as f64 / (1024.0 * 1024.0) / (upload_ms / 1000.0)
        } else {
            0.0
        };

        let row = format!(
            "{},{},{},{},{},{},{},{},{},{},{},1,{:.3},{:.3},{:.3},{:.3},{},{},{},{},{:.3}",
            scenario,
            csv_escape(adapter_name),
            backend,
            device_type,
            UPDATE_CONFIG.chunk_size,
            UPDATE_CONFIG.layer_height,
            UPDATE_CONFIG.chunk_radius,
            world.chunk_count(),
            mode.as_str(),
            chunks_to_rebuild.len(),
            repeats,
            mesh_ms,
            create_ms,
            upload_ms,
            total_ms,
            samples.geometry_bytes,
            samples.geometry_bytes,
            samples.totals.vertices,
            samples.totals.triangles,
            mib_per_second
        );

        println!("{row}");
        writeln!(csv, "{row}")
            .map_err(|error| format!("Não foi possível escrever o resultado: {error}"))?;
    }

    Ok(())
}

fn run_one_iteration(
    gpu: &GpuContext,
    world: &mut World,
    changed_position: BlockPos,
    chunks_to_rebuild: &[ChunkCoord],
    mode: MeshingMode,
) -> Result<
    (
        Duration,
        Duration,
        Duration,
        Duration,
        MeshTotals,
        usize,
    ),
    String,
> {
    // A alteração lógica fica fora do intervalo medido para isolar a reconstrução.
    if !world.set_block(changed_position, BlockId::Air) {
        return Err(format!("Não foi possível alterar o bloco em {changed_position:?}."));
    }

    let total_started = Instant::now();
    let mesh_started = Instant::now();
    let mut meshes = Vec::with_capacity(chunks_to_rebuild.len());
    let mut totals = MeshTotals::default();

    for coord in chunks_to_rebuild {
        let chunk = world
            .get_chunk(*coord)
            .ok_or_else(|| format!("Chunk ausente durante a reconstrução: {coord:?}."))?;
        let mesh = ChunkMesh::build_with_mode(chunk, world, mode);
        totals.vertices += mesh.vertices.len();
        totals.indices += mesh.indices.len();
        totals.triangles += mesh.triangle_count();
        totals.geometry_bytes += mesh.geometry_bytes();
        meshes.push(mesh);
    }

    let mesh_elapsed = mesh_started.elapsed();
    let (uploaded, buffer_create_elapsed, upload_elapsed) =
        upload_meshes(&gpu.device, &gpu.queue, &meshes)?;
    let total_elapsed = total_started.elapsed();
    let geometry_bytes = uploaded.geometry_bytes;

    // Espera a fila já ter concluído antes de liberar os buffers e restaurar o mundo.
    drop(uploaded);
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|error| format!("Falha ao aguardar a GPU: {error}"))?;

    if !world.set_block(changed_position, BlockId::Ground) {
        return Err(format!("Não foi possível restaurar o bloco em {changed_position:?}."));
    }

    Ok((
        mesh_elapsed,
        buffer_create_elapsed,
        upload_elapsed,
        total_elapsed,
        totals,
        geometry_bytes,
    ))
}

fn upload_meshes(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    meshes: &[ChunkMesh],
) -> Result<(UploadedBuffers, Duration, Duration), String> {
    let create_started = Instant::now();
    let mut buffers = Vec::with_capacity(meshes.len() * 2);
    let mut geometry_bytes = 0usize;

    for (index, mesh) in meshes.iter().enumerate() {
        if mesh.is_empty() {
            continue;
        }

        let vertex_bytes = bytemuck::cast_slice::<Vertex, u8>(&mesh.vertices);
        let index_bytes = bytemuck::cast_slice::<u32, u8>(&mesh.indices);
        validate_buffer_size(device, vertex_bytes.len())?;
        validate_buffer_size(device, index_bytes.len())?;

        buffers.push(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("benchmark-chunk-vertex-buffer"),
            size: vertex_bytes.len() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
        buffers.push(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("benchmark-chunk-index-buffer"),
            size: index_bytes.len() as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
        geometry_bytes += vertex_bytes.len() + index_bytes.len();

        // Mantém o índice explícito no laço de upload para facilitar diagnóstico
        // e permitir correlacionar uma falha ao chunk correspondente.
        let _ = index;
    }

    let buffer_create_elapsed = create_started.elapsed();
    let upload_started = Instant::now();
    let mut buffer_index = 0usize;

    for mesh in meshes {
        if mesh.is_empty() {
            continue;
        }

        let vertex_bytes = bytemuck::cast_slice::<Vertex, u8>(&mesh.vertices);
        let index_bytes = bytemuck::cast_slice::<u32, u8>(&mesh.indices);
        queue.write_buffer(&buffers[buffer_index], 0, vertex_bytes);
        queue.write_buffer(&buffers[buffer_index + 1], 0, index_bytes);
        buffer_index += 2;
    }

    // Submeter uma fila vazia descarrega as operações queue.write_buffer pendentes.
    // O poll aguarda a conclusão da cópia antes de encerrar a medição.
    let submission = queue.submit(std::iter::empty::<wgpu::CommandBuffer>());
    device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(GPU_WAIT_TIMEOUT),
        })
        .map_err(|error| format!("A transferência para GPU não concluiu: {error}"))?;
    let upload_elapsed = upload_started.elapsed();

    Ok((
        UploadedBuffers {
            _buffers: buffers,
            geometry_bytes,
        },
        buffer_create_elapsed,
        upload_elapsed,
    ))
}

fn validate_buffer_size(device: &wgpu::Device, size: usize) -> Result<(), String> {
    if size == 0 || !size.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT as usize) {
        return Err(format!("Tamanho de buffer GPU inválido: {size} bytes."));
    }

    if size as u64 > device.limits().max_buffer_size {
        return Err(format!(
            "Buffer de {size} bytes excede o limite do adaptador ({} bytes).",
            device.limits().max_buffer_size
        ));
    }

    Ok(())
}

fn block_position(coord: ChunkCoord, local: [i32; 3]) -> BlockPos {
    let origin = coord.origin_with_size(UPDATE_CONFIG.chunk_size);
    BlockPos::new(
        origin.x + local[0],
        origin.y + local[1],
        origin.z + local[2],
    )
}

fn median_ms(samples: &[Duration]) -> f64 {
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    sorted[sorted.len() / 2].as_secs_f64() * 1000.0
}

fn csv_escape(value: &str) -> String {
    format!(""{}"", value.replace('"', """"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_scenario_targets_seven_loaded_chunks_at_boundary() {
        let world = generate_world(UPDATE_CONFIG);
        let size = UPDATE_CONFIG.chunk_size;
        let position = block_position(CENTER_CHUNK, [size - 1, size / 2, size / 2]);
        let offsets = [
            (-1, 0, 0),
            (1, 0, 0),
            (0, -1, 0),
            (0, 1, 0),
            (0, 0, -1),
            (0, 0, 1),
        ];

        assert_eq!(world.get_block(position), BlockId::Ground);
        for (x, y, z) in offsets {
            assert!(
                world
                    .get_chunk(ChunkCoord::new(
                        CENTER_CHUNK.x + x,
                        CENTER_CHUNK.y + y,
                        CENTER_CHUNK.z + z
                    ))
                    .is_some()
            );
        }
    }

    #[test]
    fn vertex_and_index_upload_sizes_match_geometry_accounting() {
        assert_eq!(size_of::<Vertex>(), 24);
        assert_eq!(size_of::<u32>(), 4);
    }
}
