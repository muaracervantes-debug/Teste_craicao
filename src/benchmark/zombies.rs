use super::BenchmarkTerrain;
use crate::{
    renderer::Renderer,
    world::WorldConfig,
    zombies::{ZombieRenderInstance, ZombieSimulation},
};
use glam::{Mat4, Vec3, camera::rh};
use std::{
    fs::File,
    io::{BufWriter, Write},
    time::{Duration, Instant},
};
use sysinfo::{ProcessesToUpdate, System};

const COUNTS: [usize; 3] = [100, 1_000, 10_000];
const FRAMES: usize = 30;
const DT: f32 = 1.0 / 60.0;
const WIDTH: u32 = 960;
const HEIGHT: u32 = 540;
const GPU_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug)]
enum ZombieScenario {
    DistributedMap,
    SharedDestination,
    NarrowPassage,
}

impl ZombieScenario {
    const ALL: [Self; 3] = [
        Self::DistributedMap,
        Self::SharedDestination,
        Self::NarrowPassage,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::DistributedMap => "distributed_map",
            Self::SharedDestination => "shared_destination",
            Self::NarrowPassage => "narrow_passage",
        }
    }

    fn uses_shared_navigation(self) -> bool {
        matches!(self, Self::SharedDestination)
    }

    fn positions(self, config: WorldConfig, count: usize) -> Vec<Vec3> {
        let side = ((config.chunk_radius * 2 + 1) * config.chunk_size) as f32;
        let margin = 8.0;
        let min_x = -(config.chunk_radius * config.chunk_size) as f32 + margin;
        let min_z = min_x;
        let usable_side = side - margin * 2.0;
        let mut positions = Vec::with_capacity(count);

        match self {
            Self::DistributedMap => {
                let columns = (count as f32).sqrt().ceil().max(1.0) as usize;
                let rows = count.div_ceil(columns);
                let step_x = usable_side / columns as f32;
                let step_z = usable_side / rows as f32;

                for index in 0..count {
                    let column = index % columns;
                    let row = index / columns;
                    positions.push(Vec3::new(
                        min_x + (column as f32 + 0.5) * step_x,
                        0.0,
                        min_z + (row as f32 + 0.5) * step_z,
                    ));
                }
            }
            Self::SharedDestination => {
                // Distribuição uniforme em um anel; todos os agentes usam o alvo central.
                const GOLDEN_ANGLE: f32 = 2.399_963_1;
                let inner_radius = 18.0_f32;
                let outer_radius = 30.0_f32;
                for index in 0..count {
                    let fraction = (index as f32 + 0.5) / count.max(1) as f32;
                    let radius = (inner_radius * inner_radius
                        + fraction * (outer_radius * outer_radius - inner_radius * inner_radius))
                        .sqrt();
                    let angle = index as f32 * GOLDEN_ANGLE;
                    positions.push(Vec3::new(angle.cos() * radius, 0.0, angle.sin() * radius));
                }
            }
            Self::NarrowPassage => {
                // Corredor sintético de 0,6 bloco de largura; não representa pathfinding com paredes.
                for index in 0..count {
                    let fraction = (index as f32 + 0.5) / count.max(1) as f32;
                    let x = min_x + fraction * usable_side;
                    let lateral_offset = (index as f32 * 12.989_8).sin() * 0.30;
                    positions.push(Vec3::new(x, 0.0, -2.0 + lateral_offset));
                }
            }
        }

        positions
    }
}

pub(super) fn run(repeats: usize, terrain: BenchmarkTerrain) -> Result<(), String> {
    let config = terrain.apply_config(WorldConfig {
        chunk_size: 16,
        layer_height: 64,
        chunk_radius: 4,
    })?;
    let shape = terrain.world_shape(config)?;
    let world_started = Instant::now();
    let world = terrain.generate_world(config)?;
    let world_generation_ms = ms(world_started.elapsed());

    let (instance, adapter, device, queue) = pollster::block_on(create_gpu())?;
    let adapter_info = adapter.get_info();
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("zombie-benchmark-target"),
        size: wgpu::Extent3d {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut renderer = Renderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb, WIDTH, HEIGHT);
    let view_projection = camera_matrix();

    let file = File::create("benchmark_zombies.csv")
        .map_err(|e| format!("Não foi possível criar benchmark_zombies.csv: {e}"))?;
    let mut csv = BufWriter::new(file);
    let header = "zombie_count,scenario,terrain_mode,terrain_seed,world_width_blocks,world_depth_blocks,world_height_blocks,total_chunks,world_generation_ms,repeats,movement_frames,collision_samples,flow_field_cells,simulation_memory_bytes,entity_memory_bytes,flow_field_memory_bytes,instance_count,quad_vertex_invocations,instance_data_bytes,instance_capacity_bytes,spawn_median_ms,flow_field_rebuild_count,flow_field_rebuild_median_ms,flow_field_rebuild_p95_ms,movement_median_ms,movement_p95_ms,movement_max_ms,movement_ns_per_zombie,instance_build_median_ms,instance_build_p95_ms,instance_build_max_ms,spatial_grid_build_median_ms,collision_median_ms,collision_p95_ms,collision_candidate_pairs_median,collision_overlapping_pairs_median,gpu_adapter,gpu_backend,gpu_buffer_initialization_ms,gpu_upload_enqueue_median_ms,gpu_upload_submit_wait_median_ms,gpu_buffer_capacity_bytes,gpu_frame_median_ms,gpu_frame_p95_ms,equivalent_gpu_fps,process_ram_checkpoint_bytes";
    writeln!(csv, "{header}").map_err(|e| format!("Erro ao escrever cabeçalho: {e}"))?;

    let mut system = System::new();
    let pid = sysinfo::get_current_pid().ok();

    for count in COUNTS {
        for scenario in ZombieScenario::ALL {
            eprintln!(
                "[benchmark-zombies] cenário={} zumbis={count}.",
                scenario.name()
            );
            let positions = scenario.positions(config, count);
            let mut spawn_samples = Vec::with_capacity(repeats);
            let mut simulation = None;

            let mut movement = Vec::with_capacity(FRAMES);
            let mut flow_build = Vec::new();
            let mut instance_build = Vec::with_capacity(FRAMES);
            let mut spatial_grid_build = Vec::with_capacity(if scenario.uses_shared_navigation() {
                FRAMES
            } else {
                repeats
            });
            let mut collision_samples = Vec::with_capacity(if scenario.uses_shared_navigation() {
                FRAMES
            } else {
                repeats
            });
            let mut collision_candidate_pairs = Vec::with_capacity(collision_samples.capacity());
            let mut collision_overlapping_pairs = Vec::with_capacity(collision_samples.capacity());

            // Cada repetição estática começa exatamente da mesma distribuição espacial.
            // No cenário de destino compartilhado, a última população avança durante FRAMES.
            for _ in 0..repeats {
                let started = Instant::now();
                let mut next = ZombieSimulation::new_with_spawn_positions(
                    &world,
                    config,
                    Vec3::ZERO,
                    &positions,
                );
                spawn_samples.push(started.elapsed());

                if !scenario.uses_shared_navigation() {
                    let timings = next.update_collisions_profiled(DT);
                    spatial_grid_build.push(timings.spatial_grid_build);
                    collision_samples.push(timings.collision);
                    collision_candidate_pairs.push(timings.candidate_pairs);
                    collision_overlapping_pairs.push(timings.overlapping_pairs);
                }

                simulation = Some(next);
            }

            let mut simulation =
                simulation.ok_or_else(|| "Repetições deve ser maior que zero.".to_owned())?;

            if scenario.uses_shared_navigation() {
                for frame in 0..FRAMES {
                    let timings = simulation.update_profiled(&world, config, Vec3::ZERO, DT);
                    movement.push(timings.movement);
                    spatial_grid_build.push(timings.spatial_grid_build);
                    collision_samples.push(timings.collision);
                    collision_candidate_pairs.push(timings.collision_candidate_pairs);
                    collision_overlapping_pairs.push(timings.collision_overlapping_pairs);
                    if !timings.flow_field_build.is_zero() {
                        flow_build.push(timings.flow_field_build);
                    }

                    if (frame + 1) % 10 == 0 {
                        eprintln!(
                            "[benchmark-zombies] cenário={} {count}: {}/{} quadros.",
                            scenario.name(),
                            frame + 1,
                            FRAMES
                        );
                    }
                }
            }

            let mut instances = Vec::with_capacity(count);
            for _ in 0..FRAMES {
                let started = Instant::now();
                simulation.build_render_instances(&mut instances);
                instance_build.push(started.elapsed());
            }

            let instance_count = instances.len();
            let quad_vertex_invocations = instance_count * 6;
            let instance_data_bytes = instance_count * std::mem::size_of::<ZombieRenderInstance>();
            let instance_capacity_bytes =
                instances.capacity() * std::mem::size_of::<ZombieRenderInstance>();
            let entity_bytes = simulation.entity_memory_bytes();
            let flow_bytes = simulation.flow_field_memory_bytes();
            let simulation_bytes = simulation.estimated_memory_bytes();
            let flow_cells = simulation.flow_field_cell_count();

            // A renderização é medida em cada distribuição porque aglomerações alteram o overdraw.
            let started = Instant::now();
            renderer.update_zombies(&device, &queue, &instances);
            let submit = queue.submit(std::iter::empty::<wgpu::CommandBuffer>());
            wait_gpu(&device, submit)?;
            let buffer_initialization_ms = ms(started.elapsed());

            let mut enqueue_samples = Vec::with_capacity(repeats);
            let mut upload_samples = Vec::with_capacity(repeats);
            for _ in 0..repeats {
                let total_started = Instant::now();
                let enqueue_started = Instant::now();
                renderer.update_zombies(&device, &queue, &instances);
                enqueue_samples.push(enqueue_started.elapsed());
                let submit = queue.submit(std::iter::empty::<wgpu::CommandBuffer>());
                wait_gpu(&device, submit)?;
                upload_samples.push(total_started.elapsed());
            }

            let warmup = renderer.render_offscreen(&device, &queue, &target_view, view_projection);
            wait_gpu(&device, warmup)?;
            let mut gpu_frames = Vec::with_capacity(repeats);
            for _ in 0..repeats {
                let started = Instant::now();
                let submit =
                    renderer.render_offscreen(&device, &queue, &target_view, view_projection);
                wait_gpu(&device, submit)?;
                gpu_frames.push(started.elapsed());
            }

            system.refresh_memory();
            if let Some(pid) = pid {
                system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
            }
            let process_ram = pid
                .and_then(|p| system.process(p).map(|proc| proc.memory()))
                .unwrap_or_default();

            let spawn_ms = median_ms(&spawn_samples);
            let flow_median = median_ms(&flow_build);
            let flow_p95 = percentile_ms(&flow_build, 95);
            let move_median = median_ms(&movement);
            let move_p95 = percentile_ms(&movement, 95);
            let move_max = max_ms(&movement);
            let move_ns_per_zombie = if count == 0 {
                0.0
            } else {
                move_median * 1_000_000.0 / count as f64
            };
            let instance_build_median = median_ms(&instance_build);
            let instance_build_p95 = percentile_ms(&instance_build, 95);
            let instance_build_max = max_ms(&instance_build);
            let spatial_grid_build_median = median_ms(&spatial_grid_build);
            let collision_median = median_ms(&collision_samples);
            let collision_p95 = percentile_ms(&collision_samples, 95);
            let collision_candidate_pairs_median = median_usize(&collision_candidate_pairs);
            let collision_overlapping_pairs_median = median_usize(&collision_overlapping_pairs);
            let enqueue_median = median_ms(&enqueue_samples);
            let upload_median = median_ms(&upload_samples);
            let gpu_frame_median = median_ms(&gpu_frames);
            let gpu_frame_p95 = percentile_ms(&gpu_frames, 95);
            let equivalent_fps = if gpu_frame_median > 0.0 {
                1000.0 / gpu_frame_median
            } else {
                0.0
            };

            let movement_frames = movement.len();
            let collision_sample_count = collision_samples.len();
            let row = format!(
                "{},{},{},{},{},{},{},{},{:.3},{},{},{},{},{},{},{},{},{},{},{},{:.3},{},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.1},{:.1},{},{},{:.3},{:.3},{:.3},{},{:.3},{:.3},{:.2},{}",
                count,
                scenario.name(),
                terrain.mode_name(),
                terrain.seed(),
                shape.width_blocks,
                shape.depth_blocks,
                shape.height_blocks,
                world.chunk_count(),
                world_generation_ms,
                repeats,
                movement_frames,
                collision_sample_count,
                flow_cells,
                simulation_bytes,
                entity_bytes,
                flow_bytes,
                instance_count,
                quad_vertex_invocations,
                instance_data_bytes,
                instance_capacity_bytes,
                spawn_ms,
                flow_build.len(),
                flow_median,
                flow_p95,
                move_median,
                move_p95,
                move_max,
                move_ns_per_zombie,
                instance_build_median,
                instance_build_p95,
                instance_build_max,
                spatial_grid_build_median,
                collision_median,
                collision_p95,
                collision_candidate_pairs_median,
                collision_overlapping_pairs_median,
                csv_escape(&adapter_info.name),
                format!("{:?}", adapter_info.backend),
                buffer_initialization_ms,
                enqueue_median,
                upload_median,
                renderer.zombie_buffer_capacity_bytes(),
                gpu_frame_median,
                gpu_frame_p95,
                equivalent_fps,
                process_ram
            );
            println!("{row}");
            writeln!(csv, "{row}").map_err(|e| format!("Erro ao gravar linha: {e}"))?;
        }
    }

    csv.flush()
        .map_err(|e| format!("Erro ao finalizar benchmark_zombies.csv: {e}"))?;
    eprintln!(
        "[benchmark-zombies] concluído; resultados em benchmark_zombies.csv; GPU={} ({:?}).",
        adapter_info.name, adapter_info.backend
    );
    drop(renderer);
    drop(queue);
    drop(device);
    drop(adapter);
    drop(instance);
    Ok(())
}

async fn create_gpu() -> Result<(wgpu::Instance, wgpu::Adapter, wgpu::Device, wgpu::Queue), String>
{
    let backends = wgpu::Backends::from_env().unwrap_or(if cfg!(target_os = "windows") {
        wgpu::Backends::DX12
    } else {
        wgpu::Backends::all()
    });
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            ..Default::default()
        })
        .await
        .map_err(|e| format!("Adaptador GPU indisponível: {e}"))?;
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("zombie-benchmark-device"),
            ..Default::default()
        })
        .await
        .map_err(|e| format!("Falha ao criar dispositivo GPU: {e}"))?;
    Ok((instance, adapter, device, queue))
}

fn camera_matrix() -> Mat4 {
    let eye = Vec3::new(170.0, 145.0, 170.0);
    let target = Vec3::new(0.0, 18.0, 0.0);
    let view = rh::view::look_at_mat4(eye, target, Vec3::Y);
    let projection = rh::proj::directx::perspective(
        48.0_f32.to_radians(),
        WIDTH as f32 / HEIGHT as f32,
        0.1,
        600.0,
    );
    projection * view
}

fn wait_gpu(device: &wgpu::Device, submission: wgpu::SubmissionIndex) -> Result<(), String> {
    device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(GPU_TIMEOUT),
        })
        .map_err(|e| format!("Etapa GPU não concluiu: {e}"))?;
    Ok(())
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn median_ms(samples: &[Duration]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut v = samples.to_vec();
    v.sort_unstable();
    let m = v.len() / 2;
    ms(if v.len() % 2 == 0 {
        (v[m - 1] + v[m]) / 2
    } else {
        v[m]
    })
}

fn median_usize(samples: &[usize]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut values = samples.to_vec();
    values.sort_unstable();
    let middle = values.len() / 2;
    if values.len() % 2 == 0 {
        (values[middle - 1] as f64 + values[middle] as f64) / 2.0
    } else {
        values[middle] as f64
    }
}

fn percentile_ms(samples: &[Duration], percentile: usize) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut v = samples.to_vec();
    v.sort_unstable();
    let index = (percentile.clamp(1, 100) * v.len())
        .div_ceil(100)
        .saturating_sub(1);
    ms(v[index])
}

fn max_ms(samples: &[Duration]) -> f64 {
    ms(samples.iter().copied().max().unwrap_or_default())
}

fn csv_escape(value: &str) -> String {
    value.replace(',', "_").replace('"', "_")
}

/// Compara tamanhos da grade espacial sem alterar navegação ou distribuição dos agentes.
pub(super) fn run_grid_comparison(
    repeats: usize,
    terrain: BenchmarkTerrain,
) -> Result<(), String> {
    const CELL_SIZES: [f32; 5] = [0.5, 0.84, 1.0, 2.0, 4.0];
    let config = terrain.apply_config(WorldConfig {
        chunk_size: 16,
        layer_height: 64,
        chunk_radius: 4,
    })?;
    let world = terrain.generate_world(config)?;
    let file = File::create("benchmark_zombie_grid.csv")
        .map_err(|e| format!("Não foi possível criar benchmark_zombie_grid.csv: {e}"))?;
    let mut csv = BufWriter::new(file);
    writeln!(
        csv,
        "zombie_count,scenario,cell_size_blocks,repeats,grid_build_median_ms,collision_median_ms,collision_p95_ms,candidate_pairs_median,overlapping_pairs_median,simulation_memory_bytes"
    )
    .map_err(|e| format!("Erro ao escrever cabeçalho: {e}"))?;

    for count in COUNTS {
        for scenario in ZombieScenario::ALL {
            let positions = scenario.positions(config, count);
            for cell_size in CELL_SIZES {
                eprintln!(
                    "[benchmark-zombie-grid] cenário={} zumbis={} célula={:.2}",
                    scenario.name(),
                    count,
                    cell_size
                );
                let mut grid_build = Vec::with_capacity(repeats);
                let mut collision = Vec::with_capacity(repeats);
                let mut candidates = Vec::with_capacity(repeats);
                let mut overlaps = Vec::with_capacity(repeats);
                let mut memory_bytes = 0;

                for _ in 0..repeats {
                    let mut simulation = ZombieSimulation::new_with_spawn_positions_and_grid_size(
                        &world,
                        config,
                        Vec3::ZERO,
                        &positions,
                        cell_size,
                    );
                    let timings = simulation.update_collisions_profiled(DT);
                    grid_build.push(timings.spatial_grid_build);
                    collision.push(timings.collision);
                    candidates.push(timings.candidate_pairs);
                    overlaps.push(timings.overlapping_pairs);
                    memory_bytes = simulation.estimated_memory_bytes();
                }

                writeln!(
                    csv,
                    "{count},{},{cell_size:.2},{repeats},{:.6},{:.6},{:.6},{:.0},{:.0},{memory_bytes}",
                    scenario.name(),
                    median_ms(&grid_build),
                    median_ms(&collision),
                    percentile_ms(&collision, 95),
                    median_usize(&candidates),
                    median_usize(&overlaps),
                )
                .map_err(|e| format!("Erro ao escrever resultado: {e}"))?;
            }
        }
    }

    csv.flush()
        .map_err(|e| format!("Erro ao finalizar CSV: {e}"))?;
    eprintln!("[benchmark-zombie-grid] resultado salvo em benchmark_zombie_grid.csv");
    Ok(())
}


/// Compara solvers de multidão e colisão com paredes em cenários reproduzíveis.
pub(super) fn run_crowd_comparison(repeats: usize, terrain: BenchmarkTerrain) -> Result<(), String> {
    use crate::zombies::CollisionSolver;
    const COUNTS: [usize; 3] = [100, 1_000, 10_000];
    const CROWD_FRAMES: usize = 12;
    let config = terrain.apply_config(WorldConfig { chunk_size: 16, layer_height: 64, chunk_radius: 4 })?;
    let file = File::create("benchmark_zombie_crowd.csv").map_err(|e| format!("Não foi possível criar benchmark_zombie_crowd.csv: {e}"))?;
    let mut csv = BufWriter::new(file);
    writeln!(csv, "zombie_count,scenario,solver,repeats,grid_build_median_ms,solver_median_ms,total_median_ms,total_p95_ms,candidate_pairs_median,remaining_overlaps_median,pressure_pairs_median,wall_contact_events_median,iterations,simulation_memory_bytes").map_err(|e| format!("Erro ao escrever cabeçalho: {e}"))?;
    for count in COUNTS { for scenario in ["dense_cluster", "wall_corridor"] {
        let mut world = terrain.generate_world(config)?;
        if scenario == "wall_corridor" { for z in -24..=24 { if !(-1..=1).contains(&z) { let _ = world.set_block(crate::world::BlockPos::new(0, 1, z), crate::world::BlockId::Wall); } } }
        let positions: Vec<Vec3> = (0..count).map(|i| {
            if scenario == "dense_cluster" { let angle=i as f32*2.399_963_1; let radius=4.0+((i*17)%100) as f32*0.025; Vec3::new(angle.cos()*radius,0.0,angle.sin()*radius) }
            else { let fraction=(i as f32+0.5)/count.max(1) as f32; Vec3::new(-0.3+fraction*1.6,0.0,((i*37)%41) as f32-20.0) }
        }).collect();
        for solver in CollisionSolver::ALL {
            eprintln!("[benchmark-zombie-crowd] cenário={scenario} zumbis={count} solver={}",solver.name());
            let mut samples=Vec::with_capacity(repeats * CROWD_FRAMES); let mut grid_samples=Vec::with_capacity(repeats * CROWD_FRAMES); let mut solver_samples=Vec::with_capacity(repeats * CROWD_FRAMES); let mut candidates=Vec::with_capacity(repeats); let mut overlaps=Vec::with_capacity(repeats); let mut pressures=Vec::with_capacity(repeats); let mut walls=Vec::with_capacity(repeats); let mut memory=0; let mut iterations=0;
            for _ in 0..repeats {
                let mut sim=ZombieSimulation::new_with_spawn_positions_and_grid_size(&world,config,Vec3::ZERO,&positions,1.0);
                let mut last=Default::default(); let mut wall_events=0usize;
                for _ in 0..CROWD_FRAMES {
                    last=sim.update_collisions_with_solver_profiled(Some(&world),DT,solver);
                    grid_samples.push(last.spatial_grid_build);
                    solver_samples.push(last.collision);
                    samples.push(last.spatial_grid_build + last.collision);
                    wall_events += last.obstacle_contacts;
                }
                candidates.push(last.candidate_pairs); overlaps.push(last.overlapping_pairs); pressures.push(last.pressure_pairs); walls.push(wall_events); memory=sim.estimated_memory_bytes(); iterations=last.solver_iterations;
            }
            writeln!(csv,"{count},{scenario},{},{repeats},{:.6},{:.6},{:.6},{:.6},{:.1},{:.1},{:.1},{:.1},{iterations},{memory}",solver.name(),median_ms(&grid_samples),median_ms(&solver_samples),median_ms(&samples),percentile_ms(&samples,95),median_usize(&candidates),median_usize(&overlaps),median_usize(&pressures),median_usize(&walls)).map_err(|e|format!("Erro ao escrever resultado: {e}"))?;
        }
    }}
    csv.flush().map_err(|e|format!("Erro ao finalizar CSV: {e}"))?;
    eprintln!("[benchmark-zombie-crowd] resultado salvo em benchmark_zombie_crowd.csv");
    Ok(())
}
