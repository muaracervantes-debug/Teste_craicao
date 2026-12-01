use super::{BlockId, Chunk, ChunkCoord, World, WorldConfig};

const HEIGHTMAP_SCALE: i32 = 12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TerrainMode {
    #[default]
    Flat,
    Heightmap,
}

impl TerrainMode {
    pub fn from_env() -> Self {
        match std::env::var("TERRAIN_MODE") {
            Ok(value) if value.eq_ignore_ascii_case("heightmap") => Self::Heightmap,
            _ => Self::Flat,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::Heightmap => "heightmap",
        }
    }
}

pub fn generate_flat_world(radius_chunks: i32) -> World {
    generate_world(WorldConfig {
        chunk_radius: radius_chunks.max(0),
        ..WorldConfig::default()
    })
}

pub fn generate_world(config: WorldConfig) -> World {
    generate_world_with_mode(config, TerrainMode::Flat, 0)
}

pub fn generate_world_with_mode(config: WorldConfig, mode: TerrainMode, seed: u32) -> World {
    generate_world_around(config, ChunkCoord::new(0, 0, 0), mode, seed)
}

pub fn generate_world_around(
    config: WorldConfig,
    center: ChunkCoord,
    mode: TerrainMode,
    seed: u32,
) -> World {
    assert!(
        config.validate().is_ok(),
        "Configuração de mundo inválida: {:?}",
        config
    );

    let total_chunks = config.total_chunk_count() as usize;
    let mut world = World::with_config(total_chunks, config);

    for chunk_y in 0..config.vertical_chunk_count() as i32 {
        for z in center.z - config.chunk_radius..=center.z + config.chunk_radius {
            for x in center.x - config.chunk_radius..=center.x + config.chunk_radius {
                let coord = ChunkCoord::new(x, chunk_y, z);
                world.insert_chunk(generate_chunk(config, coord, mode, seed));
            }
        }
    }

    debug_assert_eq!(world.chunk_count(), total_chunks);
    world
}

/// Gera os dados CPU de um chunk isolado; pode ser executado em uma thread worker.
pub fn generate_chunk(
    config: WorldConfig,
    coord: ChunkCoord,
    mode: TerrainMode,
    seed: u32,
) -> Chunk {
    assert!(
        config.validate().is_ok(),
        "Configuração de mundo inválida: {:?}",
        config
    );
    assert!(
        (0..config.vertical_chunk_count() as i32).contains(&coord.y),
        "Coordenada vertical fora do volume configurado."
    );

    let mut chunk = Chunk::new_with_size(coord, config.chunk_size);
    let size = config.chunk_size as usize;
    let world_y_start = coord.y * config.chunk_size;

    match mode {
        TerrainMode::Flat => {
            let height =
                (config.layer_height - world_y_start).clamp(0, config.chunk_size) as usize;
            for local_y in 0..height {
                chunk.fill_horizontal_layer(local_y, BlockId::Ground);
            }
        }
        TerrainMode::Heightmap => {
            for local_z in 0..size {
                for local_x in 0..size {
                    let world_x = coord.x * config.chunk_size + local_x as i32;
                    let world_z = coord.z * config.chunk_size + local_z as i32;
                    let column_height = height_at(world_x, world_z, config.layer_height, seed);
                    let height =
                        (column_height - world_y_start).clamp(0, config.chunk_size) as usize;
                    for local_y in 0..height {
                        chunk.set_local(local_x, local_y, local_z, BlockId::Ground);
                    }
                }
            }
        }
    }

    chunk
}

fn height_at(x: i32, z: i32, max_height: i32, seed: u32) -> i32 {
    if max_height <= 1 {
        return 1;
    }

    let cell_x = x.div_euclid(HEIGHTMAP_SCALE);
    let cell_z = z.div_euclid(HEIGHTMAP_SCALE);
    let tx = smoothstep(x.rem_euclid(HEIGHTMAP_SCALE) as f32 / HEIGHTMAP_SCALE as f32);
    let tz = smoothstep(z.rem_euclid(HEIGHTMAP_SCALE) as f32 / HEIGHTMAP_SCALE as f32);

    let a = lattice_noise(cell_x, cell_z, seed);
    let b = lattice_noise(cell_x + 1, cell_z, seed);
    let c = lattice_noise(cell_x, cell_z + 1, seed);
    let d = lattice_noise(cell_x + 1, cell_z + 1, seed);
    let top = lerp(a, b, tx);
    let bottom = lerp(c, d, tx);
    let value = lerp(top, bottom, tz).clamp(0.0, 1.0);

    (1.0 + value * (max_height - 1) as f32)
        .round()
        .clamp(1.0, max_height as f32) as i32
}

fn lattice_noise(x: i32, z: i32, seed: u32) -> f32 {
    let mut value =
        seed ^ (x as u32).wrapping_mul(0x9E37_79B9) ^ (z as u32).wrapping_mul(0x85EB_CA6B);
    value ^= value >> 16;
    value = value.wrapping_mul(0x7FEB_352D);
    value ^= value >> 15;
    value = value.wrapping_mul(0x846C_A68B);
    value ^= value >> 16;
    value as f32 / u32::MAX as f32
}

#[inline]
fn smoothstep(value: f32) -> f32 {
    value * value * (3.0 - 2.0 * value)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{BlockPos, CHUNK_SIZE};

    fn column_height(world: &World, x: i32, z: i32, max_height: i32) -> i32 {
        (0..max_height)
            .rev()
            .find(|&y| world.get_block(BlockPos::new(x, y, z)).is_solid())
            .map_or(0, |y| y + 1)
    }

    #[test]
    fn flat_generator_creates_expected_number_of_chunks() {
        assert_eq!(generate_flat_world(4).chunk_count(), 81);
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
        assert_eq!(
            generate_flat_world(0).get_block(BlockPos::new(0, 1, 0)),
            BlockId::Air
        );
    }

    #[test]
    fn taller_flat_terrain_spans_vertical_chunks_without_gaps() {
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

    #[test]
    fn heightmap_produces_multiple_heights_and_is_deterministic_for_a_seed() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 24,
            chunk_radius: 2,
        };
        let first = generate_world_with_mode(config, TerrainMode::Heightmap, 1234);
        let second = generate_world_with_mode(config, TerrainMode::Heightmap, 1234);
        let mut observed_heights = std::collections::HashSet::new();

        for z in -16..16 {
            for x in -16..16 {
                let first_height = column_height(&first, x, z, config.layer_height);
                let second_height = column_height(&second, x, z, config.layer_height);
                assert_eq!(first_height, second_height);
                observed_heights.insert(first_height);
            }
        }
        assert!(observed_heights.len() > 1);
    }

    #[test]
    fn heightmap_columns_are_filled_without_gaps_across_chunk_boundaries() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 24,
            chunk_radius: 1,
        };
        let world = generate_world_with_mode(config, TerrainMode::Heightmap, 2026);

        for x in -8..16 {
            for z in -8..16 {
                let height = column_height(&world, x, z, config.layer_height);
                assert!((1..=config.layer_height).contains(&height));
                for y in 0..height {
                    assert_eq!(world.get_block(BlockPos::new(x, y, z)), BlockId::Ground);
                }
                assert_eq!(
                    world.get_block(BlockPos::new(x, height, z)),
                    BlockId::Air
                );
            }
        }
    }

    #[test]
    fn heightmap_changes_when_seed_changes() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 24,
            chunk_radius: 1,
        };
        let first = generate_world_with_mode(config, TerrainMode::Heightmap, 1);
        let second = generate_world_with_mode(config, TerrainMode::Heightmap, 2);
        let differs = (-8..16).any(|x| {
            (-8..16).any(|z| {
                column_height(&first, x, z, config.layer_height)
                    != column_height(&second, x, z, config.layer_height)
            })
        });
        assert!(differs);
    }

    #[test]
    fn world_can_be_generated_around_a_non_origin_chunk() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 10,
            chunk_radius: 1,
        };
        let center = ChunkCoord::new(5, 0, -3);
        let world = generate_world_around(config, center, TerrainMode::Flat, 0);
        assert_eq!(world.chunk_count(), 9);
        assert!(world.get_chunk(ChunkCoord::new(4, 0, -4)).is_some());
        assert!(world.get_chunk(ChunkCoord::new(6, 0, -2)).is_some());
        assert!(world.get_chunk(ChunkCoord::new(0, 0, 0)).is_none());
    }

    #[test]
    fn single_chunk_generation_matches_the_full_world_generator() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 19,
            chunk_radius: 1,
        };
        let mode = TerrainMode::Heightmap;
        let seed = 873;
        let world = generate_world_with_mode(config, mode, seed);
        let coord = ChunkCoord::new(1, 1, -1);
        let generated = generate_chunk(config, coord, mode, seed);
        let stored = world.get_chunk(coord).unwrap();

        for y in 0..config.chunk_size as usize {
            for z in 0..config.chunk_size as usize {
                for x in 0..config.chunk_size as usize {
                    assert_eq!(generated.get_local(x, y, z), stored.get_local(x, y, z));
                }
            }
        }
    }
}
