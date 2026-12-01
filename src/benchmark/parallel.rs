use std::{
    fs::File,
    io::{BufWriter, Write},
    thread,
    time::{Duration, Instant},
};

use crate::{
    mesh::{ChunkMesh, MeshingMode},
    world::{Chunk, World, WorldConfig, generate_world},
};

use super::{MeshTotals, median};

const THREAD_COUNTS: [usize; 4] = [1, 2, 4, 8];
const PARALLEL_CONFIG: WorldConfig = WorldConfig {
    chunk_size: 16,
    layer_height: 4,
    chunk_radius: 8,
};

pub(super) fn run(repeats: usize) {
    let world = generate_world(PARALLEL_CONFIG);
    let file = match File::create("benchmark_parallel_results.csv") {
        Ok(file) => file,
        Err(error) => {
            eprintln!(
                "[benchmark-parallel] não foi possível criar benchmark_parallel_results.csv: {error}"
            );
            return;
        }
    };
    let mut csv_file = BufWriter::new(file);
    let header = "chunk_size,layer_height,radius,chunks,mode,threads,meshing_median_ms,serial_baseline_ms,speedup,parallel_efficiency_pct,vertices,triangles,geometry_bytes";
    println!("{header}");
    if let Err(error) = writeln!(csv_file, "{header}") {
        eprintln!("[benchmark-parallel] erro ao escrever cabeçalho: {error}");
        return;
    }

    eprintln!(
        "[benchmark-parallel] mundo preparado: {} chunks; threads testadas: {:?}; repetições: {repeats}",
        world.chunk_count(),
        THREAD_COUNTS
    );

    for mode in [MeshingMode::FaceCulling, MeshingMode::Greedy] {
        let mut serial_baseline_ms = None;
        let mut reference_totals = None;

        for requested_threads in THREAD_COUNTS {
            let mut samples = Vec::with_capacity(repeats);
            let mut measured_totals = MeshTotals::default();

            for iteration in 0..repeats {
                let (elapsed, totals) =
                    measure_meshes(&world, mode, requested_threads);
                samples.push(elapsed);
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

            let elapsed_ms = median(samples).as_secs_f64() * 1000.0;
            let baseline_ms = serial_baseline_ms.unwrap_or(elapsed_ms);
            let speedup = baseline_ms / elapsed_ms.max(f64::EPSILON);
            let efficiency_pct = speedup / requested_threads as f64 * 100.0;

            if requested_threads == 1 {
                serial_baseline_ms = Some(elapsed_ms);
            }

            let row = format!(
                "{},{},{},{},{},{},{:.3},{:.3},{:.3},{:.1},{},{},{}",
                PARALLEL_CONFIG.chunk_size,
                PARALLEL_CONFIG.layer_height,
                PARALLEL_CONFIG.chunk_radius,
                world.chunk_count(),
                mode.as_str(),
                requested_threads,
                elapsed_ms,
                baseline_ms,
                speedup,
                efficiency_pct,
                measured_totals.vertices,
                measured_totals.triangles,
                measured_totals.geometry_bytes
            );

            println!("{row}");
            if let Err(error) = writeln!(csv_file, "{row}") {
                eprintln!("[benchmark-parallel] erro ao escrever resultado: {error}");
                return;
            }
        }
    }

    if let Err(error) = csv_file.flush() {
        eprintln!("[benchmark-parallel] erro ao finalizar CSV: {error}");
        return;
    }

    eprintln!("[benchmark-parallel] resultados salvos em benchmark_parallel_results.csv");
}

/// Mede a reconstrução de todas as malhas CPU. A preparação e a ordenação
/// dos chunks ficam fora do intervalo cronometrado; criação e junção das
/// threads fazem parte do tempo das execuções paralelas.
fn measure_meshes(
    world: &World,
    mode: MeshingMode,
    requested_threads: usize,
) -> (Duration, MeshTotals) {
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
        return (started.elapsed(), totals);
    }

    let started = Instant::now();
    let totals = thread::scope(|scope| {
        let mut handles = Vec::with_capacity(worker_count);

        for worker_index in 0..worker_count {
            let chunk_list = &chunks;
            handles.push(scope.spawn(move || {
                let mut local_totals = MeshTotals::default();

                // Distribuição determinística em rodízio para equilibrar a quantidade
                // de chunks atribuída a cada worker.
                for chunk in chunk_list.iter().skip(worker_index).step_by(worker_count) {
                    local_totals.include(ChunkMesh::build_with_mode(chunk, world, mode));
                }

                local_totals
            }));
        }

        let mut combined = MeshTotals::default();
        for handle in handles {
            combined.merge(
                handle
                    .join()
                    .expect("Worker de benchmark de malhas terminou com panic."),
            );
        }
        combined
    });

    (started.elapsed(), totals)
}
