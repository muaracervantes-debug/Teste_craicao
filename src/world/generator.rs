use super::{BlockId, Chunk, ChunkCoord, World, WorldConfig};

/// Compatibilidade com os testes anteriores: gera um terreno 16x16x1 por chunk.
pub fn generate_flat_world(radius_chunks: i32) -> World {
    generate_world(WorldConfig {
        chunk_radius: radius_chunks.max(0),
        ..WorldConfig::default()
    })
}

/// Gera uma camada sólida de altura configurável, dividida em chunks cúbicos.
pub fn generate_world(config: WorldConfig) -> World {
    assert!(
        config.validate().is_ok(),
        "Configuração de mundo inválida: {:?}",
        config
    );

    let side = (config.chunk_radius * 2 + 1) as usize;
    let vertical_chunk_count = config.vertical_chunk_count() as i32;
    let total_chunks = config.total_chunk_count() as usize;
    let mut world = World::with_config(total_chunks, config);

    for chunk_y in 0..vertical_chunk_count {
        let world_y_start = chunk_y * config.chunk_size;
        let blocks_in_this_chunk =
            (config.layer_height - world_y_start).clamp(0, config.chunk_size) as usize;

        for z in -config.chunk_radius..=config.chunk_radius {
            for x in -config.chunk_radius..=config.chunk_radius {
                let coord = ChunkCoord::new(x, chunk_y, z);
                let mut chunk = Chunk::new_with_size(coord, config.chunk_size);

                for local_y in 0..blocks_in_this_chunk {
                    chunk.fill_horizontal_layer(local_y, BlockId::Ground);
                }

                world.insert_chunk(chunk);
            }
        }
    }

    debug_assert_eq!(
        world.chunk_count(),
        side * side * vertical_chunk_count as usize
    );
    world
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{BlockPos, CHUNK_SIZE};

    #[test]
    fn flat_generator_creates_expected_number_of_chunks() {
        let world = generate_flat_world(4);
        assert_eq!(world.chunk_count(), 81);
    }

    #[test]
    fn flat_ground_is_continuous_across_chunk_boundaries() {
        let world = generate_flat_world(1);

        assert_eq!(world.get_block(BlockPos::new(15, 0, 4)), BlockId::Ground);
        assert_eq!(world.get_block(BlockPos::new(16, 0, 4)), BlockId::Ground);
        assert_eq!(world.get_block(BlockPos::new(-1, 0, 4)), BlockId::Ground);
        assert_eq!(
            world.get_block(BlockPos::new(-CHUNK_SIZE, 0, 4)),
            BlockId::Ground
        );
    }

    #[test]
    fn flat_world_contains_air_above_the_surface() {
        let world = generate_flat_world(0);
        assert_eq!(world.get_block(BlockPos::new(0, 1, 0)), BlockId::Air);
    }

    #[test]
    fn taller_terrain_spans_vertical_chunks_without_gaps() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 10,
            chunk_radius: 0,
        };
        let world = generate_world(config);

        assert_eq!(world.chunk_count(), 2);
        assert_eq!(world.get_block(BlockPos::new(3, 0, 3)), BlockId::Ground);
        assert_eq!(world.get_block(BlockPos::new(3, 7, 3)), BlockId::Ground);
        assert_eq!(world.get_block(BlockPos::new(3, 8, 3)), BlockId::Ground);
        assert_eq!(world.get_block(BlockPos::new(3, 9, 3)), BlockId::Ground);
        assert_eq!(world.get_block(BlockPos::new(3, 10, 3)), BlockId::Air);
    }

    #[test]
    fn custom_chunk_size_keeps_horizontal_neighbors_connected() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 2,
            chunk_radius: 1,
        };
        let world = generate_world(config);

        assert_eq!(world.get_block(BlockPos::new(7, 1, 4)), BlockId::Ground);
        assert_eq!(world.get_block(BlockPos::new(8, 1, 4)), BlockId::Ground);
        assert_eq!(world.get_block(BlockPos::new(-1, 1, 4)), BlockId::Ground);
        assert_eq!(world.chunk_count(), 9);
    }
}
