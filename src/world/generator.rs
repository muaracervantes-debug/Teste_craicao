use super::{BlockId, Chunk, ChunkCoord, World};

/// Gera uma região plana estática.
///
/// radius_chunks = 4 produz uma região de 9 x 9 chunks (81 no total).
/// Cada chunk recebe uma camada de blocos Ground em Y local = 0.
pub fn generate_flat_world(radius_chunks: i32) -> World {
    let side = (radius_chunks * 2 + 1).max(1) as usize;
    let mut world = World::with_capacity(side * side);

    for z in -radius_chunks..=radius_chunks {
        for x in -radius_chunks..=radius_chunks {
            let coord = ChunkCoord::new(x, 0, z);
            let mut chunk = Chunk::new(coord);
            chunk.fill_horizontal_layer(0, BlockId::Ground);
            world.insert_chunk(chunk);
        }
    }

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
}
