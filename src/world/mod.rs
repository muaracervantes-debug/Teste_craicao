mod block;
mod chunk;
mod coordinates;
mod generator;

pub use block::BlockId;
pub use chunk::{CHUNK_SIZE, CHUNK_SIZE_USIZE, CHUNK_VOLUME, Chunk};
pub use coordinates::{BlockPos, ChunkCoord};
pub use generator::generate_flat_world;

use std::collections::HashMap;

/// Dados do mundo carregado. A renderização não faz parte desta estrutura.
#[derive(Debug, Default)]
pub struct World {
    chunks: HashMap<ChunkCoord, Chunk>,
}

impl World {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            chunks: HashMap::with_capacity(capacity),
        }
    }

    pub fn insert_chunk(&mut self, chunk: Chunk) -> Option<Chunk> {
        self.chunks.insert(chunk.coord(), chunk)
    }

    pub fn get_chunk(&self, coord: ChunkCoord) -> Option<&Chunk> {
        self.chunks.get(&coord)
    }

    pub fn get_block(&self, position: BlockPos) -> BlockId {
        let coord = position.chunk_coord();
        let [x, y, z] = position.local_coords();

        self.chunks
            .get(&coord)
            .map_or(BlockId::Air, |chunk| chunk.get_local(x, y, z))
    }

    pub fn chunks(&self) -> impl Iterator<Item = &Chunk> {
        self.chunks.values()
    }

    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    /// Soma o armazenamento dos blocos; não inclui HashMap, alocadores ou metadados.
    pub fn memory_bytes(&self) -> usize {
        self.chunks.values().map(Chunk::memory_bytes).sum()
    }
}
