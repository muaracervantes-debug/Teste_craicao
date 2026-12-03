use std::{
    fs::File,
    io::{BufWriter, Write},
    time::Instant,
};

use crate::{
    mesh::{ChunkMesh, MeshingMode},
    world::{BlockId, BlockPos, ChunkCoord, World, WorldConfig},
};

use super::{BenchmarkTerrain, MeshTotals, median};

const CHUNK_SIZES: [i32; 3] = [8, 16, 32];
const EDITED_CHUNKS_PER_BATCH: usize = 16;
const BASE_CONFIG: WorldConfig = WorldConfig {
    chunk_size: 16,
    layer_height: 64,
    chunk_radius: 1,
};

#[derive(Clone, Copy)]
struct ChunkEdit {
    coord: ChunkCoord,
    position: BlockPos,
}

pub(super) fn run(repeats: usize, terrain: BenchmarkTerrain) -> Result<(), String> {
    let file = File::create("benchmark_multi_chunk_update.csv").map_err(|error| {
        format!("Não foi possível criar benchmark_multi_chunk_update.csv: {error}")
    })?;
    let mut csv = BufWriter::new(file);
    let header = "chunk_size,layer_height,terrain_mode,terrain_seed,world_width_blocks,world_depth_blocks,world_height_blocks,chunks_x,chunks_z,chunks_y,total_chunks,mode,repeats,edited_chunks,changed_blocks,rebuilt_chunks,meshing_median_ms,vertices,triangles,geometry_bytes";
    println!("{header}");
    writeln!(csv, "{header}").map_err(|error| format!("Erro ao escrever cabeçalho: {error}"))?;

    for chunk_size in CHUNK_SIZES {
        let config = terrain.apply_config(WorldConfig {
            chunk_size,
            ..BASE_CONFIG
        })?;
        let shape = terrain.world_shape(config)?;
        let mut world = terrain.generate_world(config)?;
        let edits = select_edits(&world, config.chunk_size);

        if edits.len() != EDITED_CHUNKS_PER_BATCH {
            return Err(format!(
                "Não foi possível selecionar {EDITED_CHUNKS_PER_BATCH} chunks distintos para atualização em lote com chunk_size={chunk_size}."
            ));
        }

        let rebuild_chunks: Vec<ChunkCoord> = edits.iter().map(|edit| edit.coord).collect();
        eprintln!(
            "[benchmark-multi-update] chunk_size={chunk_size}; mundo {}x{}x{}; {} chunks editados e reconstruídos por lote; repetições={repeats}",
            shape.width_blocks,
            shape.depth_blocks,
            shape.height_blocks,
            edits.len()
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
                // Simula um lote de alterações distribuídas por chunks diferentes.
                // Todas as alterações são aplicadas antes de iniciar o cronômetro.
                for edit in &edits {
                    if !world.set_block(edit.position, BlockId::Air) {
                        return Err(format!(
                            "Falha ao remover bloco em {:?}.",
                            edit.position
                        ));
                    }
                }

                let started = Instant::now();
                let mut totals = MeshTotals::default();
                for coord in &rebuild_chunks {
                    let chunk = world
                        .get_chunk(*coord)
                        .expect("Chunk selecionado deve permanecer carregado.");
                    totals.include(ChunkMesh::build_with_mode(chunk, &world, mode));
                }
                samples.push(started.elapsed());
                last_totals = totals;

                // Restaura o mundo fora da região cronometrada.
                for edit in &edits {
                    if !world.set_block(edit.position, BlockId::Ground) {
                        return Err(format!(
                            "Falha ao restaurar bloco em {:?}.",
                            edit.position
                        ));
                    }
                }

                eprintln!(
                    "[benchmark-multi-update] chunk_size={chunk_size} / {}: repetição {}/{} concluída",
                    mode.as_str(),
                    iteration + 1,
                    repeats
                );
            }

            let elapsed_ms = median(samples).as_secs_f64() * 1000.0;
            let row = format!(
                "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{:.3},{},{},{}",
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
                edits.len(),
                edits.len(),
                rebuild_chunks.len(),
                elapsed_ms,
                last_totals.vertices,
                last_totals.triangles,
                last_totals.geometry_bytes
            );
            println!("{row}");
            writeln!(csv, "{row}")
                .map_err(|error| format!("Erro ao escrever resultado: {error}"))?;
        }
    }

    csv.flush().map_err(|error| format!("Erro ao finalizar CSV: {error}"))?;
    eprintln!("[benchmark-multi-update] resultados salvos em benchmark_multi_chunk_update.csv");
    Ok(())
}

fn select_edits(world: &World, chunk_size: i32) -> Vec<ChunkEdit> {
    let mut coords: Vec<ChunkCoord> = world
        .chunks()
        .map(|chunk| chunk.coord())
        .filter(|coord| coord.y == 0)
        .collect();
    coords.sort_unstable_by_key(|coord| (coord.x, coord.z));

    let mut x_coordinates: Vec<i32> = coords.iter().map(|coord| coord.x).collect();
    x_coordinates.sort_unstable();
    x_coordinates.dedup();

    let mut z_coordinates: Vec<i32> = coords.iter().map(|coord| coord.z).collect();
    z_coordinates.sort_unstable();
    z_coordinates.dedup();

    let mut selected = Vec::with_capacity(EDITED_CHUNKS_PER_BATCH);

    // Seleciona uma grade 4x4 de chunks distribuída por toda a região horizontal.
    for x_index in 0..4 {
        for z_index in 0..4 {
            let x = x_coordinates[x_index * (x_coordinates.len() - 1) / 3];
            let z = z_coordinates[z_index * (z_coordinates.len() - 1) / 3];
            let Some(&coord) = coords.iter().find(|coord| coord.x == x && coord.z == z) else {
                continue;
            };

            if let Some(position) = find_interior_ground_block(world, coord, chunk_size) {
                selected.push(ChunkEdit { coord, position });
            }
        }
    }

    selected
}

fn find_interior_ground_block(
    world: &World,
    coord: ChunkCoord,
    chunk_size: i32,
) -> Option<BlockPos> {
    let origin = coord.origin_with_size(chunk_size);
    for y in 0..chunk_size {
        for z in 1..(chunk_size - 1) {
            for x in 1..(chunk_size - 1) {
                let position = BlockPos::new(origin.x + x, origin.y + y, origin.z + z);
                if world.get_block(position) == BlockId::Ground {
                    return Some(position);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::TerrainMode;
    use std::collections::HashSet;

    #[test]
    fn selects_sixteen_distinct_interior_chunks_for_each_chunk_size() {
        let terrain = BenchmarkTerrain::new(TerrainMode::Flat, 2026, None);

        for chunk_size in CHUNK_SIZES {
            let config = terrain
                .apply_config(WorldConfig {
                    chunk_size,
                    ..BASE_CONFIG
                })
                .unwrap();
            let world = terrain.generate_world(config).unwrap();
            let edits = select_edits(&world, chunk_size);

            assert_eq!(edits.len(), EDITED_CHUNKS_PER_BATCH);
            let unique_chunks: HashSet<ChunkCoord> =
                edits.iter().map(|edit| edit.coord).collect();
            assert_eq!(unique_chunks.len(), EDITED_CHUNKS_PER_BATCH);

            for edit in edits {
                assert_eq!(world.get_block(edit.position), BlockId::Ground);
                assert_eq!(
                    edit.position.chunk_coord_with_size(chunk_size),
                    edit.coord
                );
                let [local_x, _, local_z] =
                    edit.position.local_coords_with_size(chunk_size);
                assert!(local_x > 0 && local_x < (chunk_size - 1) as usize);
                assert!(local_z > 0 && local_z < (chunk_size - 1) as usize);
            }
        }
    }
}
