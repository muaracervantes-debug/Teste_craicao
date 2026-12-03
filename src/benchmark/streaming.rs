use std::{
    collections::HashSet,
    fs,
    fs::File,
    io::{BufWriter, Write},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::world::{ChunkCoord, ChunkStore, ChunkWorkerPool, World, WorldConfig};

use super::BenchmarkTerrain;

const STREAM_GRACE: Duration = Duration::from_millis(12);
const STREAM_TIMEOUT: Duration = Duration::from_secs(120);
const WORKER_COUNT: usize = 4;
const MOVEMENT_PATH: [(i32, i32); 10] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (2, 1),
    (2, 2),
    (1, 2),
    (0, 2),
    (-1, 2),
    (-1, 1),
    (-1, 0),
];

pub(super) fn run(_repeats: usize, terrain: BenchmarkTerrain) -> Result<(), String> {
    let config = terrain.apply_config(WorldConfig {
        chunk_size: 16,
        layer_height: 64,
        chunk_radius: 4,
    })?;
    let shape = terrain.world_shape(config)?;
    let root = temporary_root();
    let store = ChunkStore::new(&root, config, terrain.mode, terrain.seed());
    let pool = ChunkWorkerPool::new(WORKER_COUNT);
    let mut world = World::with_config(shape.total_chunks(), config);
    let file = File::create("benchmark_streaming.csv")
        .map_err(|error| format!("Não foi possível criar benchmark_streaming.csv: {error}"))?;
    let mut csv = BufWriter::new(file);
    let header = "step,center_x,center_z,chunk_size,layer_height,terrain_mode,terrain_seed,world_width_blocks,world_depth_blocks,world_height_blocks,chunks_x,chunks_z,chunks_y,total_chunks,workers,requested_chunks,requests_rejected,cancelled_queued_jobs,loaded_during_grace,stale_results_discarded,pending_after_grace,loaded_after_grace,step_budget_ms,max_pending_observed,final_region_drain_ms";
    println!("{header}");
    writeln!(csv, "{header}").map_err(|error| format!("Erro ao escrever cabeçalho: {error}"))?;

    let mut generation = 0_u64;
    let mut pending_current = HashSet::new();
    let mut stale_discarded_total = 0usize;
    let mut max_pending = 0usize;

    for (step, (offset_x, offset_z)) in MOVEMENT_PATH.into_iter().enumerate() {
        let desired = desired_region(shape, offset_x, offset_z);
        let desired_set: HashSet<ChunkCoord> = desired.iter().copied().collect();

        let unload: Vec<ChunkCoord> = world
            .chunks()
            .map(|chunk| chunk.coord())
            .filter(|coord| !desired_set.contains(coord))
            .collect();
        for coord in unload {
            world.remove_chunk(coord);
        }

        let cancelled = pool.cancel_pending();
        pending_current.clear();
        generation = generation.wrapping_add(1);

        let mut order = desired.clone();
        order.sort_unstable_by_key(|coord| {
            let dx = coord.x - (offset_x + shape.min_chunk_x + shape.chunks_x as i32 / 2);
            let dz = coord.z - (offset_z + shape.min_chunk_z + shape.chunks_z as i32 / 2);
            (dx * dx + dz * dz, coord.y, coord.z, coord.x)
        });

        let mut requested = 0usize;
        let mut rejected = 0usize;
        for coord in order {
            if world.get_chunk(coord).is_some() {
                continue;
            }
            if pool.request(
                config,
                coord,
                terrain.mode,
                terrain.seed(),
                generation,
                store.clone(),
            ) {
                requested += 1;
                pending_current.insert(coord);
            } else {
                rejected += 1;
            }
        }

        max_pending = max_pending.max(pending_current.len());
        let step_started = Instant::now();
        let grace_deadline = step_started + STREAM_GRACE;
        let mut loaded_during_grace = 0usize;
        let mut stale_this_step = 0usize;

        while Instant::now() < grace_deadline {
            let mut received_any = false;
            while let Some(result) = pool.try_recv() {
                received_any = true;
                let coord = result.chunk.coord();
                if result.generation == generation && desired_set.contains(&coord) {
                    pending_current.remove(&coord);
                    if world.get_chunk(coord).is_none() {
                        world.insert_chunk(result.chunk);
                        loaded_during_grace += 1;
                    }
                } else {
                    stale_this_step += 1;
                    stale_discarded_total += 1;
                }
            }
            if !received_any {
                thread::sleep(Duration::from_millis(1));
            }
        }

        max_pending = max_pending.max(pending_current.len());
        let elapsed_ms = step_started.elapsed().as_secs_f64() * 1000.0;
        eprintln!(
            "[benchmark-streaming] passo {}/{}: pedidos={}, carregados={}, pendentes={}, obsoletos={}",
            step + 1,
            MOVEMENT_PATH.len(),
            requested,
            loaded_during_grace,
            pending_current.len(),
            stale_this_step
        );

        let row = format!(
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{:.3},{},0",
            step + 1,
            offset_x,
            offset_z,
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
            pool.worker_count(),
            requested,
            rejected,
            cancelled,
            loaded_during_grace,
            stale_this_step,
            pending_current.len(),
            world.chunk_count(),
            elapsed_ms,
            max_pending
        );
        println!("{row}");
        writeln!(csv, "{row}").map_err(|error| format!("Erro ao escrever resultado: {error}"))?;
    }

    // Depois do percurso, mede quanto falta para a região atual ficar integralmente pronta.
    let final_generation_started = Instant::now();
    let final_center = *MOVEMENT_PATH
        .last()
        .expect("O percurso não pode estar vazio.");
    let final_desired = desired_region(shape, final_center.0, final_center.1);
    let final_set: HashSet<ChunkCoord> = final_desired.iter().copied().collect();
    let deadline = Instant::now() + STREAM_TIMEOUT;
    let mut final_stale = 0usize;

    while world.chunk_count() < final_set.len() {
        if Instant::now() >= deadline {
            return Err(format!(
                "Timeout no streaming: {} de {} chunks carregados.",
                world.chunk_count(),
                final_set.len()
            ));
        }

        let mut received_any = false;
        while let Some(result) = pool.try_recv() {
            received_any = true;
            let coord = result.chunk.coord();
            if result.generation == generation && final_set.contains(&coord) {
                if world.get_chunk(coord).is_none() {
                    world.insert_chunk(result.chunk);
                }
            } else {
                final_stale += 1;
                stale_discarded_total += 1;
            }
        }
        if !received_any {
            thread::sleep(Duration::from_millis(1));
        }
    }

    if world.chunk_count() != shape.total_chunks() {
        return Err(format!(
            "Região final incompleta: esperado {} chunks, recebido {}.",
            shape.total_chunks(),
            world.chunk_count()
        ));
    }

    let ready_ms = final_generation_started.elapsed().as_secs_f64() * 1000.0;
    let summary = format!(
        "final_drain,{},{},{},{},{},{},{},{},{},{},{},{},{},{},0,0,0,0,{},0,{},0,{},{:.3}",
        final_center.0,
        final_center.1,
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
        pool.worker_count(),
        final_stale,
        world.chunk_count(),
        max_pending,
        ready_ms
    );
    println!("{summary}");
    writeln!(csv, "{summary}").map_err(|error| format!("Erro ao escrever resumo: {error}"))?;
    csv.flush()
        .map_err(|error| format!("Erro ao finalizar CSV: {error}"))?;

    eprintln!(
        "[benchmark-streaming] concluído: região final {} chunks; máximo pendente observado {}; resultados em benchmark_streaming.csv",
        world.chunk_count(),
        max_pending
    );

    drop(world);
    drop(pool);
    let _ = fs::remove_dir_all(&root);
    let _ = stale_discarded_total;
    Ok(())
}

fn desired_region(
    shape: super::BenchmarkWorldShape,
    offset_x: i32,
    offset_z: i32,
) -> Vec<ChunkCoord> {
    let mut coords = Vec::with_capacity(shape.total_chunks());
    for y in 0..shape.chunks_y as i32 {
        for z in shape.min_chunk_z + offset_z..shape.min_chunk_z + offset_z + shape.chunks_z as i32
        {
            for x in
                shape.min_chunk_x + offset_x..shape.min_chunk_x + offset_x + shape.chunks_x as i32
            {
                coords.push(ChunkCoord::new(x, y, z));
            }
        }
    }
    coords
}

fn temporary_root() -> std::path::PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "teste_craicao_stream_{}_{}",
        std::process::id(),
        nonce
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::TerrainMode;

    #[test]
    fn moving_region_has_constant_size_and_only_edge_replacements() {
        let terrain = BenchmarkTerrain::new(TerrainMode::Flat, 2026, None);
        let config = terrain
            .apply_config(WorldConfig {
                chunk_size: 16,
                layer_height: 64,
                chunk_radius: 4,
            })
            .unwrap();
        let shape = terrain.world_shape(config).unwrap();
        let first = desired_region(shape, 0, 0);
        let shifted = desired_region(shape, 1, 0);

        assert_eq!(first.len(), 256);
        assert_eq!(shifted.len(), 256);
        let first_set: HashSet<_> = first.into_iter().collect();
        let shifted_set: HashSet<_> = shifted.into_iter().collect();
        assert_eq!(first_set.intersection(&shifted_set).count(), 224);
        assert_eq!(shifted_set.difference(&first_set).count(), 32);
    }
}
