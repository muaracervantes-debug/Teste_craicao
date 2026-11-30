use crate::world::{BlockPos, Chunk, World};

use super::Vertex;

#[derive(Clone, Copy)]
struct Face {
    normal: BlockPos,
    color: [f32; 3],
}

const FACES: [Face; 6] = [
    Face {
        normal: BlockPos::new(0, 1, 0),
        color: [0.36, 0.53, 0.25],
    },
    Face {
        normal: BlockPos::new(0, -1, 0),
        color: [0.16, 0.23, 0.13],
    },
    Face {
        normal: BlockPos::new(1, 0, 0),
        color: [0.25, 0.39, 0.19],
    },
    Face {
        normal: BlockPos::new(-1, 0, 0),
        color: [0.29, 0.44, 0.22],
    },
    Face {
        normal: BlockPos::new(0, 0, 1),
        color: [0.23, 0.36, 0.18],
    },
    Face {
        normal: BlockPos::new(0, 0, -1),
        color: [0.31, 0.46, 0.23],
    },
];

/// Geometria combinada de um chunk. Cada face visível usa quatro vértices e seis índices.
#[derive(Debug, Default)]
pub struct ChunkMesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl ChunkMesh {
    pub fn build(chunk: &Chunk, world: &World) -> Self {
        let mut mesh = Self::default();
        let size = crate::world::CHUNK_SIZE_USIZE;

        for y in 0..size {
            for z in 0..size {
                for x in 0..size {
                    if !chunk.get_local(x, y, z).is_solid() {
                        continue;
                    }

                    let block_pos = chunk.block_world_position(x, y, z);

                    for (face_index, face) in FACES.iter().enumerate() {
                        let neighbor = block_pos.offset(
                            face.normal.x,
                            face.normal.y,
                            face.normal.z,
                        );

                        // Consulta o mundo, não apenas o chunk atual: isso remove
                        // corretamente as faces internas entre chunks vizinhos.
                        if world.get_block(neighbor).is_solid() {
                            continue;
                        }

                        mesh.push_face(face_corners(block_pos, face_index), face.color);
                    }
                }
            }
        }

        mesh
    }

    fn push_face(&mut self, corners: [[f32; 3]; 4], color: [f32; 3]) {
        let first_vertex = self.vertices.len() as u32;

        for position in corners {
            self.vertices.push(Vertex::new(position, color));
        }

        self.indices.extend_from_slice(&[
            first_vertex,
            first_vertex + 1,
            first_vertex + 2,
            first_vertex,
            first_vertex + 2,
            first_vertex + 3,
        ]);
    }

    #[inline]
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }
}

/// Retorna os quatro cantos em ordem anti-horária quando vistos pelo lado externo.
fn face_corners(position: BlockPos, face_index: usize) -> [[f32; 3]; 4] {
    let x = position.x as f32;
    let y = position.y as f32;
    let z = position.z as f32;
    let x1 = x + 1.0;
    let y1 = y + 1.0;
    let z1 = z + 1.0;

    match face_index {
        // Topo (+Y)
        0 => [[x, y1, z], [x, y1, z1], [x1, y1, z1], [x1, y1, z]],
        // Base (-Y)
        1 => [[x, y, z], [x1, y, z], [x1, y, z1], [x, y, z1]],
        // Leste (+X)
        2 => [[x1, y, z], [x1, y1, z], [x1, y1, z1], [x1, y, z1]],
        // Oeste (-X)
        3 => [[x, y, z], [x, y, z1], [x, y1, z1], [x, y1, z]],
        // Sul (+Z)
        4 => [[x, y, z1], [x1, y, z1], [x1, y1, z1], [x, y1, z1]],
        // Norte (-Z)
        5 => [[x, y, z], [x, y1, z], [x1, y1, z], [x1, y, z]],
        _ => unreachable!("Índice de face inválido."),
    }
}

#[cfg(test)]
mod tests {
    use crate::world::{BlockId, ChunkCoord};

    use super::*;

    #[test]
    fn isolated_block_produces_six_faces() {
        let mut world = World::with_capacity(1);
        let mut chunk = Chunk::new(ChunkCoord::new(0, 0, 0));
        chunk.set_local(2, 0, 3, BlockId::Ground);
        world.insert_chunk(chunk);

        let chunk = world.get_chunk(ChunkCoord::new(0, 0, 0)).unwrap();
        let mesh = ChunkMesh::build(chunk, &world);

        assert_eq!(mesh.vertices.len(), 24);
        assert_eq!(mesh.indices.len(), 36);
        assert_eq!(mesh.triangle_count(), 12);
    }

    #[test]
    fn adjacent_blocks_do_not_generate_internal_faces() {
        let mut world = World::with_capacity(1);
        let mut chunk = Chunk::new(ChunkCoord::new(0, 0, 0));
        chunk.set_local(1, 0, 1, BlockId::Ground);
        chunk.set_local(2, 0, 1, BlockId::Ground);
        world.insert_chunk(chunk);

        let chunk = world.get_chunk(ChunkCoord::new(0, 0, 0)).unwrap();
        let mesh = ChunkMesh::build(chunk, &world);

        // Dois cubos isolados teriam 12 faces; a face de contato é removida em ambos.
        assert_eq!(mesh.vertices.len(), 40);
        assert_eq!(mesh.indices.len(), 60);
    }

    #[test]
    fn neighboring_chunks_hide_their_shared_faces() {
        let mut world = World::with_capacity(2);
        let mut left = Chunk::new(ChunkCoord::new(0, 0, 0));
        let mut right = Chunk::new(ChunkCoord::new(1, 0, 0));
        left.set_local(15, 0, 0, BlockId::Ground);
        right.set_local(0, 0, 0, BlockId::Ground);
        world.insert_chunk(left);
        world.insert_chunk(right);

        let left_mesh = ChunkMesh::build(
            world.get_chunk(ChunkCoord::new(0, 0, 0)).unwrap(),
            &world,
        );
        let right_mesh = ChunkMesh::build(
            world.get_chunk(ChunkCoord::new(1, 0, 0)).unwrap(),
            &world,
        );

        assert_eq!(left_mesh.vertices.len(), 20);
        assert_eq!(right_mesh.vertices.len(), 20);
    }
}
