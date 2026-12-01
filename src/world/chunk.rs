use super::{BlockId, BlockPos, ChunkCoord};

/// Tamanho padrão mantido para os testes e para a configuração inicial.
pub const CHUNK_SIZE: i32 = 16;
pub const CHUNK_SIZE_USIZE: usize = CHUNK_SIZE as usize;
pub const CHUNK_VOLUME: usize = CHUNK_SIZE_USIZE * CHUNK_SIZE_USIZE * CHUNK_SIZE_USIZE;

/// Dados de um chunk em armazenamento contíguo.
/// A ordem de indexação é X + SIZE * (Z + SIZE * Y).
#[derive(Debug)]
pub struct Chunk {
    coord: ChunkCoord,
    size: i32,
    blocks: Box<[BlockId]>,
}

impl Chunk {
    pub fn new(coord: ChunkCoord) -> Self {
        Self::new_with_size(coord, CHUNK_SIZE)
    }

    pub fn new_with_size(coord: ChunkCoord, size: i32) -> Self {
        assert!(size > 0, "O tamanho do chunk deve ser positivo.");
        let size_usize = size as usize;
        let volume = size_usize * size_usize * size_usize;

        Self {
            coord,
            size,
            blocks: vec![BlockId::Air; volume].into_boxed_slice(),
        }
    }

    #[inline]
    pub const fn coord(&self) -> ChunkCoord {
        self.coord
    }

    #[inline]
    pub const fn size(&self) -> i32 {
        self.size
    }

    #[inline]
    pub const fn size_usize(&self) -> usize {
        self.size as usize
    }

    #[inline]
    pub fn get_local(&self, x: usize, y: usize, z: usize) -> BlockId {
        let size = self.size_usize();
        if x >= size || y >= size || z >= size {
            return BlockId::Air;
        }

        self.blocks[Self::index_with_size(x, y, z, size)]
    }

    #[inline]
    pub fn set_local(&mut self, x: usize, y: usize, z: usize, block: BlockId) -> bool {
        let size = self.size_usize();
        if x >= size || y >= size || z >= size {
            return false;
        }

        let index = Self::index_with_size(x, y, z, size);
        self.blocks[index] = block;
        true
    }

    #[inline]
    pub const fn index(x: usize, y: usize, z: usize) -> usize {
        Self::index_with_size(x, y, z, CHUNK_SIZE_USIZE)
    }

    #[inline]
    pub const fn index_with_size(x: usize, y: usize, z: usize, size: usize) -> usize {
        x + size * (z + size * y)
    }

    pub fn fill_horizontal_layer(&mut self, local_y: usize, block: BlockId) {
        let size = self.size_usize();
        if local_y >= size {
            return;
        }

        for z in 0..size {
            for x in 0..size {
                self.set_local(x, local_y, z, block);
            }
        }
    }

    /// Memória ocupada pelo armazenamento contíguo dos blocos, em bytes.
    pub fn memory_bytes(&self) -> usize {
        self.blocks.len() * std::mem::size_of::<BlockId>()
    }

    /// Converte os identificadores compactos em bytes para persistência.
    pub fn block_bytes(&self) -> Vec<u8> {
        self.blocks.iter().map(|block| *block as u8).collect()
    }

    /// Reconstrói um chunk validando tamanho e todos os identificadores de bloco.
    pub fn from_block_bytes(
        coord: ChunkCoord,
        size: i32,
        bytes: &[u8],
    ) -> Result<Self, String> {
        if size <= 0 {
            return Err("Tamanho de chunk inválido no arquivo.".to_owned());
        }

        let size_usize = size as usize;
        let expected_len = size_usize
            .checked_mul(size_usize)
            .and_then(|volume| volume.checked_mul(size_usize))
            .ok_or_else(|| "Volume de chunk excede o limite numérico.".to_owned())?;

        if bytes.len() != expected_len {
            return Err(format!(
                "Volume de dados incompatível: esperado {expected_len}, recebido {}.",
                bytes.len()
            ));
        }

        let mut blocks = Vec::with_capacity(expected_len);
        for (index, &value) in bytes.iter().enumerate() {
            let block = BlockId::from_u8(value)
                .ok_or_else(|| format!("Identificador de bloco desconhecido: {value}."))?;
            blocks.push(block);
            debug_assert!(index < expected_len);
        }

        Ok(Self {
            coord,
            size,
            blocks: blocks.into_boxed_slice(),
        })
    }

    pub fn block_world_position(&self, x: usize, y: usize, z: usize) -> BlockPos {
        let origin = self.coord.origin_with_size(self.size);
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
    fn dynamically_sized_chunk_uses_its_own_bounds() {
        let mut chunk = Chunk::new_with_size(ChunkCoord::new(0, 0, 0), 8);
        assert!(chunk.set_local(7, 7, 7, BlockId::Ground));
        assert_eq!(chunk.get_local(7, 7, 7), BlockId::Ground);
        assert!(!chunk.set_local(8, 0, 0, BlockId::Ground));
        assert_eq!(chunk.memory_bytes(), 512);
    }

    #[test]
    fn out_of_bounds_access_is_safe() {
        let mut chunk = Chunk::new(ChunkCoord::new(0, 0, 0));

        assert_eq!(chunk.get_local(CHUNK_SIZE_USIZE, 0, 0), BlockId::Air);
        assert!(!chunk.set_local(CHUNK_SIZE_USIZE, 0, 0, BlockId::Ground));
    }
}
