use std::{
    fs::File,
    io::{BufWriter, Write},
    time::Instant,
};

use crate::{
    mesh::{ChunkMesh, MeshingMode},
    world::{BlockId, BlockPos, Chunk, ChunkCoord, World, WorldConfig},
};

use super::{BenchmarkTerrain, MeshTotals, median};

const CHUNK_SIZES: [i32; 3] = [8, 16, 32];
const MODES: [MeshingMode; 4] = [
    MeshingMode::FaceCulling,
    MeshingMode::Greedy,
    MeshingMode::BinaryGreedy,
    MeshingMode::StreamingBinaryGreedy,
];

pub(super) fn run(repeats: usize, terrain: BenchmarkTerrain) -> Result<(), String> {
    let file = File::create("benchmark_build_destroy.csv")
        .map_err(|error| format!("Não foi possível criar benchmark_build_destroy.csv: {error}"))?;
    let mut csv = BufWriter::new(file);
    let header = "scenario,chunk_size,layer_height,terrain_mode,terrain_seed,world_width_blocks,world_depth_blocks,world_height_blocks,chunks_x,chunks_z,chunks_y,total_chunks,mode,repeats,edited_blocks,affected_chunks,build_edit_median_ms,build_mesh_median_ms,destroy_edit_median_ms,destroy_mesh_median_ms,vertices,triangles,geometry_bytes";
    println!("{header}");
    writeln!(csv, "{header}").map_err(|error| format!("Erro ao escrever cabeçalho: {error}"))?;

    for chunk_size in CHUNK_SIZES {
        let config = terrain.apply_config(WorldConfig {
            chunk_size,
            layer_height: 64,
            chunk_radius: 1,
        })?;
        let shape = terrain.world_shape(config)?;
        let mut world = build_test_world(config, shape);
        let scenarios = [
            ("single_chunk_wall", wall_positions(chunk_size, false)),
            ("cross_chunk_wall", wall_positions(chunk_size, true)),
        ];

        for (scenario, positions) in scenarios {
            let affected = affected_chunks(&positions, chunk_size);
            for position in &positions {
                if world.get_block(*position) != BlockId::Air {
                    return Err(format!(
                        "A posição inicial da construção não está vazia: {position:?}."
                    ));
                }
            }

            for mode in MODES {
                let mut build_edit_samples = Vec::with_capacity(repeats);
                let mut build_mesh_samples = Vec::with_capacity(repeats);
                let mut destroy_edit_samples = Vec::with_capacity(repeats);
                let mut destroy_mesh_samples = Vec::with_capacity(repeats);
                let mut totals = MeshTotals::default();

                for repeat in 0..repeats {
                    let started = Instant::now();
                    for position in &positions {
                        if !world.set_block(*position, BlockId::Ground) {
                            return Err(format!("Falha ao construir bloco em {position:?}."));
                        }
                    }
                    build_edit_samples.push(started.elapsed());

                    let started = Instant::now();
                    totals = rebuild(&world, &affected, mode);
                    build_mesh_samples.push(started.elapsed());

                    let started = Instant::now();
                    for position in &positions {
                        if !world.set_block(*position, BlockId::Air) {
                            return Err(format!("Falha ao destruir bloco em {position:?}."));
                        }
                    }
                    destroy_edit_samples.push(started.elapsed());

                    let started = Instant::now();
                    let destroyed_totals = rebuild(&world, &affected, mode);
                    destroy_mesh_samples.push(started.elapsed());

                    if totals.vertices == 0 {
                        return Err(format!(
                            "A construção não produziu geometria no cenário {scenario}."
                        ));
                    }
                    // Um chunk pode ficar vazio depois da demolição completa; uma malha vazia é válida.
                    std::hint::black_box(destroyed_totals.vertices);
                    eprintln!(
                        "[benchmark-build-destroy] {} chunk={} {}: {}/{}",
                        scenario,
                        chunk_size,
                        mode.as_str(),
                        repeat + 1,
                        repeats
                    );
                }

                let row = format!(
                    "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{:.3},{:.3},{:.3},{:.3},{},{},{}",
                    scenario,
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
                    positions.len(),
                    affected.len(),
                    median(build_edit_samples).as_secs_f64() * 1000.0,
                    median(build_mesh_samples).as_secs_f64() * 1000.0,
                    median(destroy_edit_samples).as_secs_f64() * 1000.0,
                    median(destroy_mesh_samples).as_secs_f64() * 1000.0,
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
    eprintln!("[benchmark-build-destroy] resultados salvos em benchmark_build_destroy.csv");
    Ok(())
}

fn build_test_world(config: WorldConfig, shape: super::BenchmarkWorldShape) -> World {
    let mut world = World::with_config(shape.total_chunks(), config);
    let size = config.chunk_size as usize;
    for y in 0..shape.chunks_y as i32 {
        for z in shape.min_chunk_z..shape.min_chunk_z + shape.chunks_z as i32 {
            for x in shape.min_chunk_x..shape.min_chunk_x + shape.chunks_x as i32 {
                let coord = ChunkCoord::new(x, y, z);
                let mut chunk = Chunk::new_with_size(coord, config.chunk_size);
                if y == 0 {
                    for local_y in 0..8.min(size) {
                        chunk.fill_horizontal_layer(local_y, BlockId::Ground);
                    }
                }
                world.insert_chunk(chunk);
            }
        }
    }
    world
}

fn wall_positions(chunk_size: i32, crosses_boundary: bool) -> Vec<BlockPos> {
    let (start_x, width) = if crosses_boundary {
        (chunk_size - 4, 8)
    } else {
        (2, (chunk_size - 4).max(2))
    };
    let mut positions = Vec::with_capacity((width * 8) as usize);
    for y in 24..32 {
        for x in start_x..start_x + width {
            positions.push(BlockPos::new(x, y, 2));
        }
    }
    positions
}

fn affected_chunks(positions: &[BlockPos], chunk_size: i32) -> Vec<ChunkCoord> {
    let mut chunks: Vec<ChunkCoord> = positions
        .iter()
        .map(|position| position.chunk_coord_with_size(chunk_size))
        .collect();
    chunks.sort_unstable_by_key(|coord| (coord.x, coord.y, coord.z));
    chunks.dedup();
    chunks
}

fn rebuild(world: &World, chunks: &[ChunkCoord], mode: MeshingMode) -> MeshTotals {
    let mut totals = MeshTotals::default();
    for coord in chunks {
        let chunk = world
            .get_chunk(*coord)
            .expect("Chunk afetado deve estar carregado.");
        totals.include(ChunkMesh::build_with_mode(chunk, world, mode));
    }
    totals
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::TerrainMode;
    use std::collections::HashSet;

    #[test]
    fn build_and_destroy_scenarios_start_in_air_and_cover_expected_chunks() {
        let terrain = BenchmarkTerrain::new(TerrainMode::Flat, 2026, None);
        for chunk_size in CHUNK_SIZES {
            let config = terrain
                .apply_config(WorldConfig {
                    chunk_size,
                    layer_height: 64,
                    chunk_radius: 1,
                })
                .unwrap();
            let shape = terrain.world_shape(config).unwrap();
            let world = build_test_world(config, shape);

            for crosses in [false, true] {
                let positions = wall_positions(chunk_size, crosses);
                assert!(
                    positions
                        .iter()
                        .all(|position| world.get_block(*position) == BlockId::Air)
                );
                let chunks: HashSet<_> = affected_chunks(&positions, chunk_size)
                    .into_iter()
                    .collect();
                assert_eq!(chunks.len(), if crosses { 2 } else { 1 });
            }
        }
    }
}
