mod build_destroy;
mod gpu;
mod memory;
mod multi_update;
mod parallel;
mod parallel_world;
mod rendering;
mod stability;
mod streaming;
mod terrain_profiles;
mod updates;
mod zombies;

use std::{
    fs::File,
    hint::black_box,
    io::{BufWriter, Write},
    time::{Duration, Instant},
};

use crate::{
    mesh::{ChunkMesh, MeshingMode},
    world::{
        BlockId, BlockPos, ChunkCoord, MAX_LAYER_HEIGHT, TerrainMode, World, WorldConfig,
        generate_chunk,
    },
};

const DEFAULT_TERRAIN_SEED: u32 = 2026;
const DEFAULT_PROCEDURAL_HEIGHT: i32 = 64;

/// Dimensões físicas comuns aos benchmarks que comparam tamanhos de chunk.
pub(super) const BENCHMARK_WORLD_WIDTH_BLOCKS: i32 = 128;
pub(super) const BENCHMARK_WORLD_DEPTH_BLOCKS: i32 = 128;
pub(super) const BENCHMARK_WORLD_HEIGHT_BLOCKS: i32 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BenchmarkWorldShape {
    pub(super) width_blocks: i32,
    pub(super) depth_blocks: i32,
    pub(super) height_blocks: i32,
    pub(super) chunks_x: usize,
    pub(super) chunks_z: usize,
    pub(super) chunks_y: usize,
    pub(super) min_chunk_x: i32,
    pub(super) min_chunk_z: i32,
}

impl BenchmarkWorldShape {
    pub(super) const fn total_chunks(self) -> usize {
        self.chunks_x * self.chunks_z * self.chunks_y
    }

    pub(super) const fn total_voxels(self) -> u64 {
        self.width_blocks as u64 * self.depth_blocks as u64 * self.height_blocks as u64
    }
}

/// Configuração compartilhada por todos os benchmarks de terreno.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BenchmarkTerrain {
    mode: TerrainMode,
    seed: u32,
    procedural_height: Option<i32>,
}

impl BenchmarkTerrain {
    pub(super) fn from_env() -> Result<Self, String> {
        let mode_value = match std::env::var("TERRAIN_MODE") {
            Ok(value) => value,
            Err(std::env::VarError::NotPresent) => "flat".to_owned(),
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err("TERRAIN_MODE contém um valor que não é texto válido.".to_owned());
            }
        };

        let mode = match mode_value.trim().to_ascii_lowercase().as_str() {
            "flat" => TerrainMode::Flat,
            "heightmap" | "procedural" => TerrainMode::Heightmap,
            other => {
                return Err(format!(
                    "TERRAIN_MODE inválido: {other:?}. Use flat, heightmap ou procedural."
                ));
            }
        };

        let seed = match std::env::var("TERRAIN_SEED") {
            Ok(value) => value.parse::<u32>().map_err(|_| {
                format!(
                    "TERRAIN_SEED inválida: {value:?}. Informe um inteiro entre 0 e {}.",
                    u32::MAX
                )
            })?,
            Err(std::env::VarError::NotPresent) => DEFAULT_TERRAIN_SEED,
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err("TERRAIN_SEED contém um valor que não é texto válido.".to_owned());
            }
        };

        let procedural_height = if mode == TerrainMode::Heightmap {
            let height = match std::env::var("BENCHMARK_TERRAIN_HEIGHT") {
                Ok(value) => value.parse::<i32>().map_err(|_| {
                    format!(
                        "BENCHMARK_TERRAIN_HEIGHT inválida: {value:?}. Informe um inteiro entre 1 e {MAX_LAYER_HEIGHT}."
                    )
                })?,
                Err(std::env::VarError::NotPresent) => DEFAULT_PROCEDURAL_HEIGHT,
                Err(std::env::VarError::NotUnicode(_)) => {
                    return Err(
                        "BENCHMARK_TERRAIN_HEIGHT contém um valor que não é texto válido."
                            .to_owned(),
                    );
                }
            };

            if !(1..=MAX_LAYER_HEIGHT).contains(&height) {
                return Err(format!(
                    "BENCHMARK_TERRAIN_HEIGHT fora do limite: {height}. Use um valor entre 1 e {MAX_LAYER_HEIGHT}."
                ));
            }
            Some(height)
        } else {
            None
        };

        Ok(Self {
            mode,
            seed,
            procedural_height,
        })
    }

    #[cfg(test)]
    fn new(mode: TerrainMode, seed: u32, procedural_height: Option<i32>) -> Self {
        Self {
            mode,
            seed,
            procedural_height,
        }
    }

    pub(super) const fn mode_name(self) -> &'static str {
        self.mode.as_str()
    }

    pub(super) const fn seed(self) -> u32 {
        self.seed
    }

    pub(super) const fn max_height(self) -> Option<i32> {
        self.procedural_height
    }

    pub(super) fn apply_config(self, mut config: WorldConfig) -> Result<WorldConfig, String> {
        config.layer_height = self
            .procedural_height
            .unwrap_or(BENCHMARK_WORLD_HEIGHT_BLOCKS);

        if config.chunk_size <= 0
            || BENCHMARK_WORLD_WIDTH_BLOCKS % config.chunk_size != 0
            || BENCHMARK_WORLD_DEPTH_BLOCKS % config.chunk_size != 0
            || config.layer_height < 33
            || config.layer_height % config.chunk_size != 0
            || config.layer_height % 32 != 0
        {
            return Err(format!(
                "O chunk de tamanho {} não divide exatamente o mundo de benchmark {}x{}x{}. Use tamanhos que dividam as três dimensões e altura de pelo menos 33 blocos, múltipla de 32.",
                config.chunk_size,
                BENCHMARK_WORLD_WIDTH_BLOCKS,
                BENCHMARK_WORLD_DEPTH_BLOCKS,
                config.layer_height
            ));
        }

        // O campo radius continua sendo usado por WorldConfig::validate como
        // estimativa conservadora. O mundo real é gerado por limites exatos abaixo.
        let chunks_x = BENCHMARK_WORLD_WIDTH_BLOCKS / config.chunk_size;
        config.chunk_radius = (chunks_x + 1) / 2;

        config.validate().map_err(|error| {
            format!(
                "Configuração do benchmark inválida para terreno {} (seed {}): {error}",
                self.mode_name(),
                self.seed
            )
        })?;
        Ok(config)
    }

    pub(super) fn world_shape(self, config: WorldConfig) -> Result<BenchmarkWorldShape, String> {
        let config = self.apply_config(config)?;
        let chunks_x = (BENCHMARK_WORLD_WIDTH_BLOCKS / config.chunk_size) as usize;
        let chunks_z = (BENCHMARK_WORLD_DEPTH_BLOCKS / config.chunk_size) as usize;
        let chunks_y = (config.layer_height / config.chunk_size) as usize;

        Ok(BenchmarkWorldShape {
            width_blocks: BENCHMARK_WORLD_WIDTH_BLOCKS,
            depth_blocks: BENCHMARK_WORLD_DEPTH_BLOCKS,
            height_blocks: config.layer_height,
            chunks_x,
            chunks_z,
            chunks_y,
            min_chunk_x: -(chunks_x as i32 / 2),
            min_chunk_z: -(chunks_z as i32 / 2),
        })
    }

    pub(super) fn generate_world(self, config: WorldConfig) -> Result<World, String> {
        let config = self.apply_config(config)?;
        let shape = self.world_shape(config)?;
        let mut world = World::with_config(shape.total_chunks(), config);

        for chunk_y in 0..shape.chunks_y as i32 {
            for z in shape.min_chunk_z..shape.min_chunk_z + shape.chunks_z as i32 {
                for x in shape.min_chunk_x..shape.min_chunk_x + shape.chunks_x as i32 {
                    let coord = ChunkCoord::new(x, chunk_y, z);
                    world.insert_chunk(generate_chunk(config, coord, self.mode, self.seed));
                }
            }
        }

        debug_assert_eq!(world.chunk_count(), shape.total_chunks());
        Ok(world)
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MeshTotals {
    pub(super) vertices: usize,
    pub(super) indices: usize,
    pub(super) triangles: usize,
    pub(super) geometry_bytes: usize,
}

impl MeshTotals {
    pub(super) fn include(&mut self, mesh: ChunkMesh) {
        self.vertices += mesh.vertices.len();
        self.indices += mesh.indices.len();
        self.triangles += mesh.triangle_count();
        self.geometry_bytes += mesh.geometry_bytes();
        black_box((mesh.vertices.len(), mesh.indices.len()));
    }

    pub(super) fn merge(&mut self, other: Self) {
        self.vertices += other.vertices;
        self.indices += other.indices;
        self.triangles += other.triangles;
        self.geometry_bytes += other.geometry_bytes;
    }
}

fn measure_mesh(world: &World, mode: MeshingMode) -> (Duration, MeshTotals) {
    let total_chunks = world.chunk_count();
    eprintln!(
        "[benchmark] iniciando {} em {} chunks",
        mode.as_str(),
        total_chunks
    );

    let started = Instant::now();
    let mut totals = MeshTotals::default();
    for chunk in world.chunks() {
        totals.include(ChunkMesh::build_with_mode(chunk, world, mode));
    }
    let elapsed = started.elapsed();

    eprintln!("[benchmark] {} concluído", mode.as_str());
    (elapsed, totals)
}

pub(super) fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort_unstable();
    let middle = samples.len() / 2;
    if samples.len() % 2 == 0 {
        (samples[middle - 1] + samples[middle]) / 2
    } else {
        samples[middle]
    }
}

/// Localiza deterministicamente um bloco sólido para os benchmarks de atualização.
/// Mantém um chunk vertical intermediário para que os seis vizinhos ortogonais existam.
pub(super) fn find_update_target(
    world: &World,
    config: WorldConfig,
    boundary_x: bool,
) -> Result<(ChunkCoord, BlockPos), String> {
    if config.vertical_chunk_count() < 3 {
        return Err(
            "Os benchmarks de atualização exigem pelo menos três camadas verticais de chunks. Aumente BENCHMARK_TERRAIN_HEIGHT."
                .to_owned(),
        );
    }
    if config.chunk_radius < 1 {
        return Err("Os benchmarks de atualização exigem chunk_radius de pelo menos 1.".to_owned());
    }

    let chunk_y = 1;
    let radius = config.chunk_radius - 1;
    let mut candidates = Vec::new();
    for z in -radius..=radius {
        for x in -radius..=radius {
            candidates.push(ChunkCoord::new(x, chunk_y, z));
        }
    }
    candidates.sort_unstable_by_key(|coord| (coord.x.abs() + coord.z.abs(), coord.z, coord.x));

    for coord in candidates {
        if world.get_chunk(coord).is_none() {
            continue;
        }
        let origin = coord.origin_with_size(config.chunk_size);
        let local_x_start = if boundary_x { config.chunk_size - 1 } else { 0 };
        let local_x_end = config.chunk_size;

        for local_y in (0..config.chunk_size).rev() {
            for local_z in 0..config.chunk_size {
                for local_x in local_x_start..local_x_end {
                    let position =
                        BlockPos::new(origin.x + local_x, origin.y + local_y, origin.z + local_z);
                    if world.get_block(position) == BlockId::Ground {
                        return Ok((coord, position));
                    }
                }
            }
        }
    }

    Err(if boundary_x {
        "Não foi encontrado bloco sólido na face positiva de X de nenhum chunk interno. Tente outra seed ou aumente BENCHMARK_TERRAIN_HEIGHT.".to_owned()
    } else {
        "Não foi encontrado bloco sólido no segundo nível vertical dos chunks. Tente outra seed ou aumente BENCHMARK_TERRAIN_HEIGHT.".to_owned()
    })
}

pub(super) fn update_neighbor_chunks(center: ChunkCoord) -> [ChunkCoord; 6] {
    [
        ChunkCoord::new(center.x - 1, center.y, center.z),
        ChunkCoord::new(center.x + 1, center.y, center.z),
        ChunkCoord::new(center.x, center.y - 1, center.z),
        ChunkCoord::new(center.x, center.y + 1, center.z),
        ChunkCoord::new(center.x, center.y, center.z - 1),
        ChunkCoord::new(center.x, center.y, center.z + 1),
    ]
}

/// Executa o benchmark original de geração e construção completa de malhas.
pub fn run(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    run_with_terrain(repeats, terrain)
}

fn run_with_terrain(repeats: usize, terrain: BenchmarkTerrain) -> Result<(), String> {
    let base_configurations = [
        WorldConfig {
            chunk_size: 8,
            layer_height: BENCHMARK_WORLD_HEIGHT_BLOCKS,
            chunk_radius: 1,
        },
        WorldConfig {
            chunk_size: 16,
            layer_height: BENCHMARK_WORLD_HEIGHT_BLOCKS,
            chunk_radius: 1,
        },
        WorldConfig {
            chunk_size: 32,
            layer_height: BENCHMARK_WORLD_HEIGHT_BLOCKS,
            chunk_radius: 1,
        },
    ];
    let modes = [
        MeshingMode::FaceCulling,
        MeshingMode::Greedy,
        MeshingMode::BinaryGreedy,
        MeshingMode::StreamingBinaryGreedy,
    ];

    eprintln!(
        "[benchmark] iniciado; terreno: {} | seed: {} | altura máxima: {:?} | repetições: {repeats}",
        terrain.mode_name(),
        terrain.seed(),
        terrain.max_height()
    );

    let file = File::create("benchmark_results.csv")
        .map_err(|error| format!("Não foi possível criar benchmark_results.csv: {error}"))?;
    let mut csv_file = BufWriter::new(file);
    let header = "chunk_size,layer_height,terrain_mode,terrain_seed,world_width_blocks,world_depth_blocks,world_height_blocks,chunks_x,chunks_z,chunks_y,chunks,mode,repeats,generation_median_ms,meshing_median_ms,vertices,triangles,geometry_bytes";
    println!("{header}");
    writeln!(csv_file, "{header}")
        .map_err(|error| format!("Erro ao escrever o cabeçalho do CSV: {error}"))?;

    for (config_index, base_config) in base_configurations.into_iter().enumerate() {
        let config = terrain.apply_config(base_config)?;
        let shape = terrain.world_shape(config)?;
        eprintln!(
            "[benchmark] configuração {}/{}: {:?}; mundo {}x{}x{} blocos; {}x{}x{} chunks",
            config_index + 1,
            base_configurations.len(),
            config,
            shape.width_blocks,
            shape.depth_blocks,
            shape.height_blocks,
            shape.chunks_x,
            shape.chunks_z,
            shape.chunks_y
        );

        let mut generation_samples = Vec::with_capacity(repeats);
        let mut mesh_samples: [Vec<Duration>; 4] =
            std::array::from_fn(|_| Vec::with_capacity(repeats));
        let mut mesh_totals = [MeshTotals::default(); 4];
        let mut chunk_count = 0usize;

        for iteration in 0..repeats {
            eprintln!(
                "[benchmark] configuração {}, repetição {}/{}: gerando mundo",
                config_index + 1,
                iteration + 1,
                repeats
            );
            let generation_started = Instant::now();
            let world = terrain.generate_world(config)?;
            generation_samples.push(generation_started.elapsed());
            chunk_count = world.chunk_count();

            eprintln!(
                "[benchmark] mundo gerado: {} chunks; iniciando cálculo das malhas",
                chunk_count
            );

            // Rotaciona a ordem em cada repetição para reduzir viés de cache/aquecimento.
            for offset in 0..modes.len() {
                let mode_index = (iteration + offset) % modes.len();
                let mode = modes[mode_index];
                let (elapsed, totals) = measure_mesh(&world, mode);
                mesh_samples[mode_index].push(elapsed);
                mesh_totals[mode_index] = totals;
            }

            black_box(world.chunk_count());
            eprintln!(
                "[benchmark] configuração {}, repetição {}/{} concluída",
                config_index + 1,
                iteration + 1,
                repeats
            );
        }

        let generation_ms = median(generation_samples).as_secs_f64() * 1000.0;
        for (mode_index, mode) in modes.iter().copied().enumerate() {
            let meshing_ms =
                median(std::mem::take(&mut mesh_samples[mode_index])).as_secs_f64() * 1000.0;
            let totals = mesh_totals[mode_index];
            let row = format!(
                "{},{},{},{},{},{},{},{},{},{},{},{},{},{:.3},{:.3},{},{},{}",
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
                chunk_count,
                mode.as_str(),
                repeats,
                generation_ms,
                meshing_ms,
                totals.vertices,
                totals.triangles,
                totals.geometry_bytes
            );

            println!("{row}");
            writeln!(csv_file, "{row}")
                .map_err(|error| format!("Erro ao escrever os resultados: {error}"))?;
        }

        eprintln!(
            "[benchmark] configuração {}/{} concluída",
            config_index + 1,
            base_configurations.len()
        );
    }

    csv_file
        .flush()
        .map_err(|error| format!("Erro ao finalizar benchmark_results.csv: {error}"))?;
    eprintln!(
        "[benchmark] CSV salvo em: {}",
        std::env::current_dir()
            .map(|path| path.join("benchmark_results.csv").display().to_string())
            .unwrap_or_else(|_| "benchmark_results.csv".to_owned())
    );
    eprintln!("[benchmark] finalizado");
    Ok(())
}

pub fn run_partial_update(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    updates::run_partial_update(repeats, terrain)
}

pub fn run_boundary_update(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    updates::run_boundary_update(repeats, terrain)
}

pub fn run_multi_chunk_update(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    multi_update::run(repeats, terrain)
}

pub fn run_parallel(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    parallel::run(repeats, terrain)
}

pub fn run_parallel_world(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    parallel_world::run(repeats, terrain)
}

pub fn run_terrain_profiles(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    terrain_profiles::run(repeats, terrain)
}

pub fn run_build_destroy(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    build_destroy::run(repeats, terrain)
}

pub fn run_streaming(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    streaming::run(repeats, terrain)
}

pub fn run_rendering(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    rendering::run(repeats, terrain)
}

pub fn run_stability() -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    stability::run(terrain)
}

pub fn run_gpu(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    gpu::run(repeats, terrain)
}

/// Mede spawn, navegação, movimento, geometria, upload e renderização de zumbis.
pub fn run_zombies(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    zombies::run(repeats, terrain)
}

/// Compara solvers de colisão, pressão local e resposta a paredes.
pub fn run_zombie_crowd(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    zombies::run_crowd_comparison(repeats, terrain)
}

/// Compara cinco tamanhos de célula na grade espacial dos zumbis.
pub fn run_zombie_grid(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    zombies::run_grid_comparison(repeats, terrain)
}

pub fn run_memory(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    memory::run(repeats, terrain)
}

pub fn run_memory_worker(args: &[String]) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    memory::run_worker(args, terrain)
}

pub fn run_all(repeats: usize) -> Result<(), String> {
    let terrain = BenchmarkTerrain::from_env()?;
    run_with_terrain(repeats, terrain)?;
    updates::run_partial_update(repeats, terrain)?;
    updates::run_boundary_update(repeats, terrain)?;
    multi_update::run(repeats, terrain)?;
    parallel::run(repeats, terrain)?;
    parallel_world::run(repeats, terrain)?;
    terrain_profiles::run(repeats, terrain)?;
    build_destroy::run(repeats, terrain)?;
    streaming::run(repeats, terrain)?;
    stability::run(terrain)?;
    memory::run(repeats, terrain)?;
    gpu::run(repeats, terrain)?;
    rendering::run(repeats, terrain)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn benchmark_world_has_identical_physical_dimensions_for_8_16_and_32_chunks() {
        let terrain = BenchmarkTerrain::new(TerrainMode::Heightmap, 2026, Some(64));
        let mut total_voxels = None;

        for chunk_size in [8, 16, 32] {
            let config = terrain
                .apply_config(WorldConfig {
                    chunk_size,
                    layer_height: 4,
                    chunk_radius: 1,
                })
                .unwrap();
            let shape = terrain.world_shape(config).unwrap();
            let world = terrain.generate_world(config).unwrap();

            assert_eq!(
                (shape.width_blocks, shape.depth_blocks, shape.height_blocks),
                (128, 128, 64)
            );
            assert_eq!(shape.total_voxels(), 128 * 128 * 64);
            assert_eq!(
                shape.total_chunks() as u64 * (chunk_size as u64).pow(3),
                shape.total_voxels()
            );
            assert_eq!(world.chunk_count(), shape.total_chunks());
            assert_eq!(shape.min_chunk_x * chunk_size, -64);
            assert_eq!(shape.min_chunk_z * chunk_size, -64);

            if let Some(expected) = total_voxels {
                assert_eq!(shape.total_voxels(), expected);
            } else {
                total_voxels = Some(shape.total_voxels());
            }
        }
    }

    #[test]
    fn procedural_benchmark_overrides_height_for_every_configuration() {
        let terrain = BenchmarkTerrain::new(TerrainMode::Heightmap, 2026, Some(64));
        let config = terrain
            .apply_config(WorldConfig {
                chunk_size: 16,
                layer_height: 4,
                chunk_radius: 4,
            })
            .unwrap();

        assert_eq!(config.layer_height, 64);
        assert_eq!(config.vertical_chunk_count(), 4);
    }

    #[test]
    fn update_target_is_solid_and_has_six_loaded_neighbors_on_procedural_terrain() {
        let terrain = BenchmarkTerrain::new(TerrainMode::Heightmap, 2026, Some(64));
        let base_config = WorldConfig {
            chunk_size: 16,
            layer_height: 36,
            chunk_radius: 4,
        };
        let config = terrain.apply_config(base_config).unwrap();
        let world = terrain.generate_world(base_config).unwrap();

        for boundary_x in [false, true] {
            let (center, position) = find_update_target(&world, config, boundary_x).unwrap();
            assert_eq!(world.get_block(position), BlockId::Ground);
            for neighbor in update_neighbor_chunks(center) {
                assert!(world.get_chunk(neighbor).is_some());
            }
        }
    }
}
