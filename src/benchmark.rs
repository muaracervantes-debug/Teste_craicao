use std::{
    hint::black_box,
    time::{Duration, Instant},
};

use crate::{
    mesh::{ChunkMesh, MeshingMode},
    world::{World, WorldConfig, generate_world},
};

#[derive(Default, Clone, Copy)]
struct MeshTotals {
    vertices: usize,
    indices: usize,
    triangles: usize,
    geometry_bytes: usize,
}

fn measure_mesh(world: &World, mode: MeshingMode) -> (Duration, MeshTotals) {
    let started = Instant::now();
    let mut totals = MeshTotals::default();

    for chunk in world.chunks() {
        let mesh = ChunkMesh::build_with_mode(chunk, world, mode);
        totals.vertices += mesh.vertices.len();
        totals.indices += mesh.indices.len();
        totals.triangles += mesh.triangle_count();
        totals.geometry_bytes += mesh.geometry_bytes();
        black_box(mesh.vertices.len());
    }

    (started.elapsed(), totals)
}

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort_unstable();
    samples[samples.len() / 2]
}

/// Executa um benchmark reproduzível da geração e dos dois algoritmos de malha.
/// Não cria janela nem inicializa a GPU: mede somente as etapas de CPU.
pub fn run(repeats: usize) {
    let repeats = repeats.clamp(1, 20);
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

    println!(
        "chunk_size,layer_height,radius,chunks,mode,generation_median_ms,meshing_median_ms,vertices,triangles,geometry_bytes"
    );

    for config in configurations {
        if let Err(error) = config.validate() {
            eprintln!("Configuração ignorada ({config:?}): {error}");
            continue;
        }

        let mut generation_samples = Vec::with_capacity(repeats);
        let mut face_samples = Vec::with_capacity(repeats);
        let mut greedy_samples = Vec::with_capacity(repeats);
        let mut face_totals = MeshTotals::default();
        let mut greedy_totals = MeshTotals::default();
        let mut chunk_count = 0usize;

        for iteration in 0..repeats {
            let generation_started = Instant::now();
            let world = generate_world(config);
            generation_samples.push(generation_started.elapsed());
            chunk_count = world.chunk_count();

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
        }

        let generation_ms = median(generation_samples).as_secs_f64() * 1000.0;
        let face_ms = median(face_samples).as_secs_f64() * 1000.0;
        let greedy_ms = median(greedy_samples).as_secs_f64() * 1000.0;

        println!(
            "{},{},{},{},face_culling,{:.3},{:.3},{},{},{}",
            config.chunk_size,
            config.layer_height,
            config.chunk_radius,
            chunk_count,
            generation_ms,
            face_ms,
            face_totals.vertices,
            face_totals.triangles,
            face_totals.geometry_bytes
        );
        println!(
            "{},{},{},{},greedy,{:.3},{:.3},{},{},{}",
            config.chunk_size,
            config.layer_height,
            config.chunk_radius,
            chunk_count,
            generation_ms,
            greedy_ms,
            greedy_totals.vertices,
            greedy_totals.triangles,
            greedy_totals.geometry_bytes
        );
    }
}
