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

/// Algoritmo usado para transformar os blocos de um chunk em geometria.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MeshingMode {
    /// Uma quad por face visível de bloco.
    #[default]
    FaceCulling,
    /// Une faces coplanares adjacentes em retângulos maiores.
    Greedy,
    /// Greedy Meshing com máscaras de ocupação e faces representadas por u64.
    BinaryGreedy,
    /// Variante em streaming do Binary Greedy Meshing, com duas fatias rolantes.
    StreamingBinaryGreedy,
}

impl MeshingMode {
    pub fn from_env() -> Self {
        match std::env::var("MESH_MODE") {
            Ok(value) if value.eq_ignore_ascii_case("greedy") => Self::Greedy,
            Ok(value)
                if value.eq_ignore_ascii_case("binary_greedy")
                    || value.eq_ignore_ascii_case("binary-greedy") =>
            {
                Self::BinaryGreedy
            }
            Ok(value)
                if value.eq_ignore_ascii_case("sbgm")
                    || value.eq_ignore_ascii_case("streaming_binary_greedy")
                    || value.eq_ignore_ascii_case("streaming-binary-greedy") =>
            {
                Self::StreamingBinaryGreedy
            }
            _ => Self::FaceCulling,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FaceCulling => "face_culling",
            Self::Greedy => "greedy",
            Self::BinaryGreedy => "binary_greedy",
            Self::StreamingBinaryGreedy => "sbgm",
        }
    }
}

/// Geometria combinada de um chunk. Cada quad usa quatro vértices e seis índices.
#[derive(Debug, Default)]
pub struct ChunkMesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl ChunkMesh {
    /// Mantém o algoritmo simples como padrão para servir de referência de comparação.
    pub fn build(chunk: &Chunk, world: &World) -> Self {
        Self::build_with_mode(chunk, world, MeshingMode::FaceCulling)
    }

    pub fn build_with_mode(chunk: &Chunk, world: &World, mode: MeshingMode) -> Self {
        match mode {
            MeshingMode::FaceCulling => Self::build_face_culling(chunk, world),
            MeshingMode::Greedy => Self::build_greedy(chunk, world),
            MeshingMode::BinaryGreedy => Self::build_binary_greedy(chunk, world),
            MeshingMode::StreamingBinaryGreedy => Self::build_streaming_binary_greedy(chunk, world),
        }
    }

    fn build_face_culling(chunk: &Chunk, world: &World) -> Self {
        let mut mesh = Self::default();
        let size = chunk.size_usize();

        for y in 0..size {
            for z in 0..size {
                for x in 0..size {
                    if !chunk.get_local(x, y, z).is_solid() {
                        continue;
                    }

                    let block_pos = chunk.block_world_position(x, y, z);

                    for (face_index, face) in FACES.iter().enumerate() {
                        let neighbor =
                            block_pos.offset(face.normal.x, face.normal.y, face.normal.z);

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

    fn build_greedy(chunk: &Chunk, world: &World) -> Self {
        let mut mesh = Self::default();
        let size = chunk.size_usize();
        let mut mask = vec![false; size * size];

        for (face_index, face) in FACES.iter().enumerate() {
            for slice in 0..size {
                mask.fill(false);

                // Cada máscara representa uma seção 2D de faces com a mesma orientação.
                for v in 0..size {
                    for u in 0..size {
                        let [x, y, z] = mask_local_coords(face_index, slice, u, v);
                        if !chunk.get_local(x, y, z).is_solid() {
                            continue;
                        }

                        let block_pos = chunk.block_world_position(x, y, z);
                        let neighbor =
                            block_pos.offset(face.normal.x, face.normal.y, face.normal.z);
                        mask[v * size + u] = !world.get_block(neighbor).is_solid();
                    }
                }

                // Une retângulos máximos sem atravessar células vazias ou chunks vizinhos.
                for v in 0..size {
                    let mut u = 0;
                    while u < size {
                        if !mask[v * size + u] {
                            u += 1;
                            continue;
                        }

                        let mut width = 1;
                        while u + width < size && mask[v * size + u + width] {
                            width += 1;
                        }

                        let mut height = 1;
                        'height: while v + height < size {
                            for offset in 0..width {
                                if !mask[(v + height) * size + u + offset] {
                                    break 'height;
                                }
                            }
                            height += 1;
                        }

                        for row in v..v + height {
                            for column in u..u + width {
                                mask[row * size + column] = false;
                            }
                        }

                        let [x, y, z] = mask_local_coords(face_index, slice, u, v);
                        let base = chunk.block_world_position(x, y, z);
                        let corners =
                            greedy_face_corners(base, face_index, width as i32, height as i32);
                        mesh.push_face(corners, face.color);
                        u += width;
                    }
                }
            }
        }

        mesh
    }

    /// Constrói a malha usando linhas de ocupação e visibilidade compactadas em u64.
    ///
    /// Cada bit representa um voxel na direção U. A visibilidade de uma face é
    /// calculada com AND/NOT entre a linha atual e a linha do voxel vizinho na
    /// direção normal. O greedy merge também trabalha por linhas de bits.
    ///
    /// O limite do formato é 64 voxels por eixo. Chunks maiores usam o Greedy
    /// convencional como fallback para preservar a compatibilidade da API.
    fn build_binary_greedy(chunk: &Chunk, world: &World) -> Self {
        let size = chunk.size_usize();
        if size > u64::BITS as usize {
            return Self::build_greedy(chunk, world);
        }

        let mut mesh = Self::default();

        // Cada par compartilha a mesma orientação do plano: +Y/-Y, +X/-X, +Z/-Z.
        for positive_face in [0usize, 2, 4] {
            let occupancy = build_binary_occupancy_rows(chunk, positive_face, size);
            let mut visible_rows = vec![0u64; size];

            for face_index in [positive_face, positive_face + 1] {
                let positive_direction = face_index == positive_face;

                for slice in 0..size {
                    for v in 0..size {
                        let row_index = slice * size + v;
                        let current = occupancy[row_index];

                        if current == 0 {
                            visible_rows[v] = 0;
                            continue;
                        }

                        let neighbor = if positive_direction {
                            if slice + 1 < size {
                                occupancy[(slice + 1) * size + v]
                            } else {
                                binary_external_neighbor_row(
                                    chunk, world, face_index, slice, v, size,
                                )
                            }
                        } else if slice > 0 {
                            occupancy[(slice - 1) * size + v]
                        } else {
                            binary_external_neighbor_row(chunk, world, face_index, slice, v, size)
                        };

                        visible_rows[v] = current & !neighbor;
                    }

                    merge_binary_face_rows(&mut mesh, chunk, face_index, slice, &mut visible_rows);
                }
            }
        }

        mesh
    }

    /// Variante SBGM adaptada ao armazenamento X-contíguo deste projeto.
    ///
    /// Percorre o chunk em fatias Z, mantendo somente duas fatias de visibilidade
    /// na memória. Faces normais a Z são mescladas na fatia atual; faces normais
    /// a X/Y mantêm comprimentos de execução por célula e são emitidas quando a
    /// próxima fatia mostra que a execução terminou.
    ///
    /// O estado temporário cresce como O(S²), em vez de manter máscaras para
    /// todo o volume. Chunks acima de 64 voxels por eixo usam Greedy convencional.
    fn build_streaming_binary_greedy(chunk: &Chunk, world: &World) -> Self {
        let size = chunk.size_usize();
        if size > u64::BITS as usize {
            return Self::build_greedy(chunk, world);
        }

        let mut mesh = Self::default();
        let mut current = StreamingFaceSlice::default();
        let mut next = StreamingFaceSlice::default();

        build_streaming_face_slice(chunk, world, 0, &mut current);
        if size > 1 {
            build_streaming_face_slice(chunk, world, 1, &mut next);
        }

        let mut x_neg_spans = vec![0u8; size * size];
        let mut x_pos_spans = vec![0u8; size * size];
        let mut y_neg_spans = vec![0u8; size * size];
        let mut y_pos_spans = vec![0u8; size * size];

        for slice in 0..size {
            // As faces normais a Z são independentes entre planos Z.
            let mut z_neg_rows = current.z_neg;
            merge_binary_face_rows(&mut mesh, chunk, 5, slice, &mut z_neg_rows[..size]);

            let mut z_pos_rows = current.z_pos;
            merge_binary_face_rows(&mut mesh, chunk, 4, slice, &mut z_pos_rows[..size]);

            // As faces normais a X/Y são prolongadas entre as duas fatias.
            stream_x_normal_faces(
                &mut mesh,
                chunk,
                3,
                slice,
                &current.x_neg,
                &next.x_neg,
                &mut x_neg_spans,
                size,
            );
            stream_x_normal_faces(
                &mut mesh,
                chunk,
                2,
                slice,
                &current.x_pos,
                &next.x_pos,
                &mut x_pos_spans,
                size,
            );
            stream_y_normal_faces(
                &mut mesh,
                chunk,
                1,
                slice,
                &current.y_neg,
                &next.y_neg,
                &mut y_neg_spans,
                size,
            );
            stream_y_normal_faces(
                &mut mesh,
                chunk,
                0,
                slice,
                &current.y_pos,
                &next.y_pos,
                &mut y_pos_spans,
                size,
            );

            std::mem::swap(&mut current, &mut next);
            next.clear();
            if slice + 2 < size {
                build_streaming_face_slice(chunk, world, slice + 2, &mut next);
            }
        }

        debug_assert!(x_neg_spans.iter().all(|&span| span == 0));
        debug_assert!(x_pos_spans.iter().all(|&span| span == 0));
        debug_assert!(y_neg_spans.iter().all(|&span| span == 0));
        debug_assert!(y_pos_spans.iter().all(|&span| span == 0));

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
    pub fn quad_count(&self) -> usize {
        self.indices.len() / 6
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub fn geometry_bytes(&self) -> usize {
        self.vertices.len() * std::mem::size_of::<Vertex>()
            + self.indices.len() * std::mem::size_of::<u32>()
    }
}

/// Duas fatias consecutivas de máscaras de visibilidade usadas pelo SBGM.
/// Cada bit representa uma célula na dimensão perpendicular à linha.
#[derive(Clone, Copy)]
struct StreamingFaceSlice {
    // Faces X: uma linha por X, bits ao longo de Y.
    x_neg: [u64; 64],
    x_pos: [u64; 64],
    // Faces Y: uma linha por Y, bits ao longo de X.
    y_neg: [u64; 64],
    y_pos: [u64; 64],
    // Faces Z: uma linha por Y, bits ao longo de X.
    z_neg: [u64; 64],
    z_pos: [u64; 64],
}

impl Default for StreamingFaceSlice {
    fn default() -> Self {
        Self {
            x_neg: [0; 64],
            x_pos: [0; 64],
            y_neg: [0; 64],
            y_pos: [0; 64],
            z_neg: [0; 64],
            z_pos: [0; 64],
        }
    }
}

impl StreamingFaceSlice {
    #[inline]
    fn clear(&mut self) {
        self.x_neg.fill(0);
        self.x_pos.fill(0);
        self.y_neg.fill(0);
        self.y_pos.fill(0);
        self.z_neg.fill(0);
        self.z_pos.fill(0);
    }
}

fn build_streaming_face_slice(
    chunk: &Chunk,
    world: &World,
    z: usize,
    output: &mut StreamingFaceSlice,
) {
    output.clear();
    let size = chunk.size_usize();

    // X é a dimensão contígua no armazenamento do Chunk; por isso ela é
    // percorrida no laço interno para manter leituras sequenciais de memória.
    for y in 0..size {
        for x in 0..size {
            if !chunk.get_local(x, y, z).is_solid() {
                continue;
            }

            if !sbgm_neighbor_is_solid(chunk, world, x, y, z, -1, 0, 0) {
                output.x_neg[x] |= 1u64 << y;
            }
            if !sbgm_neighbor_is_solid(chunk, world, x, y, z, 1, 0, 0) {
                output.x_pos[x] |= 1u64 << y;
            }
            if !sbgm_neighbor_is_solid(chunk, world, x, y, z, 0, -1, 0) {
                output.y_neg[y] |= 1u64 << x;
            }
            if !sbgm_neighbor_is_solid(chunk, world, x, y, z, 0, 1, 0) {
                output.y_pos[y] |= 1u64 << x;
            }
            if !sbgm_neighbor_is_solid(chunk, world, x, y, z, 0, 0, -1) {
                output.z_neg[y] |= 1u64 << x;
            }
            if !sbgm_neighbor_is_solid(chunk, world, x, y, z, 0, 0, 1) {
                output.z_pos[y] |= 1u64 << x;
            }
        }
    }
}

#[inline]
fn sbgm_neighbor_is_solid(
    chunk: &Chunk,
    world: &World,
    x: usize,
    y: usize,
    z: usize,
    dx: i32,
    dy: i32,
    dz: i32,
) -> bool {
    let size = chunk.size_usize() as i32;
    let nx = x as i32 + dx;
    let ny = y as i32 + dy;
    let nz = z as i32 + dz;

    if (0..size).contains(&nx) && (0..size).contains(&ny) && (0..size).contains(&nz) {
        return chunk
            .get_local(nx as usize, ny as usize, nz as usize)
            .is_solid();
    }

    let position = chunk.block_world_position(x, y, z);
    world.get_block(position.offset(dx, dy, dz)).is_solid()
}

/// Mescla faces X em retângulos que se estendem ao longo de Z.
fn stream_x_normal_faces(
    mesh: &mut ChunkMesh,
    chunk: &Chunk,
    face_index: usize,
    z: usize,
    current_rows: &[u64; 64],
    next_rows: &[u64; 64],
    spans: &mut [u8],
    size: usize,
) {
    let mut ended = [0u8; 64];

    for x in 0..size {
        ended.fill(0);
        let offset = x * size;

        for y in 0..size {
            let bit = 1u64 << y;
            let span = &mut spans[offset + y];

            if current_rows[x] & bit != 0 {
                *span += 1;
                if next_rows[x] & bit == 0 {
                    ended[y] = std::mem::take(span);
                }
            } else {
                debug_assert_eq!(*span, 0);
            }
        }

        let mut y = 0;
        while y < size {
            let span = ended[y] as usize;
            if span == 0 {
                y += 1;
                continue;
            }

            let start_y = y;
            while y < size && ended[y] as usize == span {
                y += 1;
            }

            let start_z = z + 1 - span;
            let base = chunk.block_world_position(x, start_y, start_z);
            let corners = greedy_face_corners(base, face_index, span as i32, (y - start_y) as i32);
            mesh.push_face(corners, FACES[face_index].color);
        }
    }
}

/// Mescla faces Y em retângulos que se estendem ao longo de Z.
fn stream_y_normal_faces(
    mesh: &mut ChunkMesh,
    chunk: &Chunk,
    face_index: usize,
    z: usize,
    current_rows: &[u64; 64],
    next_rows: &[u64; 64],
    spans: &mut [u8],
    size: usize,
) {
    let mut ended = [0u8; 64];

    for y in 0..size {
        ended.fill(0);
        let offset = y * size;

        for x in 0..size {
            let bit = 1u64 << x;
            let span = &mut spans[offset + x];

            if current_rows[y] & bit != 0 {
                *span += 1;
                if next_rows[y] & bit == 0 {
                    ended[x] = std::mem::take(span);
                }
            } else {
                debug_assert_eq!(*span, 0);
            }
        }

        let mut x = 0;
        while x < size {
            let span = ended[x] as usize;
            if span == 0 {
                x += 1;
                continue;
            }

            let start_x = x;
            while x < size && ended[x] as usize == span {
                x += 1;
            }

            let start_z = z + 1 - span;
            let base = chunk.block_world_position(start_x, y, start_z);
            let corners = greedy_face_corners(base, face_index, (x - start_x) as i32, span as i32);
            mesh.push_face(corners, FACES[face_index].color);
        }
    }
}

/// Empacota a ocupação de cada linha U em um u64 por par (slice, V).
fn build_binary_occupancy_rows(chunk: &Chunk, face_index: usize, size: usize) -> Vec<u64> {
    let mut rows = vec![0u64; size * size];

    for slice in 0..size {
        for v in 0..size {
            let mut bits = 0u64;
            for u in 0..size {
                let [x, y, z] = mask_local_coords(face_index, slice, u, v);
                if chunk.get_local(x, y, z).is_solid() {
                    bits |= 1u64 << u;
                }
            }
            rows[slice * size + v] = bits;
        }
    }

    rows
}

/// Consulta somente a camada externa do chunk, necessária nas seis fronteiras.
fn binary_external_neighbor_row(
    chunk: &Chunk,
    world: &World,
    face_index: usize,
    slice: usize,
    v: usize,
    size: usize,
) -> u64 {
    let normal = FACES[face_index].normal;
    let mut bits = 0u64;

    for u in 0..size {
        let [x, y, z] = mask_local_coords(face_index, slice, u, v);
        let position = chunk.block_world_position(x, y, z);
        let neighbor = position.offset(normal.x, normal.y, normal.z);
        if world.get_block(neighbor).is_solid() {
            bits |= 1u64 << u;
        }
    }

    bits
}

/// Extrai retângulos da máscara binária sem testar cada célula individualmente.
fn merge_binary_face_rows(
    mesh: &mut ChunkMesh,
    chunk: &Chunk,
    face_index: usize,
    slice: usize,
    rows: &mut [u64],
) {
    let size = chunk.size_usize();
    debug_assert!(size <= u64::BITS as usize);
    let color = FACES[face_index].color;

    for v in 0..size {
        while rows[v] != 0 {
            let u = rows[v].trailing_zeros() as usize;
            let shifted = rows[v] >> u;
            let remaining_width = size - u;
            let width = ((!shifted).trailing_zeros() as usize).min(remaining_width);

            debug_assert!(width > 0);
            let unshifted_run = if width == u64::BITS as usize {
                u64::MAX
            } else {
                (1u64 << width) - 1
            };
            let run_mask = unshifted_run << u;

            let mut height = 1usize;
            while v + height < size && (rows[v + height] & run_mask) == run_mask {
                height += 1;
            }

            for row in &mut rows[v..v + height] {
                *row &= !run_mask;
            }

            let [x, y, z] = mask_local_coords(face_index, slice, u, v);
            let base = chunk.block_world_position(x, y, z);
            let corners = greedy_face_corners(base, face_index, width as i32, height as i32);
            mesh.push_face(corners, color);
        }
    }
}

fn mask_local_coords(face_index: usize, slice: usize, u: usize, v: usize) -> [usize; 3] {
    match face_index {
        0 | 1 => [u, slice, v], // Y faces: X/Z plane
        2 | 3 => [slice, v, u], // X faces: Z/Y plane
        4 | 5 => [u, v, slice], // Z faces: X/Y plane
        _ => unreachable!("Índice de face inválido."),
    }
}

fn greedy_face_corners(
    position: BlockPos,
    face_index: usize,
    width: i32,
    height: i32,
) -> [[f32; 3]; 4] {
    let x = position.x as f32;
    let y = position.y as f32;
    let z = position.z as f32;
    let w = width as f32;
    let h = height as f32;

    match face_index {
        // +Y, width em X e height em Z.
        0 => {
            let plane = y + 1.0;
            [
                [x, plane, z],
                [x, plane, z + h],
                [x + w, plane, z + h],
                [x + w, plane, z],
            ]
        }
        // -Y, width em X e height em Z.
        1 => [[x, y, z], [x + w, y, z], [x + w, y, z + h], [x, y, z + h]],
        // +X, width em Z e height em Y.
        2 => {
            let plane = x + 1.0;
            [
                [plane, y, z],
                [plane, y + h, z],
                [plane, y + h, z + w],
                [plane, y, z + w],
            ]
        }
        // -X, width em Z e height em Y.
        3 => [[x, y, z], [x, y, z + w], [x, y + h, z + w], [x, y + h, z]],
        // +Z, width em X e height em Y.
        4 => {
            let plane = z + 1.0;
            [
                [x, y, plane],
                [x + w, y, plane],
                [x + w, y + h, plane],
                [x, y + h, plane],
            ]
        }
        // -Z, width em X e height em Y.
        5 => [[x, y, z], [x, y + h, z], [x + w, y + h, z], [x + w, y, z]],
        _ => unreachable!("Índice de face inválido."),
    }
}

fn face_corners(position: BlockPos, face_index: usize) -> [[f32; 3]; 4] {
    greedy_face_corners(position, face_index, 1, 1)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use crate::world::{BlockId, BlockPos, ChunkCoord, WorldConfig, generate_world};

    use super::*;

    #[test]
    fn isolated_block_produces_six_faces_in_both_modes() {
        let mut world = World::with_capacity(1);
        let mut chunk = Chunk::new(ChunkCoord::new(0, 0, 0));
        chunk.set_local(2, 0, 3, BlockId::Ground);
        world.insert_chunk(chunk);

        let chunk = world.get_chunk(ChunkCoord::new(0, 0, 0)).unwrap();
        let simple = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::FaceCulling);
        let greedy = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::Greedy);

        assert_eq!(simple.quad_count(), 6);
        assert_eq!(greedy.quad_count(), 6);
        assert_eq!(simple.geometry_bytes(), greedy.geometry_bytes());
    }

    #[test]
    fn greedy_meshing_merges_a_flat_chunk_surface() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 1,
            chunk_radius: 0,
        };
        let world = generate_world(config);
        let chunk = world.get_chunk(ChunkCoord::new(0, 0, 0)).unwrap();

        let simple = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::FaceCulling);
        let greedy = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::Greedy);

        assert_eq!(simple.quad_count(), 160);
        assert_eq!(greedy.quad_count(), 6);
        assert_eq!(greedy.triangle_count(), 12);
    }

    #[test]
    fn greedy_meshing_respects_neighbors_across_chunk_boundaries() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 1,
            chunk_radius: 1,
        };
        let world = generate_world(config);
        let chunk = world.get_chunk(ChunkCoord::new(0, 0, 0)).unwrap();
        let mesh = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::Greedy);

        assert_eq!(mesh.quad_count(), 2);
    }

    #[test]
    fn greedy_meshing_does_not_merge_across_air_gaps() {
        let mut world = World::with_capacity(1);
        let mut chunk = Chunk::new(ChunkCoord::new(0, 0, 0));
        chunk.set_local(0, 0, 0, BlockId::Ground);
        chunk.set_local(2, 0, 0, BlockId::Ground);
        world.insert_chunk(chunk);
        let chunk = world.get_chunk(ChunkCoord::new(0, 0, 0)).unwrap();
        let mesh = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::Greedy);

        // Dois blocos separados geram 12 faces; nenhuma face é unida através do vazio.
        assert_eq!(mesh.quad_count(), 12);
    }

    #[test]
    fn binary_greedy_matches_greedy_for_a_flat_chunk() {
        let config = WorldConfig {
            chunk_size: 16,
            layer_height: 4,
            chunk_radius: 1,
        };
        let world = generate_world(config);
        let chunk = world.get_chunk(ChunkCoord::new(0, 0, 0)).unwrap();

        let greedy = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::Greedy);
        let binary = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::BinaryGreedy);

        assert_eq!(binary.indices, greedy.indices);
        assert_eq!(binary.quad_count(), greedy.quad_count());
        assert_eq!(binary.geometry_bytes(), greedy.geometry_bytes());
        for (left, right) in binary.vertices.iter().zip(&greedy.vertices) {
            assert_eq!(left.position, right.position);
            assert_eq!(left.color, right.color);
        }
    }

    #[test]
    fn binary_greedy_matches_greedy_for_irregular_voxels_and_chunk_boundaries() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 8,
            chunk_radius: 1,
        };
        let mut world = generate_world(config);

        // Padrão determinístico com vazios, blocos isolados e continuidade nas bordas.
        for y in 0_i32..8 {
            for z in -8_i32..16 {
                for x in -8_i32..16 {
                    let hash = (x.wrapping_mul(73)
                        ^ y.wrapping_mul(151)
                        ^ z.wrapping_mul(199)
                        ^ (x * z).wrapping_mul(17))
                    .unsigned_abs();
                    if hash % 5 == 0 || (x + z + y) % 11 == 0 {
                        let _ = world.set_block(crate::world::BlockPos::new(x, y, z), BlockId::Air);
                    }
                }
            }
        }

        let chunk = world.get_chunk(ChunkCoord::new(0, 0, 0)).unwrap();
        let greedy = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::Greedy);
        let binary = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::BinaryGreedy);

        assert_eq!(binary.indices, greedy.indices);
        assert_eq!(binary.quad_count(), greedy.quad_count());
        assert_eq!(binary.geometry_bytes(), greedy.geometry_bytes());
        assert_eq!(binary.vertices.len(), greedy.vertices.len());
        for (left, right) in binary.vertices.iter().zip(&greedy.vertices) {
            assert_eq!(left.position, right.position);
            assert_eq!(left.color, right.color);
        }
    }

    #[test]
    fn binary_greedy_supports_the_maximum_chunk_size_and_bit_63() {
        let config = WorldConfig {
            chunk_size: 64,
            layer_height: 64,
            chunk_radius: 0,
        };
        let world = generate_world(config);
        let chunk = world.get_chunk(ChunkCoord::new(0, 0, 0)).unwrap();

        let greedy = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::Greedy);
        let binary = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::BinaryGreedy);

        assert_eq!(binary.indices, greedy.indices);
        assert_eq!(binary.quad_count(), 6);
        assert_eq!(binary.geometry_bytes(), greedy.geometry_bytes());
    }

    #[test]
    fn binary_greedy_falls_back_for_chunks_larger_than_64() {
        let mut world = World::with_capacity(1);
        let mut chunk = Chunk::new_with_size(ChunkCoord::new(0, 0, 0), 65);
        chunk.set_local(64, 0, 0, BlockId::Ground);
        world.insert_chunk(chunk);

        let chunk = world.get_chunk(ChunkCoord::new(0, 0, 0)).unwrap();
        let greedy = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::Greedy);
        let binary = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::BinaryGreedy);

        assert_eq!(binary.indices, greedy.indices);
        assert_eq!(binary.geometry_bytes(), greedy.geometry_bytes());
    }

    #[test]
    fn custom_sized_chunks_mesh_at_their_global_positions_in_greedy_mode() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 1,
            chunk_radius: 1,
        };
        let world = generate_world(config);
        let chunk = world.get_chunk(ChunkCoord::new(1, 0, 0)).unwrap();
        let mesh = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::Greedy);

        assert!(mesh.vertices.iter().all(|vertex| vertex.position[0] >= 8.0));
    }
    #[test]
    fn sbgm_matches_reference_coverage_for_flat_terrain() {
        let config = WorldConfig {
            chunk_size: 16,
            layer_height: 4,
            chunk_radius: 1,
        };
        let world = generate_world(config);
        let chunk = world.get_chunk(ChunkCoord::new(0, 0, 0)).unwrap();

        let sbgm = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::StreamingBinaryGreedy);

        assert_eq!(face_coverage(&sbgm), reference_face_coverage(chunk, &world));
        assert_no_overlapping_quads(&sbgm);
        // O chunk central compartilha as quatro paredes laterais com vizinhos;
        // somente as superfícies superior e inferior ficam expostas.
        assert_eq!(sbgm.quad_count(), 2);
    }

    #[test]
    fn sbgm_matches_reference_coverage_for_irregular_voxels_and_chunk_boundaries() {
        let config = WorldConfig {
            chunk_size: 8,
            layer_height: 24,
            chunk_radius: 1,
        };
        let mut world = generate_world(config);

        // Padrão determinístico irregular em 27 chunks, incluindo vizinhos nas
        // seis direções do chunk testado e coordenadas globais negativas.
        for y in 0_i32..24 {
            for z in -8_i32..16 {
                for x in -8_i32..16 {
                    let hash = (x * 73) ^ (y * 151) ^ (z * 199) ^ (x * z * 17);
                    let block = if hash.rem_euclid(7) < 4 {
                        BlockId::Ground
                    } else {
                        BlockId::Air
                    };
                    assert!(world.set_block(BlockPos::new(x, y, z), block));
                }
            }
        }

        let chunk = world.get_chunk(ChunkCoord::new(0, 1, 0)).unwrap();
        let sbgm = ChunkMesh::build_with_mode(
            chunk, &world, MeshingMode::StreamingBinaryGreedy,
        );

        assert_eq!(face_coverage(&sbgm), reference_face_coverage(chunk, &world));
        assert_no_overlapping_quads(&sbgm);
    }

    #[test]
    fn sbgm_supports_chunk_size_64_and_bit_63() {
        let config = WorldConfig {
            chunk_size: 64,
            layer_height: 64,
            chunk_radius: 0,
        };
        let world = generate_world(config);
        let chunk = world.get_chunk(ChunkCoord::new(0, 0, 0)).unwrap();
        let sbgm = ChunkMesh::build_with_mode(
            chunk, &world, MeshingMode::StreamingBinaryGreedy,
        );

        assert_eq!(sbgm.quad_count(), 6);
        assert_eq!(face_coverage(&sbgm), reference_face_coverage(chunk, &world));
        assert_no_overlapping_quads(&sbgm);
    }

    #[test]
    fn sbgm_falls_back_to_greedy_for_chunks_larger_than_64() {
        let mut world = World::with_capacity(1);
        let mut chunk = Chunk::new_with_size(ChunkCoord::new(0, 0, 0), 65);
        chunk.set_local(64, 0, 0, BlockId::Ground);
        world.insert_chunk(chunk);

        let chunk = world.get_chunk(ChunkCoord::new(0, 0, 0)).unwrap();
        let greedy = ChunkMesh::build_with_mode(chunk, &world, MeshingMode::Greedy);
        let sbgm = ChunkMesh::build_with_mode(
            chunk, &world, MeshingMode::StreamingBinaryGreedy,
        );

        assert_eq!(sbgm.indices, greedy.indices);
        assert_eq!(sbgm.geometry_bytes(), greedy.geometry_bytes());
    }

    fn face_coverage(mesh: &ChunkMesh) -> HashSet<(usize, i32, i32, i32)> {
        let mut coverage = HashSet::new();

        for quad in mesh.vertices.chunks_exact(4) {
            let p0 = quad[0].position;
            let p1 = quad[1].position;
            let p2 = quad[2].position;
            let ab = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
            let ac = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
            let normal = [
                ab[1] * ac[2] - ab[2] * ac[1],
                ab[2] * ac[0] - ab[0] * ac[2],
                ab[0] * ac[1] - ab[1] * ac[0],
            ];
            let min = std::array::from_fn::<_, 3, _>(|axis| {
                quad.iter()
                    .map(|vertex| vertex.position[axis])
                    .fold(f32::INFINITY, f32::min)
                    .floor() as i32
            });
            let max = std::array::from_fn::<_, 3, _>(|axis| {
                quad.iter()
                    .map(|vertex| vertex.position[axis])
                    .fold(f32::NEG_INFINITY, f32::max)
                    .ceil() as i32
            });

            if normal[0].abs() > 0.0 {
                let face = if normal[0] > 0.0 { 2 } else { 3 };
                let plane = p0[0].round() as i32;
                for z in min[2]..max[2] {
                    for y in min[1]..max[1] {
                        coverage.insert((face, plane, z, y));
                    }
                }
            } else if normal[1].abs() > 0.0 {
                let face = if normal[1] > 0.0 { 0 } else { 1 };
                let plane = p0[1].round() as i32;
                for x in min[0]..max[0] {
                    for z in min[2]..max[2] {
                        coverage.insert((face, plane, x, z));
                    }
                }
            } else {
                let face = if normal[2] > 0.0 { 4 } else { 5 };
                let plane = p0[2].round() as i32;
                for x in min[0]..max[0] {
                    for y in min[1]..max[1] {
                        coverage.insert((face, plane, x, y));
                    }
                }
            }
        }

        coverage
    }

    fn assert_no_overlapping_quads(mesh: &ChunkMesh) {
        let mut emitted_area = 0usize;

        for quad in mesh.vertices.chunks_exact(4) {
            let p0 = quad[0].position;
            let p1 = quad[1].position;
            let p2 = quad[2].position;
            let ab = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
            let ac = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
            let normal = [
                ab[1] * ac[2] - ab[2] * ac[1],
                ab[2] * ac[0] - ab[0] * ac[2],
                ab[0] * ac[1] - ab[1] * ac[0],
            ];
            let min = std::array::from_fn::<_, 3, _>(|axis| {
                quad.iter()
                    .map(|vertex| vertex.position[axis])
                    .fold(f32::INFINITY, f32::min)
            });
            let max = std::array::from_fn::<_, 3, _>(|axis| {
                quad.iter()
                    .map(|vertex| vertex.position[axis])
                    .fold(f32::NEG_INFINITY, f32::max)
            });

            let area = if normal[0].abs() > 0.0 {
                (max[1] - min[1]) * (max[2] - min[2])
            } else if normal[1].abs() > 0.0 {
                (max[0] - min[0]) * (max[2] - min[2])
            } else {
                (max[0] - min[0]) * (max[1] - min[1])
            };
            emitted_area += area.round() as usize;
        }

        assert_eq!(
            emitted_area,
            face_coverage(mesh).len(),
            "SBGM emitiu quadriláteros com áreas sobrepostas."
        );
    }

    fn reference_face_coverage(chunk: &Chunk, world: &World) -> HashSet<(usize, i32, i32, i32)> {
        let mut coverage = HashSet::new();
        let size = chunk.size_usize();

        for y in 0..size {
            for z in 0..size {
                for x in 0..size {
                    if !chunk.get_local(x, y, z).is_solid() {
                        continue;
                    }

                    let position = chunk.block_world_position(x, y, z);
                    for (face_index, face) in FACES.iter().enumerate() {
                        if world
                            .get_block(position.offset(face.normal.x, face.normal.y, face.normal.z))
                            .is_solid()
                        {
                            continue;
                        }

                        let key = match face_index {
                            0 => (0, position.y + 1, position.x, position.z),
                            1 => (1, position.y, position.x, position.z),
                            2 => (2, position.x + 1, position.z, position.y),
                            3 => (3, position.x, position.z, position.y),
                            4 => (4, position.z + 1, position.x, position.y),
                            5 => (5, position.z, position.x, position.y),
                            _ => unreachable!(),
                        };
                        coverage.insert(key);
                    }
                }
            }
        }

        coverage
    }
}
