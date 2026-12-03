use std::{
    fs::File,
    io::{BufWriter, Write},
    time::Instant,
};

use crate::{
    mesh::{ChunkMesh, MeshingMode},
    world::{BlockId, Chunk, ChunkCoord, World, WorldConfig},
};

use super::{BenchmarkTerrain, MeshTotals, median};

const CHUNK_SIZES: [i32; 3] = [8, 16, 32];
const MODES: [MeshingMode; 4] = [
    MeshingMode::FaceCulling,
    MeshingMode::Greedy,
    MeshingMode::BinaryGreedy,
    MeshingMode::StreamingBinaryGreedy,
];

#[derive(Clone, Copy, Debug)]
enum Profile {
    Flat,
    RollingHills,
    SteepRidges,
    Terraced,
    Caves,
    RandomBlocks,
    Checkerboard,
}

impl Profile {
    const ALL: [Self; 7] = [
        Self::Flat,
        Self::RollingHills,
        Self::SteepRidges,
        Self::Terraced,
        Self::Caves,
        Self::RandomBlocks,
        Self::Checkerboard,
    ];

    const fn as_str(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::RollingHills => "rolling_hills",
            Self::SteepRidges => "steep_ridges",
            Self::Terraced => "terraced",
            Self::Caves => "caves",
            Self::RandomBlocks => "random_blocks",
            Self::Checkerboard => "checkerboard",
        }
    }
}

pub(super) fn run(repeats: usize, terrain: BenchmarkTerrain) -> Result<(), String> {
    let file = File::create("benchmark_terrain_profiles.csv").map_err(|error| {
        format!("Não foi possível criar benchmark_terrain_profiles.csv: {error}")
    })?;
    let mut csv = BufWriter::new(file);
    let header = "profile,chunk_size,layer_height,terrain_mode,terrain_seed,world_width_blocks,world_depth_blocks,world_height_blocks,chunks_x,chunks_z,chunks_y,total_chunks,mode,repeats,solid_blocks,meshing_median_ms,vertices,triangles,geometry_bytes";
    println!("{header}");
    writeln!(csv, "{header}").map_err(|error| format!("Erro ao escrever cabeçalho: {error}"))?;

    for chunk_size in CHUNK_SIZES {
        let config = terrain.apply_config(WorldConfig {
            chunk_size,
            layer_height: 64,
            chunk_radius: 1,
        })?;
        let shape = terrain.world_shape(config)?;

        for profile in Profile::ALL {
            eprintln!(
                "[benchmark-terrain] perfil={} chunk={} mundo={}x{}x{}",
                profile.as_str(),
                chunk_size,
                shape.width_blocks,
                shape.depth_blocks,
                shape.height_blocks
            );
            let (world, solid_blocks) =
                generate_profile_world(config, shape, profile, terrain.seed());

            for mode in MODES {
                let mut samples = Vec::with_capacity(repeats);
                let mut totals = MeshTotals::default();

                for iteration in 0..repeats {
                    let started = Instant::now();
                    let mut current = MeshTotals::default();
                    for chunk in world.chunks() {
                        current.include(ChunkMesh::build_with_mode(chunk, &world, mode));
                    }
                    samples.push(started.elapsed());
                    totals = current;
                    eprintln!(
                        "[benchmark-terrain] {} / {} / {}: {}/{}",
                        profile.as_str(),
                        chunk_size,
                        mode.as_str(),
                        iteration + 1,
                        repeats
                    );
                }

                let elapsed_ms = median(samples).as_secs_f64() * 1000.0;
                let row = format!(
                    "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{:.3},{},{},{}",
                    profile.as_str(),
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
                    solid_blocks,
                    elapsed_ms,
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
    eprintln!("[benchmark-terrain] resultados salvos em benchmark_terrain_profiles.csv");
    Ok(())
}

fn generate_profile_world(
    config: WorldConfig,
    shape: super::BenchmarkWorldShape,
    profile: Profile,
    seed: u32,
) -> (World, u64) {
    let mut world = World::with_config(shape.total_chunks(), config);
    let size = config.chunk_size as usize;
    let mut solid_blocks = 0_u64;

    for chunk_y in 0..shape.chunks_y as i32 {
        for chunk_z in shape.min_chunk_z..shape.min_chunk_z + shape.chunks_z as i32 {
            for chunk_x in shape.min_chunk_x..shape.min_chunk_x + shape.chunks_x as i32 {
                let coord = ChunkCoord::new(chunk_x, chunk_y, chunk_z);
                let mut chunk = Chunk::new_with_size(coord, config.chunk_size);
                let origin = coord.origin_with_size(config.chunk_size);

                for y in 0..size {
                    for z in 0..size {
                        for x in 0..size {
                            let wx = origin.x + x as i32;
                            let wy = origin.y + y as i32;
                            let wz = origin.z + z as i32;
                            if is_solid(profile, wx, wy, wz, config.layer_height, seed) {
                                chunk.set_local(x, y, z, BlockId::Ground);
                                solid_blocks += 1;
                            }
                        }
                    }
                }

                world.insert_chunk(chunk);
            }
        }
    }

    debug_assert_eq!(world.chunk_count(), shape.total_chunks());
    (world, solid_blocks)
}

fn is_solid(profile: Profile, x: i32, y: i32, z: i32, max_height: i32, seed: u32) -> bool {
    match profile {
        Profile::Flat => y < 16,
        Profile::RollingHills => {
            y < 12 + (hash3(x.div_euclid(3), 0, z.div_euclid(3), seed) % 45) as i32
        },
        Profile::SteepRidges => {
            let distance = (x.rem_euclid(32) - 16).abs();
            let height = (62 - distance * 3 + (z.rem_euclid(16) / 4)).clamp(3, max_height);
            y < height
        }
        Profile::Terraced => {
            let raw = 8 + (hash3(x.div_euclid(12), 0, z.div_euclid(12), seed) % 7) as i32 * 8;
            y < raw.min(max_height)
        }
        Profile::Caves => {
            if y >= 52 {
                return false;
            }
            let dx = x.rem_euclid(40) - 20;
            let dy = y.rem_euclid(28) - 14;
            let dz = z.rem_euclid(40) - 20;
            let chamber = dx * dx + dy * dy + dz * dz < 90;
            let tunnel = y > 5
                && y < 46
                && hash3(
                    x.div_euclid(3),
                    y.div_euclid(3),
                    z.div_euclid(3),
                    seed ^ 0xA53A,
                ) % 100
                    < 18;
            !chamber && !tunnel
        }
        Profile::RandomBlocks => hash3(x, y, z, seed ^ 0x19C7) % 100 < 28,
        Profile::Checkerboard => (x + y + z).rem_euclid(2) == 0,
    }
}

fn hash3(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    let mut value = seed
        ^ (x as u32).wrapping_mul(0x9E37_79B9)
        ^ (y as u32).wrapping_mul(0x85EB_CA6B)
        ^ (z as u32).wrapping_mul(0xC2B2_AE35);
    value ^= value >> 16;
    value = value.wrapping_mul(0x7FEB_352D);
    value ^= value >> 15;
    value = value.wrapping_mul(0x846C_A68B);
    value ^ (value >> 16)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::TerrainMode;

    #[test]
    fn terrain_profiles_are_chunk_size_independent() {
        let terrain = BenchmarkTerrain::new(TerrainMode::Flat, 2026, None);
        let profile = Profile::Caves;
        let mut expected_solid = None;

        for chunk_size in CHUNK_SIZES {
            let config = terrain
                .apply_config(WorldConfig {
                    chunk_size,
                    layer_height: 64,
                    chunk_radius: 1,
                })
                .unwrap();
            let shape = terrain.world_shape(config).unwrap();
            let (world, solid) = generate_profile_world(config, shape, profile, terrain.seed());
            assert_eq!(world.chunk_count(), shape.total_chunks());
            if let Some(expected) = expected_solid {
                assert_eq!(solid, expected);
            } else {
                expected_solid = Some(solid);
            }
        }
    }

    #[test]
    fn terrain_profiles_produce_different_block_distributions() {
        let terrain = BenchmarkTerrain::new(TerrainMode::Flat, 2026, None);
        let config = terrain
            .apply_config(WorldConfig {
                chunk_size: 16,
                layer_height: 64,
                chunk_radius: 1,
            })
            .unwrap();
        let shape = terrain.world_shape(config).unwrap();
        let flat = generate_profile_world(config, shape, Profile::Flat, terrain.seed()).1;
        let random = generate_profile_world(config, shape, Profile::RandomBlocks, terrain.seed()).1;
        let checker =
            generate_profile_world(config, shape, Profile::Checkerboard, terrain.seed()).1;
        assert_ne!(flat, random);
        assert_ne!(random, checker);
    }
}
