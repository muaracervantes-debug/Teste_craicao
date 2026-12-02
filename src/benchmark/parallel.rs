use std::{
    fs::File,
    io::{BufWriter, Write},
    sync::Barrier,
    thread,
    time::{Duration, Instant},
};

use crate::{
    mesh::{ChunkMesh, MeshingMode},
    world::{Chunk, World, WorldConfig},
};

use super::{BenchmarkTerrain, MeshTotals, median};

const THREAD_COUNTS: [usize; 4] = [1, 2, 4, 8];
const PARALLEL_CONFIG: WorldConfig = WorldConfig {
    chunk_size: 16,
    layer_height: 64,
    chunk_radius: 1,
};

pub(super) fn run(repeats: usize, terrain: BenchmarkTerrain) -> Result<(), String> {
    let config = terrain.apply_config(PARALLEL_CONFIG)?;
    let shape = terrain.world_shape(config)?;
    let world = terrain.generate_world(config)?;
    let file = File::create("benchmark_parallel_results.csv").map_err(|error| {
        format!("Não foi possível criar benchmark_parallel_results.csv: {error}")
    })?;
    let mut csv_file = BufWriter::new(file);
    let header = "chunk_size,layer_height,terrain_mode,terrain_seed,world_width_blocks,world_depth_blocks,world_height_blocks,chunks_x,chunks_z,chunks_y,chunks,mode,repeats,threads,end_to_end_median_ms,mesh_phase_median_ms,serial_mesh_phase_ms,mesh_phase_speedup,mesh_phase_efficiency_pct,end_to_end_speedup,vertices,triangles,geometry_bytes";
    println!("{header}");
    writeln!(csv_file, "{header}")
        .map_err(|error| format!("Erro ao escrever cabeçalho: {error}"))?;

    eprintln!(
        "[benchmark-parallel] terreno {} | seed {} | altura {} | mundo preparado: {} chunks; threads testadas: {:?}; repetições: {repeats}",
        terrain.mode_name(),
        terrain.seed(),
        config.layer_height,
        world.chunk_count(),
        THREAD_COUNTS
    );

    for mode in [
        MeshingMode::FaceCulling,
        MeshingMode::Greedy,
        MeshingMode::BinaryGreedy,
        MeshingMode::StreamingBinaryGreedy,
    ] {
        let mut serial_mesh_phase_ms = None;
        let mut serial_end_to_end_ms = None;
        let mut reference_totals = None;

        for requested_threads in THREAD_COUNTS {
            let mut end_to_end_samples = Vec::with_capacity(repeats);
            let mut mesh_phase_samples = Vec::with_capacity(repeats);
            let mut measured_totals = MeshTotals::default();

            for iteration in 0..repeats {
                let (end_to_end, mesh_phase, totals) =
                    measure_meshes(&world, mode, requested_threads);
                end_to_end_samples.push(end_to_end);
                mesh_phase_samples.push(mesh_phase);
                measured_totals = totals;

                eprintln!(
                    "[benchmark-parallel] {} / {} threads: repetição {}/{} concluída",
                    mode.as_str(),
                    requested_threads,
                    iteration + 1,
                    repeats
                );
            }

            if let Some(expected) = reference_totals {
                assert_eq!(
                    expected, measured_totals,
                    "A geometria construída mudou ao variar a quantidade de threads."
                );
            } else {
                reference_totals = Some(measured_totals);
            }

            let end_to_end_ms = median(end_to_end_samples).as_secs_f64() * 1000.0;
            let mesh_phase_ms = median(mesh_phase_samples).as_secs_f64() * 1000.0;
            let baseline_mesh_ms = serial_mesh_phase_ms.unwrap_or(mesh_phase_ms);
            let baseline_total_ms = serial_end_to_end_ms.unwrap_or(end_to_end_ms);
            let mesh_phase_speedup = baseline_mesh_ms / mesh_phase_ms.max(f64::EPSILON);
            let mesh_phase_efficiency = mesh_phase_speedup / requested_threads as f64 * 100.0;
            let end_to_end_speedup = baseline_total_ms / end_to_end_ms.max(f64::EPSILON);

            if requested_threads == 1 {
                serial_mesh_phase_ms = Some(mesh_phase_ms);
                serial_end_to_end_ms = Some(end_to_end_ms);
            }

            let row = format!(
                "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{:.3},{:.3},{:.3},{:.3},{:.1},{:.3},{},{},{}",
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
                world.chunk_count(),
                mode.as_str(),
                repeats,
                requested_threads,
                end_to_end_ms,
                mesh_phase_ms,
                baseline_mesh_ms,
                mesh_phase_speedup,
                mesh_phase_efficiency,
                end_to_end_speedup,
                measured_totals.vertices,
                measured_totals.triangles,
                measured_totals.geometry_bytes
            );

            println!("{row}");
            writeln!(csv_file, "{row}")
                .map_err(|error| format!("Erro ao escrever resultado: {error}"))?;
        }
    }

    csv_file
        .flush()
        .map_err(|error| format!("Erro ao finalizar CSV: {error}"))?;

    eprintln!("[benchmark-parallel] resultados salvos em benchmark_parallel_results.csv");
    Ok(())
}

/// Mede a reconstrução de todas as malhas CPU.
/// A preparação e a ordenação ficam fora da medição.
/// Para múltiplas threads, end_to_end inclui criação e junção; mesh_phase
/// começa somente depois que todos os workers foram criados e aguardam a barreira.
fn measure_meshes(
    world: &World,
    mode: MeshingMode,
    requested_threads: usize,
) -> (Duration, Duration, MeshTotals) {
    let mut chunks: Vec<&Chunk> = world.chunks().collect();
    chunks.sort_unstable_by_key(|chunk| {
        let coord = chunk.coord();
        (coord.x, coord.y, coord.z)
    });

    let worker_count = requested_threads.clamp(1, chunks.len().max(1));

    if worker_count == 1 {
        let started = Instant::now();
        let mut totals = MeshTotals::default();
        for chunk in &chunks {
            totals.include(ChunkMesh::build_with_mode(chunk, world, mode));
        }
        let elapsed = started.elapsed();
        return (elapsed, elapsed, totals);
    }

    let end_to_end_started = Instant::now();
    let barrier = Barrier::new(worker_count + 1);
    let (totals, mesh_phase_elapsed) = thread::scope(|scope| {
        let mut handles = Vec::with_capacity(worker_count);

        for worker_index in 0..worker_count {
            let chunk_list = &chunks;
            let start_barrier = &barrier;
            handles.push(scope.spawn(move || {
                start_barrier.wait();
                let mut local_totals = MeshTotals::default();

                // Distribuição determinística em rodízio para equilibrar a quantidade
                // de chunks atribuída a cada worker.
                for chunk in chunk_list.iter().skip(worker_index).step_by(worker_count) {
                    local_totals.include(ChunkMesh::build_with_mode(chunk, world, mode));
                }

                local_totals
            }));
        }

        // Todos os workers já foram criados. A barreira separa o custo de
        // inicialização do tempo dedicado à construção concorrente das malhas.
        let mesh_phase_started = Instant::now();
        barrier.wait();

        let mut combined = MeshTotals::default();
        for handle in handles {
            combined.merge(
                handle
                    .join()
                    .expect("Worker de benchmark de malhas terminou com panic."),
            );
        }
        (combined, mesh_phase_started.elapsed())
    });

    (end_to_end_started.elapsed(), mesh_phase_elapsed, totals)
}
