use std::{
    fs::File,
    io::{BufWriter, Write},
    time::{Duration, Instant},
};

use sysinfo::{ProcessesToUpdate, System};

use crate::{
    mesh::{ChunkMesh, MeshingMode},
    world::{BlockId, BlockPos, ChunkCoord, World, WorldConfig, generate_chunk},
};

use super::{BenchmarkTerrain, MeshTotals};

const MODES: [MeshingMode; 4] = [
    MeshingMode::FaceCulling,
    MeshingMode::Greedy,
    MeshingMode::BinaryGreedy,
    MeshingMode::StreamingBinaryGreedy,
];

const MOVEMENT_PATH: [(i32, i32); 8] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (2, 1),
    (2, 2),
    (1, 2),
    (0, 2),
    (-1, 2),
];

pub(super) fn run(terrain: BenchmarkTerrain) -> Result<(), String> {
    let seconds = stability_duration_seconds()?;
    let duration = Duration::from_secs(seconds);
    let config = terrain.apply_config(WorldConfig {
        chunk_size: 16,
        layer_height: 64,
        chunk_radius: 1,
    })?;
    let shape = terrain.world_shape(config)?;
    let file = File::create("benchmark_stability.csv")
        .map_err(|error| format!("Não foi possível criar benchmark_stability.csv: {error}"))?;
    let mut csv = BufWriter::new(file);
    let header = "chunk_size,layer_height,terrain_mode,terrain_seed,world_width_blocks,world_depth_blocks,world_height_blocks,chunks_x,chunks_z,chunks_y,total_chunks,duration_seconds,cycles,generated_chunks,block_edits,mesh_rebuilds,triangles_total,median_cycle_ms,max_cycle_ms,world_storage_bytes,process_ram_start_bytes,process_ram_peak_bytes,process_ram_end_bytes,completed_without_invariant_failure";
    println!("{header}");
    writeln!(csv, "{header}").map_err(|error| format!("Erro ao escrever cabeçalho: {error}"))?;

    let pid = sysinfo::get_current_pid().ok();
    let mut system = System::new();
    system.refresh_memory();
    if let Some(pid) = pid {
        system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    }
    let ram_start = pid
        .and_then(|pid| system.process(pid).map(|process| process.memory()))
        .unwrap_or_default();

    let started = Instant::now();
    let mut next_memory_sample = started;
    let mut cycle_samples = Vec::new();
    let mut generated_chunks = 0_u64;
    let mut block_edits = 0_u64;
    let mut mesh_rebuilds = 0_u64;
    let mut triangles_total = 0_u64;
    let mut max_world_storage = 0usize;
    let mut ram_peak = ram_start;
    let mut cycle = 0_u64;

    while started.elapsed() < duration {
        let cycle_started = Instant::now();
        let (offset_x, offset_z) = MOVEMENT_PATH[cycle as usize % MOVEMENT_PATH.len()];
        let world = generate_shifted_world(terrain, config, shape, offset_x, offset_z);
        if world.chunk_count() != shape.total_chunks() {
            return Err("A geração do mundo no teste de estabilidade produziu quantidade incorreta de chunks.".to_owned());
        }

        generated_chunks += world.chunk_count() as u64;
        max_world_storage = max_world_storage.max(world.memory_bytes());

        let target_chunk_x = shape.min_chunk_x + offset_x + shape.chunks_x as i32 / 2;
        let target_chunk_z = shape.min_chunk_z + offset_z + shape.chunks_z as i32 / 2;
        let target_coord = ChunkCoord::new(target_chunk_x, 0, target_chunk_z);
        let target_position = BlockPos::new(
            target_chunk_x * config.chunk_size + config.chunk_size / 2,
            0,
            target_chunk_z * config.chunk_size + config.chunk_size / 2,
        );
        if world.get_chunk(target_coord).is_none()
            || world.get_block(target_position) != BlockId::Ground
        {
            return Err(format!(
                "Invariante de bloco/chunk falhou em {target_coord:?}."
            ));
        }

        let mut current_totals = MeshTotals::default();
        let mode = MODES[cycle as usize % MODES.len()];
        let mut mutable_world = world;
        if !mutable_world.set_block(target_position, BlockId::Air) {
            return Err("Não foi possível destruir o bloco de teste.".to_owned());
        }
        block_edits += 1;
        let chunk = mutable_world
            .get_chunk(target_coord)
            .expect("Chunk validado.");
        current_totals.include(ChunkMesh::build_with_mode(chunk, &mutable_world, mode));
        mesh_rebuilds += 1;

        if !mutable_world.set_block(target_position, BlockId::Ground) {
            return Err("Não foi possível reconstruir o bloco de teste.".to_owned());
        }
        block_edits += 1;
        let chunk = mutable_world
            .get_chunk(target_coord)
            .expect("Chunk validado.");
        current_totals.include(ChunkMesh::build_with_mode(chunk, &mutable_world, mode));
        mesh_rebuilds += 1;
        triangles_total += current_totals.triangles as u64;
        drop(mutable_world);

        cycle_samples.push(cycle_started.elapsed());
        cycle += 1;

        if next_memory_sample.elapsed() >= Duration::from_secs(1) {
            system.refresh_memory();
            if let Some(pid) = pid {
                system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
                ram_peak = ram_peak.max(
                    system
                        .process(pid)
                        .map(|process| process.memory())
                        .unwrap_or_default(),
                );
            }
            next_memory_sample = Instant::now();
        }
    }

    system.refresh_memory();
    if let Some(pid) = pid {
        system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    }
    let ram_end = pid
        .and_then(|pid| system.process(pid).map(|process| process.memory()))
        .unwrap_or_default();
    ram_peak = ram_peak.max(ram_end);

    cycle_samples.sort_unstable();
    let median_cycle_ms = if cycle_samples.is_empty() {
        0.0
    } else {
        let middle = cycle_samples.len() / 2;
        if cycle_samples.len() % 2 == 0 {
            (cycle_samples[middle - 1] + cycle_samples[middle]).as_secs_f64() * 500.0
        } else {
            cycle_samples[middle].as_secs_f64() * 1000.0
        }
    };
    let max_cycle_ms = cycle_samples
        .last()
        .map_or(0.0, |duration| duration.as_secs_f64() * 1000.0);

    let row = format!(
        "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{:.3},{:.3},{},{},{},{},true",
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
        seconds,
        cycle,
        generated_chunks,
        block_edits,
        mesh_rebuilds,
        triangles_total,
        median_cycle_ms,
        max_cycle_ms,
        max_world_storage,
        ram_start,
        ram_peak,
        ram_end
    );
    println!("{row}");
    writeln!(csv, "{row}").map_err(|error| format!("Erro ao escrever resultado: {error}"))?;
    csv.flush()
        .map_err(|error| format!("Erro ao finalizar CSV: {error}"))?;

    eprintln!(
        "[benchmark-stability] {} ciclos em {} s; {} chunks gerados; {} edições; RAM pico {} bytes",
        cycle, seconds, generated_chunks, block_edits, ram_peak
    );
    Ok(())
}

fn generate_shifted_world(
    terrain: BenchmarkTerrain,
    config: WorldConfig,
    shape: super::BenchmarkWorldShape,
    offset_x: i32,
    offset_z: i32,
) -> World {
    let mut world = World::with_config(shape.total_chunks(), config);
    for y in 0..shape.chunks_y as i32 {
        for z in shape.min_chunk_z + offset_z..shape.min_chunk_z + offset_z + shape.chunks_z as i32
        {
            for x in
                shape.min_chunk_x + offset_x..shape.min_chunk_x + offset_x + shape.chunks_x as i32
            {
                let coord = ChunkCoord::new(x, y, z);
                world.insert_chunk(generate_chunk(config, coord, terrain.mode, terrain.seed()));
            }
        }
    }
    world
}

fn stability_duration_seconds() -> Result<u64, String> {
    let value = match std::env::var("BENCHMARK_STABILITY_SECONDS") {
        Ok(value) => value,
        Err(std::env::VarError::NotPresent) => "30".to_owned(),
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err("BENCHMARK_STABILITY_SECONDS contém texto inválido.".to_owned());
        }
    };
    let seconds = value.parse::<u64>().map_err(|_| {
        format!("Duração inválida para BENCHMARK_STABILITY_SECONDS: {value:?}. Use 1 a 3600.")
    })?;
    if !(1..=3600).contains(&seconds) {
        return Err(format!(
            "Duração fora do limite: {seconds}. Use 1 a 3600 segundos."
        ));
    }
    Ok(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::TerrainMode;

    #[test]
    fn shifted_stability_world_keeps_the_same_chunk_and_voxel_counts() {
        let terrain = BenchmarkTerrain::new(TerrainMode::Heightmap, 2026, Some(64));
        let config = terrain
            .apply_config(WorldConfig {
                chunk_size: 16,
                layer_height: 64,
                chunk_radius: 1,
            })
            .unwrap();
        let shape = terrain.world_shape(config).unwrap();
        let first = generate_shifted_world(terrain, config, shape, 0, 0);
        let second = generate_shifted_world(terrain, config, shape, 1, -1);
        assert_eq!(first.chunk_count(), shape.total_chunks());
        assert_eq!(second.chunk_count(), shape.total_chunks());
        assert_eq!(first.memory_bytes(), second.memory_bytes());
    }
}
