use super::CHUNK_SIZE;

/// Coordenada inteira de um chunk no espaço do mundo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ChunkCoord {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl ChunkCoord {
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    pub fn origin(self) -> BlockPos {
        BlockPos::new(
            self.x * CHUNK_SIZE,
            self.y * CHUNK_SIZE,
            self.z * CHUNK_SIZE,
        )
    }
}

/// Coordenada inteira de um bloco no espaço global do mundo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct BlockPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl BlockPos {
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    /// Calcula o chunk usando divisão euclidiana, inclusive para posições negativas.
    #[inline]
    pub fn chunk_coord(self) -> ChunkCoord {
        ChunkCoord::new(
            self.x.div_euclid(CHUNK_SIZE),
            self.y.div_euclid(CHUNK_SIZE),
            self.z.div_euclid(CHUNK_SIZE),
        )
    }

    /// Retorna coordenadas locais no intervalo 0..CHUNK_SIZE.
    #[inline]
    pub fn local_coords(self) -> [usize; 3] {
        [
            self.x.rem_euclid(CHUNK_SIZE) as usize,
            self.y.rem_euclid(CHUNK_SIZE) as usize,
            self.z.rem_euclid(CHUNK_SIZE) as usize,
        ]
    }

    #[inline]
    pub const fn offset(self, dx: i32, dy: i32, dz: i32) -> Self {
        Self::new(self.x + dx, self.y + dy, self.z + dz)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positive_positions_map_to_expected_chunk_and_local_cell() {
        let position = BlockPos::new(17, 32, 47);

        assert_eq!(position.chunk_coord(), ChunkCoord::new(1, 2, 2));
        assert_eq!(position.local_coords(), [1, 0, 15]);
    }

    #[test]
    fn negative_positions_use_euclidean_division() {
        let position = BlockPos::new(-1, -16, -17);

        assert_eq!(position.chunk_coord(), ChunkCoord::new(-1, -1, -2));
        assert_eq!(position.local_coords(), [15, 0, 15]);
    }

    #[test]
    fn exact_negative_chunk_boundary_is_stable() {
        let position = BlockPos::new(-16, -32, -48);

        assert_eq!(position.chunk_coord(), ChunkCoord::new(-1, -2, -3));
        assert_eq!(position.local_coords(), [0, 0, 0]);
    }
}
