use std::{
    fs::File,
    io::{BufWriter, Write},
    time::Instant,
};

use crate::{
    mesh::{ChunkMesh, MeshingMode},
    world::{BlockId, BlockPos, ChunkCoord, World, WorldConfig, generate_world},
};

use super::{MeshTotals, median};

const UPDATE_CONFIG: WorldConfig = WorldConfig {
    chunk_size: 16,
    // Três camadas verticais permitem que o chunk testado tenha os seis vizinhos carregados.
    layer_height: 36,
    chunk_radius: 4,
};
const CENTER_CHUNK: ChunkCoord = ChunkCoord::new(0, 1, 0);

pub(super) fn run_partial_update(repeats: usize) {
    let size = UPDATE_CONFIG.chunk_size;
    let position = block_position(CENTER_CHUNK, size, [size / 2, size / 2, size / 2]);

    run_scenario(
        repeats,
        "partial_chunk",
        "benchmark_partial_update.csv",
        position,
        vec![CENTER_CHUNK],
    );
}

pub(super) fn run_boundary_update(repeats: usize) {
    let size = UPDATE_CONFIG.chunk_size;
    let position = block_position(CENTER_CHUNK, size, [size - 1, size / 2, size / 2]);

    // Reproduz a política atual do protótipo: remalhar o chunk alterado
    // e cada um dos seis vizinhos ortogonais que estiver carregado.
    let offsets = [
        (-1, 0, 0),
        (1, 0, 0),
        (0, -1, 0),
        (0, 1, 0),
        (0, 0, -1),
        (0, 0, 1),
    ];
    let mut chunks_to_rebuild = vec![CENTER_CHUNK];
    chunks_to_rebuild.extend(offsets.map(|(x, y, z)| {
        ChunkCoord::new(CENTER_CHUNK.x + x, CENTER_CHUNK.y + y, CENTER_CHUNK.z + z)
    }));

    run_scenario(
        repeats,
        "boundary_and_neighbors",
        "benchmark_boundary_update.csv",
        position,
        chunks_to_rebuild,
    );
}

fn block_position(coord: ChunkCoord, chunk_size: i32, local: [i32; 3]) -> BlockPos {
    let origin = coord.origin_with_size(chunk_size);
    BlockPos::new(
        origin.x + local[0],
        origin.y + local[1],
        origin.z + local[2],
    )
}

fn run_scenario(
    repeats: usize,
    scenario: &str,
    csv_path: &str,
    changed_position: BlockPos,
    chunks_to_rebuild: Vec<ChunkCoord>,
) {
    let world = generate_world(UPDATE_CONFIG);
    run_scenario_with_world(
        world,
        repeats,
        scenario,
        csv_path,
        changed_position,
        chunks_to_rebuild,
    );
}

fn run_scenario_with_world(
    mut world: World,
    repeats: usize,
    scenario: &str,
    csv_path: &str,
    changed_position: BlockPos,
    chunks_to_rebuild: Vec<ChunkCoord>,
) {
    if world.get_block(changed_position) != BlockId::Ground {
        eprintln!(
            "[benchmark-update] posição de teste {:?} não contém um bloco sólido",
            changed_position
        );
        return;
    }

    for coord in &chunks_to_rebuild {
        if world.get_chunk(*coord).is_none() {
            eprintln!(
                "[benchmark-update] chunk {:?} necessário para {scenario} não está carregado",
                coord
            );
            return;
        }
    }

    let file = match File::create(csv_path) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("[benchmark-update] não foi possível criar {csv_path}: {error}");
            return;
        }
    };
    let mut csv_file = BufWriter::new(file);
    let header = "scenario,chunk_size,layer_height,radius,total_chunks,mode,repeats,rebuilt_chunks,meshing_median_ms,vertices,triangles,geometry_bytes";
    println!("{header}");
    if let Err(error) = writeln!(csv_file, "{header}") {
        eprintln!("[benchmark-update] erro ao escrever cabeçalho: {error}");
        return;
    }

    eprintln!(
        "[benchmark-update] {scenario}: {} chunks carregados; {} chunks serão remalhados; repetições: {repeats}",
        world.chunk_count(),
        chunks_to_rebuild.len()
    );

    for mode in [
        MeshingMode::FaceCulling,
        MeshingMode::Greedy,
        MeshingMode::BinaryGreedy,
        MeshingMode::StreamingBinaryGreedy,
    ] {
        let mut samples = Vec::with_capacity(repeats);
        let mut last_totals = MeshTotals::default();

        for iteration in 0..repeats {
            // A alteração e a restauração ficam fora da região cronometrada.
            if !world.set_block(changed_position, BlockId::Air) {
                eprintln!(
                    "[benchmark-update] não foi possível remover o bloco em {:?}",
                    changed_position
                );
                return;
            }

            let started = Instant::now();
            let mut totals = MeshTotals::default();
            for coord in &chunks_to_rebuild {
                let chunk = world
                    .get_chunk(*coord)
                    .expect("Chunk validado antes da medição deve continuar carregado.");
                totals.include(ChunkMesh::build_with_mode(chunk, &world, mode));
            }
            samples.push(started.elapsed());
            last_totals = totals;

            if !world.set_block(changed_position, BlockId::Ground) {
                eprintln!(
                    "[benchmark-update] não foi possível restaurar o bloco em {:?}",
                    changed_position
                );
                return;
            }

            eprintln!(
                "[benchmark-update] {scenario} / {}: repetição {}/{} concluída",
                mode.as_str(),
                iteration + 1,
                repeats
            );
        }

        let elapsed_ms = median(samples).as_secs_f64() * 1000.0;
        let row = format!(
            "{scenario},{},{},{},{},{},{},{},{:.3},{},{},{}",
            UPDATE_CONFIG.chunk_size,
            UPDATE_CONFIG.layer_height,
            UPDATE_CONFIG.chunk_radius,
            world.chunk_count(),
            mode.as_str(),
            repeats,
            chunks_to_rebuild.len(),
            elapsed_ms,
            last_totals.vertices,
            last_totals.triangles,
            last_totals.geometry_bytes
        );

        println!("{row}");
        if let Err(error) = writeln!(csv_file, "{row}") {
            eprintln!("[benchmark-update] erro ao escrever resultado: {error}");
            return;
        }
    }

    if let Err(error) = csv_file.flush() {
        eprintln!("[benchmark-update] erro ao finalizar {csv_path}: {error}");
        return;
    }

    eprintln!("[benchmark-update] resultados salvos em {csv_path}");
}
