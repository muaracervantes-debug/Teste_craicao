use std::{
    collections::HashSet,
    fs,
    fs::File,
    io::{BufWriter, Write},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::world::{ChunkCoord, ChunkStore, ChunkWorkerPool, World, WorldConfig};

use super::{BenchmarkTerrain, BenchmarkWorldShape};

const STREAM_GRACE: Duration = Duration::from_millis(12);
const STREAM_TIMEOUT: Duration = Duration::from_secs(120);
const WORKER_COUNTS: [usize; 4] = [1, 2, 4, 8];
const MOVE_CHUNKS_PER_STEP: i32 = 4;
const MOVEMENTS_PER_AXIS: i32 = 8;
const SCENARIO_NAME: &str = "high_speed_4_chunks_per_step";

const CSV_HEADER: &str = "record_type,scenario,workers,step,movement_dx,movement_dz,chunk_size,layer_height,terrain_mode,terrain_seed,world_width_blocks,world_depth_blocks,world_height_blocks,chunks_x,chunks_z,chunks_y,total_chunks,desired_chunks,requested_chunks,requests_rejected,cancelled_queued_jobs,queued_after_submit,active_after_submit,completed_during_grace,stale_results_discarded,pending_after_grace,loaded_after_grace,max_pending_observed,max_queued_observed,max_active_observed,scheduling_ms,grace_ms,step_total_ms,final_region_drain_ms,worker_idle_drain_ms,cumulative_requests,cumulative_rejected,cumulative_cancelled,cumulative_completed,cumulative_stale,loaded_at_end,final_loaded_chunks,success,generation_queue_capacity,burst_submitted,burst_accepted,burst_rejected,burst_completed,burst_peak_queued,burst_peak_active,burst_drain_ms";

pub(super) fn run(_repeats: usize, terrain: BenchmarkTerrain) -> Result<(), String> {
    let config = terrain.apply_config(WorldConfig {
        chunk_size: 16,
        layer_height: 64,
        chunk_radius: 4,
    })?;
    let shape = terrain.world_shape(config)?;

    let file = File::create("benchmark_streaming.csv")
        .map_err(|error| format!("Não foi possível criar benchmark_streaming.csv: {error}"))?;
    let mut csv = BufWriter::new(file);

    println!("{CSV_HEADER}");
    writeln!(csv, "{CSV_HEADER}")
        .map_err(|error| format!("Erro ao escrever cabeçalho do streaming: {error}"))?;

    for worker_count in WORKER_COUNTS {
        run_scenario(&mut csv, terrain, config, shape, worker_count)?;
    }

    csv.flush()
        .map_err(|error| format!("Erro ao finalizar benchmark_streaming.csv: {error}"))?;

    eprintln!(
        "[benchmark-streaming] concluído: {} configurações de workers; resultados em benchmark_streaming.csv",
        WORKER_COUNTS.len()
    );
    Ok(())
}

fn run_scenario(
    csv: &mut BufWriter<File>,
    terrain: BenchmarkTerrain,
    config: WorldConfig,
    shape: BenchmarkWorldShape,
    worker_count: usize,
) -> Result<(), String> {
    let root = temporary_root(worker_count);
    let store = ChunkStore::new(&root, config, terrain.mode, terrain.seed());
    let pool = ChunkWorkerPool::new(worker_count);
    let mut world = World::with_config(shape.total_chunks(), config);

    let path = movement_path();
    let mut generation = 0_u64;
    let mut pending_current = HashSet::new();
    let mut previous_offset = (0_i32, 0_i32);

    let mut total_requests = 0_usize;
    let mut total_rejected = 0_usize;
    let mut total_cancelled = 0_usize;
    let mut total_completed = 0_usize;
    let mut total_stale = 0_usize;

    let mut max_pending = 0_usize;
    let mut max_queued = 0_usize;
    let mut max_active = 0_usize;

    eprintln!(
        "[benchmark-streaming] cenário {SCENARIO_NAME}; workers={worker_count}; região={} chunks; passos={}",
        shape.total_chunks(),
        path.len()
    );

    for (step_index, offset) in path.iter().copied().enumerate() {
        let step_started = Instant::now();
        let movement_dx = if step_index == 0 {
            0
        } else {
            offset.0 - previous_offset.0
        };
        let movement_dz = if step_index == 0 {
            0
        } else {
            offset.1 - previous_offset.1
        };

        let desired = desired_region(shape, offset.0, offset.1);
        let desired_set: HashSet<ChunkCoord> = desired.iter().copied().collect();

        let unload: Vec<ChunkCoord> = world
            .chunks()
            .map(|chunk| chunk.coord())
            .filter(|coord| !desired_set.contains(coord))
            .collect();
        for coord in unload {
            world.remove_chunk(coord);
        }

        // Somente jobs ainda enfileirados são cancelados. Os que já começaram
        // continuam até terminar e serão descartados se pertencerem a uma geração antiga.
        let cancelled = pool.cancel_pending();
        total_cancelled += cancelled;
        pending_current.clear();
        generation = generation.wrapping_add(1);

        let center_x = offset.0 + shape.min_chunk_x + shape.chunks_x as i32 / 2;
        let center_z = offset.1 + shape.min_chunk_z + shape.chunks_z as i32 / 2;
        let mut order = desired;
        order.sort_unstable_by_key(|coord| {
            let dx = coord.x - center_x;
            let dz = coord.z - center_z;
            (dx * dx + dz * dz, coord.y, coord.z, coord.x)
        });

        let mut requested = 0_usize;
        let mut rejected = 0_usize;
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
                total_requests += 1;
                pending_current.insert(coord);
            } else {
                rejected += 1;
                total_rejected += 1;
            }
        }

        let scheduling_ms = step_started.elapsed().as_secs_f64() * 1000.0;
        let (queued_after_submit, active_after_submit) = pool.generation_workload();
        max_queued = max_queued.max(queued_after_submit);
        max_active = max_active.max(active_after_submit);
        max_pending = max_pending.max(pending_current.len());

        let grace_started = Instant::now();
        let mut completed_during_grace = 0_usize;
        let mut stale_this_step = 0_usize;

        while grace_started.elapsed() < STREAM_GRACE {
            let (completed, stale) = collect_results(
                &pool,
                generation,
                &desired_set,
                &mut pending_current,
                &mut world,
            );
            completed_during_grace += completed;
            stale_this_step += stale;
            total_completed += completed;
            total_stale += stale;

            max_pending = max_pending.max(pending_current.len());
            let (queued, active) = pool.generation_workload();
            max_queued = max_queued.max(queued);
            max_active = max_active.max(active);

            if completed == 0 && stale == 0 {
                thread::sleep(Duration::from_millis(1));
            }
        }

        let grace_ms = grace_started.elapsed().as_secs_f64() * 1000.0;
        let step_total_ms = step_started.elapsed().as_secs_f64() * 1000.0;
        let row = step_row(
            terrain,
            config,
            shape,
            worker_count,
            step_index + 1,
            movement_dx,
            movement_dz,
            requested,
            rejected,
            cancelled,
            queued_after_submit,
            active_after_submit,
            completed_during_grace,
            stale_this_step,
            pending_current.len(),
            world.chunk_count(),
            max_pending,
            max_queued,
            max_active,
            scheduling_ms,
            grace_ms,
            step_total_ms,
            total_requests,
            total_rejected,
            total_cancelled,
            total_completed,
            total_stale,
            pool.generation_queue_capacity(),
        );
        write_row(csv, &row)?;

        eprintln!(
            "[benchmark-streaming] workers={worker_count}, passo {}/{}, movimento=({}, {}), pedidos={}, carregados={}, cancelados={}, obsoletos={}, fila={}, ativos={}, pendentes={}",
            step_index + 1,
            path.len(),
            movement_dx,
            movement_dz,
            requested,
            completed_during_grace,
            cancelled,
            stale_this_step,
            queued_after_submit,
            active_after_submit,
            pending_current.len()
        );

        previous_offset = offset;
    }

    // Completa a última região, repetindo somente solicitações que tenham sido
    // rejeitadas. Isso evita que uma rejeição deixe o benchmark preso no timeout.
    let final_offset = *path
        .last()
        .expect("O percurso deve conter uma posição inicial.");
    let final_desired = desired_region(shape, final_offset.0, final_offset.1);
    let final_set: HashSet<ChunkCoord> = final_desired.iter().copied().collect();
    let final_generation_started = Instant::now();
    let final_deadline = Instant::now() + STREAM_TIMEOUT;

    while world.chunk_count() < final_set.len() {
        if Instant::now() >= final_deadline {
            return Err(format!(
                "Timeout no streaming com {worker_count} workers: {} de {} chunks carregados.",
                world.chunk_count(),
                final_set.len()
            ));
        }

        let (completed, stale) = collect_results(
            &pool,
            generation,
            &final_set,
            &mut pending_current,
            &mut world,
        );
        total_completed += completed;
        total_stale += stale;

        if pending_current.is_empty() && world.chunk_count() < final_set.len() {
            let mut missing: Vec<ChunkCoord> = final_desired
                .iter()
                .copied()
                .filter(|coord| world.get_chunk(*coord).is_none())
                .collect();
            missing.sort_unstable_by_key(|coord| {
                let dx = coord.x - final_offset.0;
                let dz = coord.z - final_offset.1;
                (dx * dx + dz * dz, coord.y, coord.z, coord.x)
            });

            for coord in missing {
                if pool.request(
                    config,
                    coord,
                    terrain.mode,
                    terrain.seed(),
                    generation,
                    store.clone(),
                ) {
                    total_requests += 1;
                    pending_current.insert(coord);
                } else {
                    total_rejected += 1;
                }
            }
        }

        let (queued, active) = pool.generation_workload();
        max_queued = max_queued.max(queued);
        max_active = max_active.max(active);
        max_pending = max_pending.max(pending_current.len());

        if completed == 0 && stale == 0 {
            thread::sleep(Duration::from_millis(1));
        }
    }

    let final_region_drain_ms = final_generation_started.elapsed().as_secs_f64() * 1000.0;

    // Aguarda também os jobs antigos que já estavam em execução. Assim, a soma
    // de resultados obsoletos não depende do momento em que o pool é destruído.
    let idle_drain_started = Instant::now();
    loop {
        if Instant::now() >= final_deadline {
            return Err(format!(
                "Timeout aguardando workers ociosos ({worker_count} workers)."
            ));
        }

        let (completed, stale) = collect_results(
            &pool,
            generation,
            &final_set,
            &mut pending_current,
            &mut world,
        );
        total_completed += completed;
        total_stale += stale;

        let (queued, active) = pool.generation_workload();
        max_queued = max_queued.max(queued);
        max_active = max_active.max(active);

        if queued == 0 && active == 0 {
            // O envio do resultado acontece antes de o worker reduzir o contador
            // de ativos; esta última leitura recolhe qualquer resultado já enviado.
            let (completed, stale) = collect_results(
                &pool,
                generation,
                &final_set,
                &mut pending_current,
                &mut world,
            );
            total_completed += completed;
            total_stale += stale;
            break;
        }

        if completed == 0 && stale == 0 {
            thread::sleep(Duration::from_millis(1));
        }
    }

    let worker_idle_drain_ms = idle_drain_started.elapsed().as_secs_f64() * 1000.0;

    if world.chunk_count() != final_set.len() || !pending_current.is_empty() {
        return Err(format!(
            "Região final inconsistente com {worker_count} workers: {} chunks carregados, {} pendências, {} esperados.",
            world.chunk_count(),
            pending_current.len(),
            final_set.len()
        ));
    }

    let burst = run_queue_burst(
        &pool,
        config,
        terrain,
        &store,
        generation.wrapping_add(1),
        worker_count,
    )?;
    max_queued = max_queued.max(burst.peak_queued);
    max_active = max_active.max(burst.peak_active);

    let summary = summary_row(
        terrain,
        config,
        shape,
        worker_count,
        total_requests,
        total_rejected,
        total_cancelled,
        total_completed,
        total_stale,
        max_pending,
        max_queued,
        max_active,
        final_region_drain_ms,
        worker_idle_drain_ms,
        world.chunk_count(),
        pool.generation_queue_capacity(),
        burst,
    );
    write_row(csv, &summary)?;

    eprintln!(
        "[benchmark-streaming] workers={worker_count} concluído: solicitações={}, rejeições={}, cancelamentos={}, obsoletos={}, pico da fila={}, rejeições no burst={}, drenagem final={:.3} ms",
        total_requests,
        total_rejected,
        total_cancelled,
        total_stale,
        max_queued,
        burst.rejected,
        final_region_drain_ms
    );

    drop(world);
    drop(pool);
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

fn collect_results(
    pool: &ChunkWorkerPool,
    generation: u64,
    desired: &HashSet<ChunkCoord>,
    pending: &mut HashSet<ChunkCoord>,
    world: &mut World,
) -> (usize, usize) {
    let mut completed = 0_usize;
    let mut stale = 0_usize;

    while let Some(result) = pool.try_recv() {
        let coord = result.chunk.coord();
        if result.generation == generation && desired.contains(&coord) {
            pending.remove(&coord);
            if world.get_chunk(coord).is_none() {
                world.insert_chunk(result.chunk);
                completed += 1;
            }
        } else {
            stale += 1;
        }
    }

    (completed, stale)
}

fn step_row(
    terrain: BenchmarkTerrain,
    config: WorldConfig,
    shape: BenchmarkWorldShape,
    workers: usize,
    step: usize,
    movement_dx: i32,
    movement_dz: i32,
    requested: usize,
    rejected: usize,
    cancelled: usize,
    queued_after_submit: usize,
    active_after_submit: usize,
    completed: usize,
    stale: usize,
    pending: usize,
    loaded: usize,
    max_pending: usize,
    max_queued: usize,
    max_active: usize,
    scheduling_ms: f64,
    grace_ms: f64,
    step_total_ms: f64,
    total_requests: usize,
    total_rejected: usize,
    total_cancelled: usize,
    total_completed: usize,
    total_stale: usize,
    generation_queue_capacity: usize,
) -> Vec<String> {
    vec![
        "step".to_owned(),
        SCENARIO_NAME.to_owned(),
        workers.to_string(),
        step.to_string(),
        movement_dx.to_string(),
        movement_dz.to_string(),
        config.chunk_size.to_string(),
        config.layer_height.to_string(),
        terrain.mode_name().to_owned(),
        terrain.seed().to_string(),
        shape.width_blocks.to_string(),
        shape.depth_blocks.to_string(),
        shape.height_blocks.to_string(),
        shape.chunks_x.to_string(),
        shape.chunks_z.to_string(),
        shape.chunks_y.to_string(),
        shape.total_chunks().to_string(),
        shape.total_chunks().to_string(),
        requested.to_string(),
        rejected.to_string(),
        cancelled.to_string(),
        queued_after_submit.to_string(),
        active_after_submit.to_string(),
        completed.to_string(),
        stale.to_string(),
        pending.to_string(),
        loaded.to_string(),
        max_pending.to_string(),
        max_queued.to_string(),
        max_active.to_string(),
        format!("{scheduling_ms:.3}"),
        format!("{grace_ms:.3}"),
        format!("{step_total_ms:.3}"),
        String::new(),
        String::new(),
        total_requests.to_string(),
        total_rejected.to_string(),
        total_cancelled.to_string(),
        total_completed.to_string(),
        total_stale.to_string(),
        loaded.to_string(),
        String::new(),
        String::new(),
        generation_queue_capacity.to_string(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
    ]
}

fn summary_row(
    terrain: BenchmarkTerrain,
    config: WorldConfig,
    shape: BenchmarkWorldShape,
    workers: usize,
    total_requests: usize,
    total_rejected: usize,
    total_cancelled: usize,
    total_completed: usize,
    total_stale: usize,
    max_pending: usize,
    max_queued: usize,
    max_active: usize,
    final_region_drain_ms: f64,
    worker_idle_drain_ms: f64,
    loaded: usize,
    generation_queue_capacity: usize,
    burst: QueueBurstStats,
) -> Vec<String> {
    vec![
        "summary".to_owned(),
        SCENARIO_NAME.to_owned(),
        workers.to_string(),
        String::new(),
        String::new(),
        String::new(),
        config.chunk_size.to_string(),
        config.layer_height.to_string(),
        terrain.mode_name().to_owned(),
        terrain.seed().to_string(),
        shape.width_blocks.to_string(),
        shape.depth_blocks.to_string(),
        shape.height_blocks.to_string(),
        shape.chunks_x.to_string(),
        shape.chunks_z.to_string(),
        shape.chunks_y.to_string(),
        shape.total_chunks().to_string(),
        shape.total_chunks().to_string(),
        String::new(),
        total_rejected.to_string(),
        total_cancelled.to_string(),
        String::new(),
        String::new(),
        total_completed.to_string(),
        total_stale.to_string(),
        "0".to_owned(),
        loaded.to_string(),
        max_pending.to_string(),
        max_queued.to_string(),
        max_active.to_string(),
        String::new(),
        String::new(),
        String::new(),
        format!("{final_region_drain_ms:.3}"),
        format!("{worker_idle_drain_ms:.3}"),
        total_requests.to_string(),
        total_rejected.to_string(),
        total_cancelled.to_string(),
        total_completed.to_string(),
        total_stale.to_string(),
        loaded.to_string(),
        loaded.to_string(),
        "true".to_owned(),
        generation_queue_capacity.to_string(),
        burst.submitted.to_string(),
        burst.accepted.to_string(),
        burst.rejected.to_string(),
        burst.completed.to_string(),
        burst.peak_queued.to_string(),
        burst.peak_active.to_string(),
        format!("{:.3}", burst.drain_ms),
    ]
}

#[derive(Clone, Copy, Debug, Default)]
struct QueueBurstStats {
    submitted: usize,
    accepted: usize,
    rejected: usize,
    completed: usize,
    peak_queued: usize,
    peak_active: usize,
    drain_ms: f64,
}

fn run_queue_burst(
    pool: &ChunkWorkerPool,
    config: WorldConfig,
    terrain: BenchmarkTerrain,
    store: &ChunkStore,
    generation: u64,
    workers: usize,
) -> Result<QueueBurstStats, String> {
    let capacity = pool.generation_queue_capacity();
    let submitted = capacity + workers * 128 + 128;
    let started = Instant::now();
    let mut stats = QueueBurstStats {
        submitted,
        ..QueueBurstStats::default()
    };

    // O lote ultrapassa deliberadamente o limite da fila. Os jobs que não
    // couberem devem ser contabilizados como rejeitados, sem crescer a fila.
    for index in 0..submitted {
        let coord = ChunkCoord::new(10_000 + index as i32, 0, -10_000 - workers as i32);
        if pool.request(
            config,
            coord,
            terrain.mode,
            terrain.seed(),
            generation,
            store.clone(),
        ) {
            stats.accepted += 1;
        } else {
            stats.rejected += 1;
        }

        if index % 32 == 31 || stats.rejected > 0 {
            let (queued, active) = pool.generation_workload();
            stats.peak_queued = stats.peak_queued.max(queued);
            stats.peak_active = stats.peak_active.max(active);
        }
    }

    let drain_started = Instant::now();
    let deadline = drain_started + STREAM_TIMEOUT;
    loop {
        let mut received_any = false;
        while let Some(result) = pool.try_recv() {
            received_any = true;
            if result.generation == generation {
                stats.completed += 1;
            } else {
                return Err(format!(
                    "Resultado inesperado durante o burst de fila: geração {} em vez de {generation}.",
                    result.generation
                ));
            }
        }

        let (queued, active) = pool.generation_workload();
        stats.peak_queued = stats.peak_queued.max(queued);
        stats.peak_active = stats.peak_active.max(active);

        if queued == 0 && active == 0 {
            // Com a fila e os workers vazios, todos os resultados já foram enviados.
            while let Some(result) = pool.try_recv() {
                if result.generation == generation {
                    stats.completed += 1;
                } else {
                    return Err(format!(
                        "Resultado inesperado ao finalizar o burst: geração {} em vez de {generation}.",
                        result.generation
                    ));
                }
            }
            break;
        }

        if Instant::now() >= deadline {
            return Err(format!(
                "Timeout drenando burst de fila: {} de {} jobs concluídos.",
                stats.completed,
                stats.accepted
            ));
        }

        if !received_any {
            thread::sleep(Duration::from_millis(1));
        }
    }

    stats.drain_ms = drain_started.elapsed().as_secs_f64() * 1000.0;
    if stats.completed != stats.accepted {
        return Err(format!(
            "Burst inconsistente: {} jobs aceitos, mas {} resultados recebidos.",
            stats.accepted,
            stats.completed
        ));
    }
    if stats.peak_queued > capacity {
        return Err(format!(
            "A fila excedeu a capacidade configurada: pico {}, limite {}.",
            stats.peak_queued,
            capacity
        ));
    }

    Ok(stats)
}

fn write_row(csv: &mut BufWriter<File>, fields: &[String]) -> Result<(), String> {
    debug_assert_eq!(fields.len(), CSV_HEADER.split(',').count());
    let row = fields.join(",");
    println!("{row}");
    writeln!(csv, "{row}").map_err(|error| format!("Erro ao escrever linha de streaming: {error}"))
}

fn movement_path() -> Vec<(i32, i32)> {
    let mut path = Vec::with_capacity((MOVEMENTS_PER_AXIS * 2 + 1) as usize);
    path.push((0, 0));

    for step in 1..=MOVEMENTS_PER_AXIS {
        path.push((step * MOVE_CHUNKS_PER_STEP, 0));
    }
    for step in 1..=MOVEMENTS_PER_AXIS {
        path.push((
            MOVEMENTS_PER_AXIS * MOVE_CHUNKS_PER_STEP,
            step * MOVE_CHUNKS_PER_STEP,
        ));
    }

    path
}

fn desired_region(shape: BenchmarkWorldShape, offset_x: i32, offset_z: i32) -> Vec<ChunkCoord> {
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

fn temporary_root(worker_count: usize) -> std::path::PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "teste_craicao_stream_{}_{}_{}",
        std::process::id(),
        worker_count,
        nonce
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::TerrainMode;

    #[test]
    fn moving_region_by_four_chunks_replaces_half_of_the_horizontal_region() {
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
        let shifted = desired_region(shape, MOVE_CHUNKS_PER_STEP, 0);

        assert_eq!(first.len(), 256);
        assert_eq!(shifted.len(), 256);

        let first_set: HashSet<_> = first.into_iter().collect();
        let shifted_set: HashSet<_> = shifted.into_iter().collect();
        assert_eq!(first_set.intersection(&shifted_set).count(), 128);
        assert_eq!(shifted_set.difference(&first_set).count(), 128);
    }

    #[test]
    fn movement_path_contains_a_long_run_and_a_perpendicular_turn() {
        let path = movement_path();

        assert_eq!(path.len(), 17);
        assert_eq!(path[0], (0, 0));
        assert_eq!(path[1], (4, 0));
        assert_eq!(path[8], (32, 0));
        assert_eq!(path[9], (32, 4));
        assert_eq!(path[16], (32, 32));
    }
}
