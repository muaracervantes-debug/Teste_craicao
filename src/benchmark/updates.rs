use std::{
    fs::File,
    io::{BufWriter, Write},
    time::Instant,
};

use crate::{
    mesh::{ChunkMesh, MeshingMode},
    world::{BlockId, ChunkCoord, World, WorldConfig},
};

use super::{BenchmarkTerrain, MeshTotals, find_update_target, median, update_neighbor_chunks};

const UPDATE_CONFIG: WorldConfig = WorldConfig {
    chunk_size: 16,
    // Mantém três camadas no modo plano; o modo procedural substitui a altura pela configuração solicitada.
    layer_height: 36,
    chunk_radius: 4,
};

pub(super) fn run_partial_update(repeats: usize, terrain: BenchmarkTerrain) -> Result<(), String> {
    let config = terrain.apply_config(UPDATE_CONFIG)?;
    let world = terrain.generate_world(config)?;
    let (center_chunk, position) = find_update_target(&world, config, false)?;

    run_scenario_with_world(
        world,
        config,
        terrain,
        repeats,
        "partial_chunk",
        "benchmark_partial_update.csv",
        position,
        vec![center_chunk],
    )
}

pub(super) fn run_boundary_update(repeats: usize, terrain: BenchmarkTerrain) -> Result<(), String> {
    let config = terrain.apply_config(UPDATE_CONFIG)?;
    let world = terrain.generate_world(config)?;
    let (center_chunk, position) = find_update_target(&world, config, true)?;
    let mut chunks_to_rebuild = vec![center_chunk];
    chunks_to_rebuild.extend(update_neighbor_chunks(center_chunk));

    run_scenario_with_world(
        world,
        config,
        terrain,
        repeats,
        "boundary_and_neighbors",
        "benchmark_boundary_update.csv",
        position,
        chunks_to_rebuild,
    )
}

fn run_scenario_with_world(
    mut world: World,
    config: WorldConfig,
    terrain: BenchmarkTerrain,
    repeats: usize,
    scenario: &str,
    csv_path: &str,
    changed_position: crate::world::BlockPos,
    chunks_to_rebuild: Vec<ChunkCoord>,
) -> Result<(), String> {
    let shape = terrain.world_shape(config)?;

    if world.get_block(changed_position) != BlockId::Ground {
        return Err(format!(
            "A posição de teste {changed_position:?} não contém um bloco sólido."
        ));
    }

    for coord in &chunks_to_rebuild {
        if world.get_chunk(*coord).is_none() {
            return Err(format!(
                "O chunk {coord:?} necessário para {scenario} não está carregado."
            ));
        }
    }

    let file = File::create(csv_path)
        .map_err(|error| format!("Não foi possível criar {csv_path}: {error}"))?;
    let mut csv_file = BufWriter::new(file);
    let header = "scenario,chunk_size,layer_height,terrain_mode,terrain_seed,world_width_blocks,world_depth_blocks,world_height_blocks,chunks_x,chunks_z,chunks_y,total_chunks,mode,repeats,rebuilt_chunks,meshing_median_ms,vertices,triangles,geometry_bytes";
    println!("{header}");
    writeln!(csv_file, "{header}")
        .map_err(|error| format!("Erro ao escrever o cabeçalho de {csv_path}: {error}"))?;

    eprintln!(
        "[benchmark-update] {scenario}: terreno {} | seed {} | altura {} | {} chunks carregados; {} chunks serão remalhados; repetições: {repeats}",
        terrain.mode_name(),
        terrain.seed(),
        config.layer_height,
        world.chunk_count(),
        chunks_to_rebuild.len()
    );

    for mode in [
        MeshingMode::FaceCulling,
        MeshingMode::Greedy,
        MeshingMode::BinaryGreedy,
        MeshingMode::StreamingBinaryGreedy,
    ] {
        let mut samples = Vec::with_capacity(repeats);
        let mut last_totals = MeshTotals::default();

        for iteration in 0..repeats {
            // A alteração e a restauração ficam fora da região cronometrada.
            if !world.set_block(changed_position, BlockId::Air) {
                return Err(format!(
                    "Não foi possível remover o bloco em {changed_position:?}."
                ));
            }

            let started = Instant::now();
            let mut totals = MeshTotals::default();
            for coord in &chunks_to_rebuild {
                let chunk = world
                    .get_chunk(*coord)
                    .expect("Chunk validado antes da medição deve continuar carregado.");
                totals.include(ChunkMesh::build_with_mode(chunk, &world, mode));
            }
            samples.push(started.elapsed());
            last_totals = totals;

            if !world.set_block(changed_position, BlockId::Ground) {
                return Err(format!(
                    "Não foi possível restaurar o bloco em {changed_position:?}."
                ));
            }

            eprintln!(
                "[benchmark-update] {scenario} / {}: repetição {}/{} concluída",
                mode.as_str(),
                iteration + 1,
                repeats
            );
        }

        let elapsed_ms = median(samples).as_secs_f64() * 1000.0;
        let row = format!(
            "{scenario},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{:.3},{},{},{}",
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
            chunks_to_rebuild.len(),
            elapsed_ms,
            last_totals.vertices,
            last_totals.triangles,
            last_totals.geometry_bytes
        );

        println!("{row}");
        writeln!(csv_file, "{row}")
            .map_err(|error| format!("Erro ao escrever resultado em {csv_path}: {error}"))?;
    }

    csv_file
        .flush()
        .map_err(|error| format!("Erro ao finalizar {csv_path}: {error}"))?;
    eprintln!("[benchmark-update] resultados salvos em {csv_path}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::TerrainMode;

    #[test]
    fn test_scenario_targets_seven_loaded_chunks_at_boundary() {
        let terrain = BenchmarkTerrain::new(TerrainMode::Flat, 2026, None);
        let world = terrain.generate_world(UPDATE_CONFIG).unwrap();
        let config = terrain.apply_config(UPDATE_CONFIG).unwrap();
        let (center, position) = find_update_target(&world, config, true).unwrap();

        assert_eq!(world.get_block(position), BlockId::Ground);
        for neighbor in update_neighbor_chunks(center) {
            assert!(world.get_chunk(neighbor).is_some());
        }
    }

    #[test]
    fn procedural_partial_and_boundary_targets_exist() {
        let terrain = BenchmarkTerrain::new(TerrainMode::Heightmap, 2026, Some(64));
        let config = terrain.apply_config(UPDATE_CONFIG).unwrap();
        let world = terrain.generate_world(config).unwrap();

        for boundary_x in [false, true] {
            let (center, position) = find_update_target(&world, config, boundary_x).unwrap();
            assert_eq!(world.get_block(position), BlockId::Ground);
            assert!(world.get_chunk(center).is_some());
        }
    }
}
