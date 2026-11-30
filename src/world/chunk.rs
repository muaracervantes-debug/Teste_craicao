use super::{BlockId, BlockPos, ChunkCoord};

/// Comprimento de cada eixo de um chunk. Mantido centralizado para permitir ajustes.
pub const CHUNK_SIZE: i32 = 16;
pub const CHUNK_SIZE_USIZE: usize = CHUNK_SIZE as usize;
pub const CHUNK_VOLUME: usize = CHUNK_SIZE_USIZE * CHUNK_SIZE_USIZE * CHUNK_SIZE_USIZE;

/// Dados de um chunk em armazenamento contíguo.
/// A ordem de indexação é X + SIZE * (Z + SIZE * Y).
#[derive(Debug)]
pub struct Chunk {
    coord: ChunkCoord,
    blocks: Box<[BlockId]>,
}

impl Chunk {
    pub fn new(coord: ChunkCoord) -> Self {
        Self {
            coord,
            blocks: vec![BlockId::Air; CHUNK_VOLUME].into_boxed_slice(),
        }
    }

    #[inline]
    pub const fn coord(&self) -> ChunkCoord {
        self.coord
    }

    #[inline]
    pub fn get_local(&self, x: usize, y: usize, z: usize) -> BlockId {
        if x >= CHUNK_SIZE_USIZE || y >= CHUNK_SIZE_USIZE || z >= CHUNK_SIZE_USIZE {
            return BlockId::Air;
        }

        self.blocks[Self::index(x, y, z)]
    }

    #[inline]
    pub fn set_local(&mut self, x: usize, y: usize, z: usize, block: BlockId) -> bool {
        if x >= CHUNK_SIZE_USIZE || y >= CHUNK_SIZE_USIZE || z >= CHUNK_SIZE_USIZE {
            return false;
        }

        let index = Self::index(x, y, z);
        self.blocks[index] = block;
        true
    }

    #[inline]
    pub const fn index(x: usize, y: usize, z: usize) -> usize {
        x + CHUNK_SIZE_USIZE * (z + CHUNK_SIZE_USIZE * y)
    }

    pub fn fill_horizontal_layer(&mut self, local_y: usize, block: BlockId) {
        if local_y >= CHUNK_SIZE_USIZE {
            return;
        }

        for z in 0..CHUNK_SIZE_USIZE {
            for x in 0..CHUNK_SIZE_USIZE {
                self.set_local(x, local_y, z, block);
            }
        }
    }

    /// Memória ocupada pelo armazenamento contíguo dos blocos, em bytes.\n    pub fn memory_bytes(&self) -> usize {\n        self.blocks.len() * std::mem::size_of::<BlockId>()\n    }\n\n    pub fn block_world_position(&self, x: usize, y: usize, z: usize) -> BlockPos {
        let origin = self.coord.origin();
        BlockPos::new(
            origin.x + x as i32,
            origin.y + y as i32,
            origin.z + z as i32,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_storage_uses_expected_index_order() {
        assert_eq!(Chunk::index(1, 0, 0), 1);
        assert_eq!(Chunk::index(0, 0, 1), CHUNK_SIZE_USIZE);
        assert_eq!(Chunk::index(0, 1, 0), CHUNK_SIZE_USIZE * CHUNK_SIZE_USIZE);
    }

    #[test]
    fn out_of_bounds_access_is_safe() {
        let mut chunk = Chunk::new(ChunkCoord::new(0, 0, 0));

        assert_eq!(chunk.get_local(CHUNK_SIZE_USIZE, 0, 0), BlockId::Air);
        assert!(!chunk.set_local(CHUNK_SIZE_USIZE, 0, 0, BlockId::Ground));
    }
}
