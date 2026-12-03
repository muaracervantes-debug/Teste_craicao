use std::{
    fs::File,
    io::{BufWriter, Write},
    sync::{Arc, Barrier},
    thread,
    time::{Duration, Instant},
};

use crate::{
    mesh::{ChunkMesh, MeshingMode},
    world::{Chunk, ChunkCoord, World, WorldConfig, generate_chunk},
};

use super::{BenchmarkTerrain, MeshTotals, median};

const CHUNK_SIZES: [i32; 3] = [8, 16, 32];
const THREAD_COUNTS: [usize; 4] = [1, 2, 4, 8];
const BASE_CONFIG: WorldConfig = WorldConfig {
    chunk_size: 16,
    layer_height: 64,
    chunk_radius: 1,
};

pub(super) fn run(repeats: usize, terrain: BenchmarkTerrain) -> Result<(), String> {
    let file = File::create("benchmark_parallel_world.csv")
        .map_err(|error| format!("Não foi possível criar benchmark_parallel_world.csv: {error}"))?;
    let mut csv = BufWriter::new(file);
    let header = "stage,chunk_size,layer_height,terrain_mode,terrain_seed,world_width_blocks,world_depth_blocks,world_height_blocks,chunks_x,chunks_z,chunks_y,total_chunks,mode,repeats,threads,end_to_end_median_ms,phase_median_ms,serial_phase_median_ms,speedup,efficiency_pct,vertices,triangles,geometry_bytes";
    println!("{header}");
    writeln!(csv, "{header}").map_err(|error| format!("Erro ao escrever cabeçalho: {error}"))?;

    for chunk_size in CHUNK_SIZES {
        let config = terrain.apply_config(WorldConfig {
            chunk_size,
            ..BASE_CONFIG
        })?;
        let shape = terrain.world_shape(config)?;
        let coordinates = chunk_coordinates(shape);

        eprintln!(
            "[benchmark-parallel-world] chunk={chunk_size}; mundo {}x{}x{}; {} chunks; threads={THREAD_COUNTS:?}",
            shape.width_blocks,
            shape.depth_blocks,
            shape.height_blocks,
            coordinates.len()
        );

        let mut generation_baseline_ms = None;
        for threads in THREAD_COUNTS {
            let mut end_to_end_samples = Vec::with_capacity(repeats);
            let mut phase_samples = Vec::with_capacity(repeats);
            for repeat in 0..repeats {
                let (world, end_to_end, phase) =
                    generate_world_parallel(terrain, config, &coordinates, threads);
                end_to_end_samples.push(end_to_end);
                phase_samples.push(phase);
                if world.chunk_count() != shape.total_chunks() {
                    return Err(format!(
                        "Geração paralela incompleta: esperado {} chunks, recebido {}.",
                        shape.total_chunks(),
                        world.chunk_count()
                    ));
                }
                std::hint::black_box(world.chunk_count());
                eprintln!(
                    "[benchmark-parallel-world] geração chunk={chunk_size}, threads={threads}: repetição {}/{}",
                    repeat + 1,
                    repeats
                );
            }

            let end_to_end_ms = median(end_to_end_samples).as_secs_f64() * 1000.0;
            let phase_ms = median(phase_samples).as_secs_f64() * 1000.0;
            let baseline = generation_baseline_ms.unwrap_or(phase_ms);
            let speedup = baseline / phase_ms.max(f64::EPSILON);
            let efficiency = speedup / threads as f64 * 100.0;
            if threads == 1 {
                generation_baseline_ms = Some(phase_ms);
            }

            let row = format!(
                "generation,{},{},{},{},{},{},{},{},{},{},{},none,{},{},{:.3},{:.3},{:.3},{:.3},{:.1},0,0,0",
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
                repeats,
                threads,
                end_to_end_ms,
                phase_ms,
                baseline,
                speedup,
                efficiency
            );
            println!("{row}");
            writeln!(csv, "{row}")
                .map_err(|error| format!("Erro ao escrever resultado: {error}"))?;
        }

        // A geração de referência fica fora da medição de reconstrução das malhas.
        let world = terrain.generate_world(config)?;
        for mode in [
            MeshingMode::FaceCulling,
            MeshingMode::Greedy,
            MeshingMode::BinaryGreedy,
            MeshingMode::StreamingBinaryGreedy,
        ] {
            let mut serial_baseline_ms = None;
            let mut expected_totals = None;

            for threads in THREAD_COUNTS {
                let mut end_to_end_samples = Vec::with_capacity(repeats);
                let mut phase_samples = Vec::with_capacity(repeats);
                let mut totals = MeshTotals::default();

                for repeat in 0..repeats {
                    let (end_to_end, phase, measured) =
                        rebuild_meshes_parallel(&world, mode, threads);
                    end_to_end_samples.push(end_to_end);
                    phase_samples.push(phase);
                    totals = measured;

                    if let Some(expected) = expected_totals {
                        if expected != totals {
                            return Err(format!(
                                "A geometria de {} mudou entre {} e {} threads.",
                                mode.as_str(),
                                if threads == 1 { 1 } else { threads },
                                threads
                            ));
                        }
                    } else {
                        expected_totals = Some(totals);
                    }

                    eprintln!(
                        "[benchmark-parallel-world] reconstrução {} chunk={chunk_size}, threads={threads}: repetição {}/{}",
                        mode.as_str(),
                        repeat + 1,
                        repeats
                    );
                }

                let end_to_end_ms = median(end_to_end_samples).as_secs_f64() * 1000.0;
                let phase_ms = median(phase_samples).as_secs_f64() * 1000.0;
                let baseline = serial_baseline_ms.unwrap_or(phase_ms);
                let speedup = baseline / phase_ms.max(f64::EPSILON);
                let efficiency = speedup / threads as f64 * 100.0;
                if threads == 1 {
                    serial_baseline_ms = Some(phase_ms);
                }

                let row = format!(
                    "remeshing,{},{},{},{},{},{},{},{},{},{},{},{},{},{},{:.3},{:.3},{:.3},{:.3},{:.1},{},{},{}",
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
                    mode.as_str(),
                    repeats,
                    threads,
                    end_to_end_ms,
                    phase_ms,
                    baseline,
                    speedup,
                    efficiency,
                    totals.vertices,
                    totals.triangles,
                    totals.geometry_bytes
                );
                println!("{row}");
                writeln!(csv, "{row}")
                    .map_err(|error| format!("Erro ao escrever resultado: {error}"))?;
            }
        }
    }

    csv.flush()
        .map_err(|error| format!("Erro ao finalizar CSV: {error}"))?;
    eprintln!("[benchmark-parallel-world] resultados salvos em benchmark_parallel_world.csv");
    Ok(())
}

fn chunk_coordinates(shape: super::BenchmarkWorldShape) -> Vec<ChunkCoord> {
    let mut coordinates = Vec::with_capacity(shape.total_chunks());
    for y in 0..shape.chunks_y as i32 {
        for z in shape.min_chunk_z..shape.min_chunk_z + shape.chunks_z as i32 {
            for x in shape.min_chunk_x..shape.min_chunk_x + shape.chunks_x as i32 {
                coordinates.push(ChunkCoord::new(x, y, z));
            }
        }
    }
    coordinates
}

fn generate_world_parallel(
    terrain: BenchmarkTerrain,
    config: WorldConfig,
    coordinates: &[ChunkCoord],
    requested_threads: usize,
) -> (World, Duration, Duration) {
    let worker_count = requested_threads.clamp(1, coordinates.len().max(1));
    let end_to_end_started = Instant::now();
    let mut generated = Vec::with_capacity(coordinates.len());

    let phase_elapsed = if worker_count == 1 {
        let phase_started = Instant::now();
        generated.extend(
            coordinates
                .iter()
                .map(|&coord| generate_chunk(config, coord, terrain.mode, terrain.seed())),
        );
        phase_started.elapsed()
    } else {
        let (batches, elapsed) = thread::scope(|scope| {
            let mut handles = Vec::with_capacity(worker_count);
            let barrier = Arc::new(Barrier::new(worker_count + 1));

            for worker_index in 0..worker_count {
                let start_barrier = Arc::clone(&barrier);
                handles.push(scope.spawn(move || {
                    start_barrier.wait();
                    coordinates
                        .iter()
                        .skip(worker_index)
                        .step_by(worker_count)
                        .map(|&coord| generate_chunk(config, coord, terrain.mode, terrain.seed()))
                        .collect::<Vec<Chunk>>()
                }));
            }

            let phase_started = Instant::now();
            barrier.wait();
            let batches = handles
                .into_iter()
                .map(|handle| {
                    handle
                        .join()
                        .expect("Worker de geração paralela terminou com panic.")
                })
                .collect::<Vec<_>>();
            (batches, phase_started.elapsed())
        });

        for batch in batches {
            generated.extend(batch);
        }
        elapsed
    };

    let mut world = World::with_config(generated.len(), config);
    for chunk in generated {
        world.insert_chunk(chunk);
    }

    let end_to_end_elapsed = end_to_end_started.elapsed();
    (world, end_to_end_elapsed, phase_elapsed)
}

fn rebuild_meshes_parallel(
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
    let (totals, phase) = thread::scope(|scope| {
        let mut handles = Vec::with_capacity(worker_count);
        let barrier = Arc::new(Barrier::new(worker_count + 1));

        for worker_index in 0..worker_count {
            let chunk_list = &chunks;
            let start_barrier = Arc::clone(&barrier);
            handles.push(scope.spawn(move || {
                start_barrier.wait();
                let mut local = MeshTotals::default();
                for chunk in chunk_list.iter().skip(worker_index).step_by(worker_count) {
                    local.include(ChunkMesh::build_with_mode(chunk, world, mode));
                }
                local
            }));
        }

        let phase_started = Instant::now();
        barrier.wait();

        let mut combined = MeshTotals::default();
        for handle in handles {
            combined.merge(
                handle
                    .join()
                    .expect("Worker de reconstrução paralela terminou com panic."),
            );
        }
        (combined, phase_started.elapsed())
    });

    (end_to_end_started.elapsed(), phase, totals)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::TerrainMode;

    #[test]
    fn parallel_chunk_generation_matches_sequential_generation() {
        let terrain = BenchmarkTerrain::new(TerrainMode::Heightmap, 2026, Some(64));
        let config = terrain
            .apply_config(WorldConfig {
                chunk_size: 8,
                ..BASE_CONFIG
            })
            .unwrap();
        let shape = terrain.world_shape(config).unwrap();
        let coordinates = chunk_coordinates(shape);
        let expected = terrain.generate_world(config).unwrap();

        for threads in THREAD_COUNTS {
            let (actual, _, _) = generate_world_parallel(terrain, config, &coordinates, threads);
            assert_eq!(actual.chunk_count(), expected.chunk_count());

            for chunk in expected.chunks() {
                let generated = actual.get_chunk(chunk.coord()).unwrap();
                assert_eq!(generated.block_bytes(), chunk.block_bytes());
            }
        }
    }
}
