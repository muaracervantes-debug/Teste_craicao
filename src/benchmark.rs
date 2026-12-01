mod gpu;
mod parallel;
mod updates;

use std::{
    fs::File,
    hint::black_box,
    io::{BufWriter, Write},
    time::{Duration, Instant},
};

use crate::{
    mesh::{ChunkMesh, MeshingMode},
    world::{World, WorldConfig, generate_world},
};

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
    let started = Instant::now();
    let mut totals = MeshTotals::default();
    let total_chunks = world.chunk_count();

    eprintln!(
        "[benchmark] iniciando {} em {} chunks",
        mode.as_str(),
        total_chunks
    );

    for (index, chunk) in world.chunks().enumerate() {
        // Registra progresso em intervalos curtos para identificar em qual
        // trecho o processo para, sem gerar uma linha para cada chunk.
        if index == 0 || (index + 1) % 8 == 0 || index + 1 == total_chunks {
            eprintln!(
                "[benchmark] {}: iniciando chunk {}/{}",
                mode.as_str(),
                index + 1,
                total_chunks
            );
        }

        totals.include(ChunkMesh::build_with_mode(chunk, world, mode));
    }

    eprintln!("[benchmark] {} concluído", mode.as_str());
    (started.elapsed(), totals)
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

/// Executa o benchmark original de geração e construção completa de malhas.
pub fn run(repeats: usize) {
    let configurations = [
        WorldConfig {
            chunk_size: 8,
            layer_height: 4,
            chunk_radius: 4,
        },
        WorldConfig {
            chunk_size: 16,
            layer_height: 4,
            chunk_radius: 4,
        },
        WorldConfig {
            chunk_size: 32,
            layer_height: 4,
            chunk_radius: 4,
        },
        WorldConfig {
            chunk_size: 16,
            layer_height: 4,
            chunk_radius: 8,
        },
    ];

    eprintln!("[benchmark] iniciado; repetições por configuração: {repeats}");

    // O arquivo é criado no diretório de trabalho de onde o comando Cargo foi executado.
    let file = match File::create("benchmark_results.csv") {
        Ok(file) => file,
        Err(error) => {
            eprintln!("[benchmark] não foi possível criar benchmark_results.csv: {error}");
            return;
        }
    };
    let mut csv_file = BufWriter::new(file);
    let header = "chunk_size,layer_height,radius,chunks,mode,repeats,generation_median_ms,meshing_median_ms,vertices,triangles,geometry_bytes";
    println!("{header}");
    if let Err(error) = writeln!(csv_file, "{header}") {
        eprintln!("[benchmark] erro ao escrever o cabeçalho do CSV: {error}");
        return;
    }

    for (config_index, config) in configurations.into_iter().enumerate() {
        if let Err(error) = config.validate() {
            eprintln!("Configuração ignorada ({config:?}): {error}");
            continue;
        }

        eprintln!(
            "[benchmark] configuração {}/{}: {:?}",
            config_index + 1,
            configurations.len(),
            config
        );

        let mut generation_samples = Vec::with_capacity(repeats);
        let mut face_samples = Vec::with_capacity(repeats);
        let mut greedy_samples = Vec::with_capacity(repeats);
        let mut face_totals = MeshTotals::default();
        let mut greedy_totals = MeshTotals::default();
        let mut chunk_count = 0usize;

        for iteration in 0..repeats {
            eprintln!(
                "[benchmark] configuração {}, repetição {}/{}: gerando mundo",
                config_index + 1,
                iteration + 1,
                repeats
            );
            let generation_started = Instant::now();
            let world = generate_world(config);
            generation_samples.push(generation_started.elapsed());
            chunk_count = world.chunk_count();
            eprintln!(
                "[benchmark] mundo gerado: {} chunks; iniciando cálculo das malhas",
                chunk_count
            );

            // Alterna a ordem para reduzir o viés causado por cache e aquecimento.
            if iteration % 2 == 0 {
                let (elapsed, totals) = measure_mesh(&world, MeshingMode::FaceCulling);
                face_samples.push(elapsed);
                face_totals = totals;

                let (elapsed, totals) = measure_mesh(&world, MeshingMode::Greedy);
                greedy_samples.push(elapsed);
                greedy_totals = totals;
            } else {
                let (elapsed, totals) = measure_mesh(&world, MeshingMode::Greedy);
                greedy_samples.push(elapsed);
                greedy_totals = totals;

                let (elapsed, totals) = measure_mesh(&world, MeshingMode::FaceCulling);
                face_samples.push(elapsed);
                face_totals = totals;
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
        let face_ms = median(face_samples).as_secs_f64() * 1000.0;
        let greedy_ms = median(greedy_samples).as_secs_f64() * 1000.0;

        let face_row = format!(
            "{},{},{},{},face_culling,{},{:.3},{:.3},{},{},{}",
            config.chunk_size,
            config.layer_height,
            config.chunk_radius,
            chunk_count,
            repeats,
            generation_ms,
            face_ms,
            face_totals.vertices,
            face_totals.triangles,
            face_totals.geometry_bytes
        );
        let greedy_row = format!(
            "{},{},{},{},greedy,{},{:.3},{:.3},{},{},{}",
            config.chunk_size,
            config.layer_height,
            config.chunk_radius,
            chunk_count,
            repeats,
            generation_ms,
            greedy_ms,
            greedy_totals.vertices,
            greedy_totals.triangles,
            greedy_totals.geometry_bytes
        );

        println!("{face_row}");
        println!("{greedy_row}");
        if let Err(error) = writeln!(csv_file, "{face_row}\n{greedy_row}") {
            eprintln!("[benchmark] erro ao escrever os resultados no CSV: {error}");
            return;
        }
        eprintln!(
            "[benchmark] configuração {}/{} concluída",
            config_index + 1,
            configurations.len()
        );
    }

    if let Err(error) = csv_file.flush() {
        eprintln!("[benchmark] erro ao finalizar benchmark_results.csv: {error}");
        return;
    }
    eprintln!(
        "[benchmark] CSV salvo em: {}",
        std::env::current_dir()
            .map(|path| path.join("benchmark_results.csv").display().to_string())
            .unwrap_or_else(|_| "benchmark_results.csv".to_owned())
    );
    eprintln!("[benchmark] finalizado");
}

pub fn run_partial_update(repeats: usize) {
    updates::run_partial_update(repeats);
}

pub fn run_boundary_update(repeats: usize) {
    updates::run_boundary_update(repeats);
}

pub fn run_parallel(repeats: usize) {
    parallel::run(repeats);
}

pub fn run_gpu(repeats: usize) {
    gpu::run(repeats);
}

pub fn run_all(repeats: usize) {
    run(repeats);
    run_partial_update(repeats);
    run_boundary_update(repeats);
    run_parallel(repeats);
}
