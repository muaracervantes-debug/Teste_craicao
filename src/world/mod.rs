mod block;
mod chunk;
mod coordinates;
mod generator;
mod persistence;
mod streamer;

pub use block::BlockId;
pub use chunk::{CHUNK_SIZE, CHUNK_SIZE_USIZE, CHUNK_VOLUME, Chunk};
pub use coordinates::{BlockPos, ChunkCoord};
pub use generator::{
    TerrainMode, generate_chunk, generate_flat_world, generate_world, generate_world_around,
    generate_world_with_mode,
};
pub use persistence::{
    ChunkStore, WorldSettingsSnapshot, load_world_settings, save_world_settings,
};
pub use streamer::{ChunkWorkerPool, GeneratedChunk};

use std::collections::HashMap;

pub const MIN_CHUNK_SIZE: i32 = 4;
pub const MAX_CHUNK_SIZE: i32 = 64;
pub const MAX_CHUNK_RADIUS: i32 = 32;
pub const MAX_LAYER_HEIGHT: i32 = 512;
const MAX_ALLOCATED_BLOCKS: u64 = 64_000_000;
const MAX_WORLD_CHUNKS: u64 = 16_384;
const MAX_ESTIMATED_MESH_BYTES: u64 = 256 * 1024 * 1024;

/// Parâmetros usados para gerar o terreno de teste.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldConfig {
    pub chunk_size: i32,
    pub layer_height: i32,
    pub chunk_radius: i32,
}

impl Default for WorldConfig {
    fn default() -> Self {
        Self {
            chunk_size: CHUNK_SIZE,
            layer_height: 1,
            chunk_radius: 4,
        }
    }
}

impl WorldConfig {
    pub fn horizontal_chunk_count(self) -> u64 {
        let side = (self.chunk_radius.max(0) as u64)
            .saturating_mul(2)
            .saturating_add(1);
        side.saturating_mul(side)
    }

    pub fn vertical_chunk_count(self) -> u64 {
        let size = self.chunk_size.max(1) as u64;
        let height = self.layer_height.max(1) as u64;
        height.div_ceil(size)
    }

    pub fn total_chunk_count(self) -> u64 {
        self.horizontal_chunk_count()
            .saturating_mul(self.vertical_chunk_count())
    }

    pub fn solid_block_count(self) -> u64 {
        let side_blocks = (self.chunk_radius.max(0) as u64)
            .saturating_mul(2)
            .saturating_add(1)
            .saturating_mul(self.chunk_size.max(1) as u64);
        side_blocks
            .saturating_mul(side_blocks)
            .saturating_mul(self.layer_height.max(1) as u64)
    }

    pub fn allocated_block_count(self) -> u64 {
        let size = self.chunk_size.max(1) as u64;
        self.total_chunk_count()
            .saturating_mul(size)
            .saturating_mul(size)
            .saturating_mul(size)
    }

    pub fn validate(self) -> Result<(), String> {
        if !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&self.chunk_size) {
            return Err(format!(
                "CHUNK SIZE DEVE ESTAR ENTRE {MIN_CHUNK_SIZE} E {MAX_CHUNK_SIZE}."
            ));
        }
        if !(1..=MAX_LAYER_HEIGHT).contains(&self.layer_height) {
            return Err(format!(
                "LAYER HEIGHT DEVE ESTAR ENTRE 1 E {MAX_LAYER_HEIGHT}."
            ));
        }
        if !(0..=MAX_CHUNK_RADIUS).contains(&self.chunk_radius) {
            return Err(format!(
                "CHUNK RADIUS DEVE ESTAR ENTRE 0 E {MAX_CHUNK_RADIUS}."
            ));
        }

        let chunks = self.total_chunk_count();
        if chunks > MAX_WORLD_CHUNKS {
            return Err(format!(
                "MUITOS CHUNKS: {chunks} (LIMITE {MAX_WORLD_CHUNKS})."
            ));
        }

        let allocated = self.allocated_block_count();
        if allocated > MAX_ALLOCATED_BLOCKS {
            return Err(format!(
                "CONFIGURACAO MUITO GRANDE: {} MIB DE BLOCOS ALOCADOS (LIMITE 61 MIB).",
                allocated / (1024 * 1024)
            ));
        }

        let mesh_bytes = self.estimated_mesh_bytes();
        if mesh_bytes > MAX_ESTIMATED_MESH_BYTES {
            return Err(format!(
                "MALHA ESTIMADA EM {} MIB. LIMITE 256 MIB.",
                mesh_bytes / (1024 * 1024)
            ));
        }

        Ok(())
    }

    pub fn estimated_storage_bytes(self) -> u64 {
        self.allocated_block_count()
    }

    /// Estimativa da malha final para a superfície de um terreno retangular sólido.
    pub fn estimated_mesh_bytes(self) -> u64 {
        let side_blocks = ((self.chunk_radius.max(0) as u64) * 2 + 1)
            .saturating_mul(self.chunk_size.max(1) as u64);
        let height = self.layer_height.max(1) as u64;
        let top_and_bottom = side_blocks.saturating_mul(side_blocks).saturating_mul(2);
        let outer_walls = side_blocks.saturating_mul(height).saturating_mul(4);
        top_and_bottom
            .saturating_add(outer_walls)
            .saturating_mul(120)
    }
}

/// Dados do mundo carregado. A renderização não faz parte desta estrutura.
#[derive(Debug)]
pub struct World {
    chunks: HashMap<ChunkCoord, Chunk>,
    chunk_size: i32,
    layer_height: i32,
}

impl Default for World {
    fn default() -> Self {
        Self::empty(WorldConfig::default())
    }
}

impl World {
    pub fn empty(config: WorldConfig) -> Self {
        Self {
            chunks: HashMap::new(),
            chunk_size: config.chunk_size,
            layer_height: config.layer_height,
        }
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self::with_config(capacity, WorldConfig::default())
    }

    pub fn with_config(capacity: usize, config: WorldConfig) -> Self {
        Self {
            chunks: HashMap::with_capacity(capacity),
            chunk_size: config.chunk_size,
            layer_height: config.layer_height,
        }
    }

    pub fn insert_chunk(&mut self, chunk: Chunk) -> Option<Chunk> {
        self.chunks.insert(chunk.coord(), chunk)
    }

    pub fn get_chunk(&self, coord: ChunkCoord) -> Option<&Chunk> {
        self.chunks.get(&coord)
    }

    pub fn remove_chunk(&mut self, coord: ChunkCoord) -> Option<Chunk> {
        self.chunks.remove(&coord)
    }

    pub fn get_block(&self, position: BlockPos) -> BlockId {
        let coord = position.chunk_coord_with_size(self.chunk_size);
        let [x, y, z] = position.local_coords_with_size(self.chunk_size);

        self.chunks
            .get(&coord)
            .map_or(BlockId::Air, |chunk| chunk.get_local(x, y, z))
    }

    /// Altera um bloco em um chunk carregado. Retorna false quando o chunk não existe.
    pub fn set_block(&mut self, position: BlockPos, block: BlockId) -> bool {
        let coord = position.chunk_coord_with_size(self.chunk_size);
        let [x, y, z] = position.local_coords_with_size(self.chunk_size);

        self.chunks
            .get_mut(&coord)
            .is_some_and(|chunk| chunk.set_local(x, y, z, block))
    }

    pub fn chunks(&self) -> impl Iterator<Item = &Chunk> {
        self.chunks.values()
    }

    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    pub const fn chunk_size(&self) -> i32 {
        self.chunk_size
    }

    pub const fn layer_height(&self) -> i32 {
        self.layer_height
    }

    /// Soma o armazenamento dos blocos; não inclui HashMap, alocadores ou metadados.
    pub fn memory_bytes(&self) -> usize {
        self.chunks.values().map(Chunk::memory_bytes).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configuration_calculates_chunk_and_block_counts() {
        let config = WorldConfig {
            chunk_size: 16,
            layer_height: 20,
            chunk_radius: 1,
        };

        assert_eq!(config.horizontal_chunk_count(), 9);
        assert_eq!(config.vertical_chunk_count(), 2);
        assert_eq!(config.total_chunk_count(), 18);
        assert_eq!(config.solid_block_count(), 9 * 16 * 16 * 20);
        assert!(config.validate().is_ok());
    }

    #[test]
    fn configuration_rejects_excessive_memory_requirements() {
        let config = WorldConfig {
            chunk_size: 64,
            layer_height: 512,
            chunk_radius: 32,
        };

        assert!(config.validate().is_err());
    }

    #[test]
    fn set_block_updates_loaded_chunks_and_rejects_missing_chunks() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 2,
            chunk_radius: 0,
        };
        let mut world = generate_world(config);
        let loaded_position = BlockPos::new(3, 0, 4);
        let missing_position = BlockPos::new(8, 0, 4);

        assert_eq!(world.get_block(loaded_position), BlockId::Ground);
        assert!(world.set_block(loaded_position, BlockId::Air));
        assert_eq!(world.get_block(loaded_position), BlockId::Air);
        assert!(!world.set_block(missing_position, BlockId::Ground));
        assert_eq!(world.get_block(missing_position), BlockId::Air);
    }
}
