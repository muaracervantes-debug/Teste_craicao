use std::{
    fs::File,
    hint::black_box,
    io::{BufWriter, Write},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

use super::BenchmarkTerrain;

use crate::{
    mesh::{ChunkMesh, MeshingMode, Vertex},
    world::WorldConfig,
};

const SAMPLE_INTERVAL: Duration = Duration::from_millis(1);

const CONFIGURATIONS: [WorldConfig; 3] = [
    WorldConfig {
        chunk_size: 8,
        layer_height: 64,
        chunk_radius: 1,
    },
    WorldConfig {
        chunk_size: 16,
        layer_height: 64,
        chunk_radius: 1,
    },
    WorldConfig {
        chunk_size: 32,
        layer_height: 64,
        chunk_radius: 1,
    },
];

const MODES: [MeshingMode; 4] = [
    MeshingMode::FaceCulling,
    MeshingMode::Greedy,
    MeshingMode::BinaryGreedy,
    MeshingMode::StreamingBinaryGreedy,
];

struct RssSampler {
    stop: Arc<AtomicBool>,
    current_bytes: Arc<AtomicU64>,
    peak_bytes: Arc<AtomicU64>,
    worker: Option<JoinHandle<()>>,
}

impl RssSampler {
    fn start() -> Result<Self, String> {
        let pid = sysinfo::get_current_pid()
            .map_err(|error| format!("Não foi possível identificar o processo: {error}"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let current_bytes = Arc::new(AtomicU64::new(0));
        let peak_bytes = Arc::new(AtomicU64::new(0));

        let worker_stop = Arc::clone(&stop);
        let worker_current = Arc::clone(&current_bytes);
        let worker_peak = Arc::clone(&peak_bytes);
        let worker = thread::Builder::new()
            .name("benchmark-ram-monitor".to_owned())
            .spawn(move || {
                let mut system = System::new();
                let pids = [pid];

                loop {
                    system.refresh_processes_specifics(
                        ProcessesToUpdate::Some(&pids),
                        true,
                        ProcessRefreshKind::nothing().with_memory(),
                    );
                    if let Some(process) = system.process(pid) {
                        let bytes = process.memory();
                        worker_current.store(bytes, Ordering::Relaxed);
                        worker_peak.fetch_max(bytes, Ordering::Relaxed);
                    }

                    if worker_stop.load(Ordering::Relaxed) {
                        break;
                    }

                    thread::sleep(SAMPLE_INTERVAL);
                }
            })
            .map_err(|error| format!("Não foi possível iniciar o monitor de RAM: {error}"))?;

        let sampler = Self {
            stop,
            current_bytes,
            peak_bytes,
            worker: Some(worker),
        };

        for _ in 0..100 {
            if sampler.current_bytes.load(Ordering::Relaxed) > 0 {
                return Ok(sampler);
            }
            thread::sleep(SAMPLE_INTERVAL);
        }

        let _ = sampler.stop_and_read();
        Err("O sistema não retornou uma leitura válida da RAM do processo.".to_owned())
    }

    fn current_bytes(&self) -> u64 {
        self.current_bytes.load(Ordering::Relaxed)
    }

    fn reset_peak(&self, baseline_bytes: u64) {
        self.peak_bytes.store(baseline_bytes, Ordering::Relaxed);
    }

    fn stop_and_read(mut self) -> (u64, u64) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }

        (
            self.current_bytes.load(Ordering::Relaxed),
            self.peak_bytes.load(Ordering::Relaxed),
        )
    }
}

/// Executa cada algoritmo em um processo separado para evitar interferência
/// de páginas mantidas pelo alocador entre as medições.
pub(super) fn run(repeats: usize, terrain: BenchmarkTerrain) -> Result<(), String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("Não foi possível localizar o executável atual: {error}"))?;
    let file = File::create("benchmark_memory.csv")
        .map_err(|error| format!("Não foi possível criar benchmark_memory.csv: {error}"))?;
    let mut csv = BufWriter::new(file);

    let header = "chunk_size,layer_height,terrain_mode,terrain_seed,world_width_blocks,world_depth_blocks,world_height_blocks,chunks_x,chunks_z,chunks_y,chunks,mode,passes,sample_interval_ms,world_block_storage_bytes,mesh_output_bytes,mesh_output_capacity_bytes,process_ram_before_bytes,process_ram_peak_bytes,process_ram_after_drop_bytes,peak_additional_ram_bytes,ram_after_drop_delta_bytes,process_ram_peak_mib,peak_additional_ram_mib,ram_after_drop_delta_mib";
    println!("{header}");
    writeln!(csv, "{header}")
        .map_err(|error| format!("Não foi possível escrever o cabeçalho do CSV: {error}"))?;

    for base_config in CONFIGURATIONS {
        let config = terrain.apply_config(base_config)?;
        let shape = terrain.world_shape(config)?;

        for mode in MODES {
            eprintln!(
                "[benchmark-memory] {} | terreno {} | seed {} | altura {} | chunk {} | raio {}",
                mode.as_str(),
                terrain.mode_name(),
                terrain.seed(),
                config.layer_height,
                config.chunk_size,
                config.chunk_radius
            );

            let output = Command::new(&executable)
                .arg("--benchmark-memory-worker")
                .arg(mode.as_str())
                .arg(config.chunk_size.to_string())
                .arg(config.layer_height.to_string())
                .arg(config.chunk_radius.to_string())
                .arg(repeats.to_string())
                .output()
                .map_err(|error| {
                    format!(
                        "Não foi possível iniciar o processo de medição para {}: {error}",
                        mode.as_str()
                    )
                })?;

            if !output.status.success() {
                return Err(format!(
                    "Falha na medição de RAM para {} (chunk {}, raio {}).\n{}",
                    mode.as_str(),
                    config.chunk_size,
                    config.chunk_radius,
                    String::from_utf8_lossy(&output.stderr)
                ));
            }

            let worker_row = String::from_utf8(output.stdout)
                .map_err(|error| format!("Saída inválida do processo de RAM: {error}"))?;
            let values = worker_row.trim();
            if values.is_empty() || values.lines().count() != 1 {
                return Err(format!(
                    "O processo de RAM retornou uma linha inesperada para {}: {values:?}",
                    mode.as_str()
                ));
            }

            let fields: Vec<&str> = values.split(',').collect();
            if fields.len() != 8 {
                return Err(format!(
                    "O processo de RAM retornou {} campos; eram esperados 8: {values}",
                    fields.len()
                ));
            }

            let process_peak_bytes = parse_u64(fields[4], "pico de RAM")?;
            let peak_additional_bytes = parse_u64(fields[6], "RAM adicional")?;
            let ram_after_drop_delta_bytes =
                parse_u64(fields[7], "RAM retida após liberar malhas")?;
            let row = format!(
                "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{:.3},{:.3},{:.3}",
                config.chunk_size,
                config.layer_height,
                terrain.mode_name(),
                terrain.seed(),
                shape.width_blocks,
                shape.depth_blocks,
                shape.height_blocks,
                shape.chunks_x,
                shape.chunks_z,
                shape.chunks_y,
                shape.total_chunks(),
                mode.as_str(),
                repeats,
                SAMPLE_INTERVAL.as_millis(),
                fields[0],
                fields[1],
                fields[2],
                fields[3],
                fields[4],
                fields[5],
                fields[6],
                fields[7],
                process_peak_bytes as f64 / (1024.0 * 1024.0),
                peak_additional_bytes as f64 / (1024.0 * 1024.0),
                ram_after_drop_delta_bytes as f64 / (1024.0 * 1024.0)
            );

            println!("{row}");
            writeln!(csv, "{row}")
                .map_err(|error| format!("Não foi possível escrever resultado de RAM: {error}"))?;
        }
    }

    csv.flush()
        .map_err(|error| format!("Não foi possível finalizar benchmark_memory.csv: {error}"))?;
    eprintln!("[benchmark-memory] resultados salvos em benchmark_memory.csv");
    Ok(())
}

/// Entrada interna do processo filho. A saída padrão contém uma linha CSV
/// consumida pelo processo principal do benchmark.
pub(super) fn run_worker(args: &[String], terrain: BenchmarkTerrain) -> Result<(), String> {
    if args.len() != 5 {
        return Err(
            "Uso interno inválido: --benchmark-memory-worker <mode> <chunk_size> <layer_height> <radius> <passes>."
                .to_owned(),
        );
    }

    let mode = MODES
        .iter()
        .copied()
        .find(|mode| mode.as_str() == args[0])
        .ok_or_else(|| format!("Algoritmo de malhagem desconhecido: {}.", args[0]))?;
    let chunk_size = parse_i32(&args[1], "chunk_size")?;
    let layer_height = parse_i32(&args[2], "layer_height")?;
    let chunk_radius = parse_i32(&args[3], "radius")?;
    let passes = parse_u64(&args[4], "passes")?;

    if !(1..=1000).contains(&passes) {
        return Err("A quantidade de passagens deve ficar entre 1 e 1000.".to_owned());
    }

    let passes = passes as usize;
    let config = WorldConfig {
        chunk_size,
        layer_height,
        chunk_radius,
    };
    config.validate()?;

    // O mundo é criado antes da leitura-base para que seu armazenamento não
    // seja contabilizado como memória adicional da construção das malhas.
    let world = terrain.generate_world(config)?;
    let world_block_storage_bytes = world.memory_bytes() as u64;
    let sampler = RssSampler::start()?;
    thread::sleep(Duration::from_millis(5));

    let process_ram_before_bytes = sampler.current_bytes();
    if process_ram_before_bytes == 0 {
        let _ = sampler.stop_and_read();
        return Err("A leitura-base da RAM do processo retornou zero.".to_owned());
    }
    sampler.reset_peak(process_ram_before_bytes);

    let mut mesh_output_bytes = 0usize;
    let mut mesh_output_capacity_bytes = 0usize;

    for pass in 0..passes {
        let mut meshes = Vec::with_capacity(world.chunk_count());
        let mut pass_output_bytes = 0usize;
        let mut pass_capacity_bytes = meshes.capacity() * std::mem::size_of::<ChunkMesh>();

        for chunk in world.chunks() {
            let mesh = ChunkMesh::build_with_mode(chunk, &world, mode);
            pass_output_bytes += mesh.geometry_bytes();
            pass_capacity_bytes += mesh.vertices.capacity() * std::mem::size_of::<Vertex>();
            pass_capacity_bytes += mesh.indices.capacity() * std::mem::size_of::<u32>();
            meshes.push(mesh);
        }

        black_box(&meshes);
        mesh_output_bytes = pass_output_bytes;
        mesh_output_capacity_bytes = pass_capacity_bytes;
        drop(meshes);

        eprintln!(
            "[benchmark-memory-worker] {}: passagem {}/{} concluída",
            mode.as_str(),
            pass + 1,
            passes
        );
    }

    let (process_ram_after_drop_bytes, process_ram_peak_bytes) = sampler.stop_and_read();
    let peak_additional_ram_bytes = process_ram_peak_bytes.saturating_sub(process_ram_before_bytes);
    let ram_after_drop_delta_bytes =
        process_ram_after_drop_bytes.saturating_sub(process_ram_before_bytes);

    // A linha é consumida pelo processo pai; mensagens de diagnóstico vão para stderr.
    println!(
        "{},{},{},{},{},{},{},{}",
        world_block_storage_bytes,
        mesh_output_bytes,
        mesh_output_capacity_bytes,
        process_ram_before_bytes,
        process_ram_peak_bytes,
        process_ram_after_drop_bytes,
        peak_additional_ram_bytes,
        ram_after_drop_delta_bytes
    );

    Ok(())
}

fn parse_i32(value: &str, name: &str) -> Result<i32, String> {
    value
        .parse::<i32>()
        .map_err(|_| format!("Valor inválido para {name}: {value:?}."))
}

fn parse_u64(value: &str, name: &str) -> Result<u64, String> {
    value
        .parse::<u64>()
        .map_err(|_| format!("Valor inválido para {name}: {value:?}."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ram_increase_never_underflows_when_process_memory_falls() {
        assert_eq!(900_u64.saturating_sub(1_000), 0);
        assert_eq!(1_200_u64.saturating_sub(1_000), 200);
        assert_eq!(1_050_u64.saturating_sub(1_000), 50);
    }

    #[test]
    fn memory_benchmark_has_all_four_meshing_modes() {
        assert_eq!(
            MODES.map(MeshingMode::as_str),
            ["face_culling", "greedy", "binary_greedy", "sbgm"]
        );
    }
}
