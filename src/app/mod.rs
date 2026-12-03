mod input;

pub use input::InputState;

use std::{
    collections::HashSet,
    error::Error,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use sysinfo::{ProcessesToUpdate, System};
use winit::{
    application::ApplicationHandler,
    dpi::{PhysicalPosition, PhysicalSize},
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, OwnedDisplayHandle},
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

use crate::{
    debug::window_title,
    logging,
    mesh::{ChunkMesh, MeshingMode},
    renderer::{MenuTarget, MenuVisual, OrbitCamera, Renderer, menu_hit_test},
    world::{
        ChunkCoord, ChunkStore, ChunkWorkerPool, MAX_CHUNK_RADIUS, TerrainMode, World, WorldConfig,
        WorldSettingsSnapshot, generate_chunk, load_world_settings, save_world_settings,
    },
    zombies::{MAX_ZOMBIES, ZombieRenderInstance, ZombieSimulation, append_player_instance},
};

const METRICS_REFRESH_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone, Debug)]
struct WorldSettingsMenu {
    layer_height: String,
    chunk_size: String,
    chunk_radius: String,
    zombie_count: String,
    focused_field: usize,
    select_all: bool,
    error: Option<String>,
}

impl WorldSettingsMenu {
    fn from_config(config: WorldConfig, zombie_count: usize) -> Self {
        Self {
            layer_height: config.layer_height.to_string(),
            chunk_size: config.chunk_size.to_string(),
            chunk_radius: config.chunk_radius.to_string(),
            zombie_count: zombie_count.to_string(),
            focused_field: 0,
            select_all: true,
            error: None,
        }
    }

    fn parse_config(&self) -> Result<WorldConfig, String> {
        let layer_height = self
            .layer_height
            .parse::<i32>()
            .map_err(|_| "LAYER HEIGHT INVALIDO. DIGITE UM NUMERO.".to_owned())?;
        let chunk_size = self
            .chunk_size
            .parse::<i32>()
            .map_err(|_| "CHUNK SIZE INVALIDO. DIGITE UM NUMERO.".to_owned())?;
        let chunk_radius = self
            .chunk_radius
            .parse::<i32>()
            .map_err(|_| "CHUNK RADIUS INVALIDO. DIGITE UM NUMERO.".to_owned())?;

        Ok(WorldConfig {
            chunk_size,
            layer_height,
            chunk_radius,
        })
    }

    fn parse_zombie_count(&self) -> Result<usize, String> {
        let count = self
            .zombie_count
            .parse::<usize>()
            .map_err(|_| "QUANTIDADE DE ZUMBIS INVALIDA. DIGITE UM NUMERO.".to_owned())?;
        if count > MAX_ZOMBIES {
            return Err(format!("O LIMITE ATUAL E DE {MAX_ZOMBIES} ZUMBIS."));
        }
        Ok(count)
    }

    fn visual(&self, show_chunk_grid: bool) -> MenuVisual {
        let preview = self.parse_config().ok();
        let (total_chunks, solid_blocks, storage_mib) = match preview {
            Some(config) => (
                config.total_chunk_count(),
                config.solid_block_count(),
                config.estimated_storage_bytes().div_ceil(1024 * 1024),
            ),
            None => (0, 0, 0),
        };

        MenuVisual {
            layer_height: self.layer_height.clone(),
            chunk_size: self.chunk_size.clone(),
            chunk_radius: self.chunk_radius.clone(),
            zombie_count: self.zombie_count.clone(),
            show_chunk_grid,
            focused_field: self.focused_field,
            select_all: self.select_all,
            total_chunks,
            solid_blocks,
            storage_mib,
            error: self.error.clone(),
        }
    }

    fn focused_value_mut(&mut self) -> &mut String {
        match self.focused_field {
            0 => &mut self.layer_height,
            1 => &mut self.chunk_size,
            2 => &mut self.chunk_radius,
            _ => &mut self.zombie_count,
        }
    }

    fn focus_next(&mut self) {
        self.focused_field = (self.focused_field + 1) % 4;
        self.select_all = true;
        self.error = None;
    }

    fn append_digits(&mut self, text: &str) {
        if self.select_all {
            self.focused_value_mut().clear();
            self.select_all = false;
        }

        let max_length = if self.focused_field == 3 { 5 } else { 4 };
        let value = self.focused_value_mut();
        for character in text.chars() {
            if character.is_ascii_digit() && value.len() < max_length {
                value.push(character);
            }
        }
        self.error = None;
    }

    fn backspace(&mut self) {
        if self.select_all {
            self.focused_value_mut().clear();
        } else {
            self.focused_value_mut().pop();
        }
        self.select_all = false;
        self.error = None;
    }

    fn clear_focused_value(&mut self) {
        self.focused_value_mut().clear();
        self.select_all = false;
        self.error = None;
    }
}

struct State {
    instance: wgpu::Instance,
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    surface_format: wgpu::TextureFormat,
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    world: World,
    zombies: ZombieSimulation,
    zombie_instances: Vec<ZombieRenderInstance>,
    camera: OrbitCamera,
    input: InputState,
    size: PhysicalSize<u32>,
    last_frame: Instant,
    last_title_update: Instant,
    last_metrics_update: Instant,
    frames_since_title: u32,
    last_frame_ms: f32,
    fps: f32,
    adapter_name: String,
    system: System,
    process_id: Option<sysinfo::Pid>,
    cpu_usage: f32,
    used_memory_bytes: u64,
    total_memory_bytes: u64,
    process_memory_bytes: u64,
    config: WorldConfig,
    terrain_mode: TerrainMode,
    terrain_seed: u32,
    mesh_mode: MeshingMode,
    save_root: PathBuf,
    chunk_store: ChunkStore,
    streamer: ChunkWorkerPool,
    stream_center: ChunkCoord,
    pending_chunks: HashSet<ChunkCoord>,
    desired_chunks: HashSet<ChunkCoord>,
    request_order: Vec<ChunkCoord>,
    stream_generation: u64,
    menu: Option<WorldSettingsMenu>,
    show_chunk_grid: bool,
    cursor_position: PhysicalPosition<f64>,
}

impl State {
    async fn new(display: OwnedDisplayHandle, window: Arc<Window>) -> Result<Self, Box<dyn Error>> {
        logging::info("Selecionando backend gráfico.");
        // No Windows, priorizamos DX12 para evitar um crash conhecido do
        // backend Vulkan 30.x durante request_device em algumas GPUs Intel UHD.
        // WGPU_BACKEND permite sobrescrever a escolha para diagnóstico (ex.: gl).
        let default_backends = if cfg!(target_os = "windows") {
            wgpu::Backends::DX12
        } else {
            wgpu::Backends::all()
        };
        let backends = wgpu::Backends::from_env().unwrap_or(default_backends);
        logging::info(format!("Backends habilitados: {backends:?}"));

        logging::info("Criando instância wgpu.");
        let instance_descriptor = wgpu::InstanceDescriptor {
            backends,
            ..wgpu::InstanceDescriptor::new_with_display_handle(Box::new(display))
        };
        let instance = wgpu::Instance::new(instance_descriptor);

        logging::info("Criando superfície de renderização.");
        let surface = instance.create_surface(window.clone())?;

        logging::info("Solicitando adaptador gráfico.");
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                ..Default::default()
            })
            .await?;
        let adapter_info = adapter.get_info();
        let adapter_name = adapter_info.name.clone();
        logging::info(format!(
            "Adaptador gráfico selecionado: {} ({:?}, {:?})",
            adapter_info.name, adapter_info.backend, adapter_info.device_type
        ));

        logging::info("Solicitando dispositivo e fila da GPU via adapter.request_device.");
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("teste-craicao-device"),
                ..Default::default()
            })
            .await?;
        logging::info("Dispositivo e fila da GPU criados com sucesso.");
        device.on_uncaptured_error(Arc::new(|error| {
            logging::error(format!("Erro wgpu não capturado: {error}"));
        }));

        logging::info("Consultando formatos de superfície.");
        let size = window.inner_size();
        let capabilities = surface.get_capabilities(&adapter);
        let surface_format = capabilities
            .formats
            .iter()
            .copied()
            .find(|format| format.is_srgb())
            .or_else(|| capabilities.formats.first().copied())
            .ok_or_else(|| {
                std::io::Error::other("O adaptador não disponibilizou um formato de superfície.")
            })?;

        logging::info(format!("Formato de superfície: {surface_format:?}."));
        logging::info("Criando renderer.");
        let mut renderer = Renderer::new(&device, surface_format, size.width, size.height);
        let save_root = world_save_root();
        let saved_settings = match load_world_settings(&save_root) {
            Ok(settings) => settings,
            Err(error) => {
                logging::error(format!(
                    "Configuração salva inválida; usando valores iniciais: {error}"
                ));
                None
            }
        };

        let (config, terrain_mode, terrain_seed, saved_center) =
            if let Some(settings) = saved_settings {
                logging::info("Configuração do mundo restaurada do disco.");
                (
                    settings.config,
                    settings.terrain_mode,
                    settings.terrain_seed,
                    Some(settings.center),
                )
            } else {
                let chunk_radius = std::env::var("CHUNK_RADIUS")
                    .ok()
                    .and_then(|value| value.parse::<i32>().ok())
                    .unwrap_or(4)
                    .clamp(0, MAX_CHUNK_RADIUS);
                (
                    WorldConfig {
                        chunk_radius,
                        ..WorldConfig::default()
                    },
                    TerrainMode::from_env(),
                    std::env::var("TERRAIN_SEED")
                        .ok()
                        .and_then(|value| value.parse::<u32>().ok())
                        .unwrap_or(2026),
                    None,
                )
            };
        let chunk_radius = config.chunk_radius;
        let mesh_mode = MeshingMode::from_env();
        logging::info(format!(
            "Algoritmo de malha selecionado: {}.",
            mesh_mode.as_str()
        ));
        logging::info(format!(
            "Modo de terreno: {}, seed {}.",
            terrain_mode.as_str(),
            terrain_seed
        ));
        let chunk_store = ChunkStore::new(&save_root, config, terrain_mode, terrain_seed);
        logging::info(format!(
            "Diretório de persistência de chunks: {}.",
            chunk_store.directory().display()
        ));
        logging::info(format!(
            "Gerando/restaurando mundo: raio {}, chunk {} e altura {}.",
            config.chunk_radius, config.chunk_size, config.layer_height
        ));
        let mut camera = OrbitCamera::default();
        if let Some(center) = saved_center {
            camera.center_on_chunk(center, config.chunk_size);
        }
        let stream_center = camera.target_chunk(config.chunk_size);
        let generation_started = Instant::now();
        let (world, restored_chunks, invalid_saved_chunks) = load_or_generate_region(
            config,
            stream_center,
            terrain_mode,
            terrain_seed,
            &chunk_store,
        );

        let zombie_count = std::env::var("ZOMBIE_COUNT")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(500)
            .min(MAX_ZOMBIES);
        let zombies = ZombieSimulation::new(&world, config, camera.target(), zombie_count);
        logging::info(format!(
            "Simulação de zumbis: {zombie_count} entidades; navegação por Flow Field."
        ));
        let generation_time = generation_started.elapsed();
        let world_chunk_count = world.chunk_count();
        logging::info(format!(
            "Chunks restaurados do disco: {restored_chunks}; arquivos inválidos ignorados: {invalid_saved_chunks}."
        ));
        logging::info(format!(
            "Mundo gerado: {world_chunk_count} chunks em {:.3} ms.",
            generation_time.as_secs_f64() * 1000.0
        ));

        logging::info("Construindo e enviando malhas dos chunks.");
        let meshing_started = Instant::now();
        let mut generated_triangles = 0usize;
        let mut mesh_cpu_bytes = 0usize;
        let mut upload_time = Duration::ZERO;
        for chunk in world.chunks() {
            let mesh = ChunkMesh::build_with_mode(chunk, &world, mesh_mode);
            generated_triangles += mesh.triangle_count();
            mesh_cpu_bytes += mesh.vertices.len() * std::mem::size_of::<crate::mesh::Vertex>()
                + mesh.indices.len() * std::mem::size_of::<u32>();
            let upload_started = Instant::now();
            renderer.upload_chunk(&device, &queue, chunk.coord(), &mesh);
            upload_time += upload_started.elapsed();
        }
        let meshing_time = meshing_started.elapsed().saturating_sub(upload_time);
        let world_cpu_bytes = world.memory_bytes();
        let borders_started = Instant::now();
        renderer.set_chunk_borders(&device, config, stream_center);
        let borders_time = borders_started.elapsed();
        logging::info(format!(
            "Grade de bordas dos chunks criada em {:.3} ms.",
            borders_time.as_secs_f64() * 1000.0
        ));

        logging::info("Inicializando coleta de métricas do sistema.");
        let mut system = System::new();
        system.refresh_cpu_usage();
        system.refresh_memory();
        let process_id = sysinfo::get_current_pid().ok();
        if let Some(pid) = process_id {
            system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
        }
        let cpu_usage = system.global_cpu_usage();
        let used_memory_bytes = system.used_memory();
        let total_memory_bytes = system.total_memory();
        let process_memory_bytes = process_id
            .and_then(|pid| system.process(pid).map(|process| process.memory()))
            .unwrap_or_default();

        let streamer = ChunkWorkerPool::new_default();
        logging::info(format!(
            "Pool de geração de chunks: {} workers.",
            streamer.worker_count()
        ));

        let mut state = Self {
            instance,
            window,
            surface,
            surface_format,
            device,
            queue,
            renderer,
            world,
            zombies,
            zombie_instances: Vec::with_capacity(zombie_count + 1),
            camera,
            input: InputState::default(),
            size,
            last_frame: Instant::now(),
            last_title_update: Instant::now(),
            last_metrics_update: Instant::now(),
            frames_since_title: 0,
            last_frame_ms: 0.0,
            fps: 0.0,
            adapter_name,
            system,
            process_id,
            cpu_usage,
            used_memory_bytes,
            total_memory_bytes,
            process_memory_bytes,
            config,
            terrain_mode,
            terrain_seed,
            mesh_mode,
            save_root,
            chunk_store,
            streamer,
            stream_center,
            pending_chunks: HashSet::new(),
            desired_chunks: Self::build_desired_chunks(config, stream_center),
            request_order: Self::build_chunk_request_order(config, stream_center),
            stream_generation: 0,
            menu: None,
            show_chunk_grid: true,
            cursor_position: PhysicalPosition::new(0.0, 0.0),
        };

        logging::info("Configurando superfície de renderização.");
        state.configure_surface();

        logging::info("--- Diagnóstico de inicialização ---");
        logging::info(format!("Raio configurado: {chunk_radius} chunks"));
        logging::info(format!("Chunks: {world_chunk_count}"));
        logging::info(format!(
            "Geração do mundo: {:.3} ms",
            generation_time.as_secs_f64() * 1000.0
        ));
        logging::info(format!(
            "Construção das malhas: {:.3} ms",
            meshing_time.as_secs_f64() * 1000.0
        ));
        logging::info(format!(
            "Upload das malhas (CPU): {:.3} ms",
            upload_time.as_secs_f64() * 1000.0
        ));
        logging::info(format!(
            "Blocos armazenados: {world_cpu_bytes} bytes (estimativa)"
        ));
        logging::info(format!("Malhas CPU: {mesh_cpu_bytes} bytes"));
        logging::info(format!(
            "Buffers GPU: {} bytes (estimativa)",
            state.renderer.gpu_memory_bytes()
        ));
        logging::info(format!("Triângulos: {generated_triangles}"));
        logging::info("-----------------------------------");

        state.update_window_title(0.0);
        logging::info("Inicialização concluída; janela pronta para renderizar.");
        Ok(state)
    }

    fn configure_surface(&self) {
        if self.size.width == 0 || self.size.height == 0 {
            logging::info("Configuração da superfície ignorada: janela com dimensão zero.");
            return;
        }

        logging::info(format!(
            "Configurando superfície: {}x{}.",
            self.size.width, self.size.height
        ));
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: self.surface_format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: self.size.width,
            height: self.size.height,
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };

        self.surface.configure(&self.device, &config);
    }

    fn resize(&mut self, new_size: PhysicalSize<u32>) {
        logging::info(format!(
            "Janela redimensionada: {}x{}.",
            new_size.width, new_size.height
        ));
        if new_size.width == 0 || new_size.height == 0 {
            self.size = new_size;
            return;
        }

        self.size = new_size;
        self.configure_surface();
        self.renderer
            .resize(&self.device, new_size.width, new_size.height);
    }

    fn zoom_from_scroll(&mut self, delta: MouseScrollDelta) {
        if self.menu.is_some() {
            return;
        }

        let amount = match delta {
            MouseScrollDelta::LineDelta(_, vertical) => vertical,
            MouseScrollDelta::PixelDelta(position) => (position.y as f32) / 50.0,
        };

        self.camera.zoom(amount);
    }

    fn refresh_system_metrics(&mut self, now: Instant) {
        if now.duration_since(self.last_metrics_update) < METRICS_REFRESH_INTERVAL {
            return;
        }

        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        if let Some(pid) = self.process_id {
            self.system
                .refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
            self.process_memory_bytes = self
                .system
                .process(pid)
                .map(|process| process.memory())
                .unwrap_or_default();
        }

        self.cpu_usage = self.system.global_cpu_usage();
        self.used_memory_bytes = self.system.used_memory();
        self.total_memory_bytes = self.system.total_memory();
        self.last_metrics_update = now;
    }

    fn hud_lines(&self) -> Vec<String> {
        let gib = 1024.0_f64.powi(3);
        let mib = 1024.0_f64.powi(2);
        let adapter_name: String = self.adapter_name.chars().take(25).collect();

        let mut lines = vec![
            format!(
                "FPS {:5.1} | FRAME {:5.2} MS | CPU {:4.1}% | RAM SYS {:.1}/{:.1} GIB | APP {:.1} MIB",
                self.fps,
                self.last_frame_ms,
                self.cpu_usage,
                self.used_memory_bytes as f64 / gib,
                self.total_memory_bytes as f64 / gib,
                self.process_memory_bytes as f64 / mib,
            ),
            format!(
                "GPU {} | GPU UTIL N/A | GPU MESH {:.1} MIB EST | WORLD {:.1} MIB EST | CHUNKS {} | DRAWS {} | TRIANGLES {}",
                adapter_name,
                self.renderer.gpu_memory_bytes() as f64 / mib,
                self.world.memory_bytes() as f64 / mib,
                self.world.chunk_count(),
                self.renderer.chunk_count(),
                self.renderer.triangle_count(),
            ),
            format!(
                "STREAM CENTER {},{} | PENDING {} | WORKERS {}",
                self.stream_center.x,
                self.stream_center.z,
                self.pending_chunks.len(),
                self.streamer.worker_count(),
            ),
            format!(
                "ZOMBIES {} | PATHFINDING FLOW FIELD | MOVEMENT {:.1} BLOCKS/S",
                self.zombies.count(),
                3.0
            ),
        ];

        if self.menu.is_some() {
            lines.push("SIMULACAO PAUSADA - ESC RETOMA".to_owned());
        }

        lines
    }

    fn open_menu(&mut self) {
        self.input.clear();
        self.menu = Some(WorldSettingsMenu::from_config(
            self.config,
            self.zombies.count(),
        ));
        self.last_frame = Instant::now();
        logging::info("Simulacao pausada; menu de configuracao aberto.");
    }

    fn close_menu(&mut self) {
        self.menu = None;
        self.input.clear();
        self.last_frame = Instant::now();
        logging::info("Menu fechado; simulacao retomada.");
    }

    fn handle_menu_key(&mut self, code: KeyCode, text: Option<&str>) {
        match code {
            KeyCode::Tab => {
                if let Some(menu) = self.menu.as_mut() {
                    menu.focus_next();
                }
            }
            KeyCode::Backspace => {
                if let Some(menu) = self.menu.as_mut() {
                    menu.backspace();
                }
            }
            KeyCode::Delete => {
                if let Some(menu) = self.menu.as_mut() {
                    menu.clear_focused_value();
                }
            }
            KeyCode::Enter | KeyCode::NumpadEnter => self.apply_menu_settings(),
            _ => {
                if let (Some(menu), Some(text)) = (self.menu.as_mut(), text) {
                    menu.append_digits(text);
                }
            }
        }
    }

    fn handle_menu_click(&mut self, target: Option<MenuTarget>) {
        match target {
            Some(MenuTarget::Field(index)) => {
                if let Some(menu) = self.menu.as_mut() {
                    menu.focused_field = index;
                    menu.select_all = true;
                    menu.error = None;
                }
            }
            Some(MenuTarget::ToggleGrid) => {
                self.show_chunk_grid = !self.show_chunk_grid;
                self.renderer
                    .set_chunk_borders_visible(self.show_chunk_grid);
                logging::info(format!(
                    "Grade de chunks {}.",
                    if self.show_chunk_grid {
                        "ativada"
                    } else {
                        "desativada"
                    }
                ));
            }
            Some(MenuTarget::Apply) => self.apply_menu_settings(),
            Some(MenuTarget::Cancel) => self.close_menu(),
            None => {}
        }
    }

    fn apply_menu_settings(&mut self) {
        let Some(menu) = self.menu.as_ref() else {
            return;
        };

        let config = match menu.parse_config() {
            Ok(config) => config,
            Err(error) => {
                if let Some(menu) = self.menu.as_mut() {
                    menu.error = Some(error);
                }
                return;
            }
        };
        if let Err(error) = config.validate() {
            if let Some(menu) = self.menu.as_mut() {
                menu.error = Some(error);
            }
            return;
        }
        let zombie_count = match menu.parse_zombie_count() {
            Ok(count) => count,
            Err(error) => {
                if let Some(menu) = self.menu.as_mut() {
                    menu.error = Some(error);
                }
                return;
            }
        };

        let world_changed = config != self.config;
        let zombies_changed = zombie_count != self.zombies.count();

        if world_changed {
            logging::info(format!(
                "Reconstruindo mundo: raio {}, chunk {}, altura {}, malha {}.",
                config.chunk_radius,
                config.chunk_size,
                config.layer_height,
                self.mesh_mode.as_str()
            ));

            self.save_loaded_chunks();
            self.stream_generation = self.stream_generation.wrapping_add(1);
            self.streamer.cancel_pending();
            self.pending_chunks.clear();

            self.renderer.clear_chunks();
            let old_world = std::mem::replace(&mut self.world, World::empty(config));
            drop(old_world);

            self.stream_center = self.camera.target_chunk(config.chunk_size);
            self.desired_chunks = Self::build_desired_chunks(config, self.stream_center);
            self.request_order = Self::build_chunk_request_order(config, self.stream_center);
            self.chunk_store = ChunkStore::new(
                &self.save_root,
                config,
                self.terrain_mode,
                self.terrain_seed,
            );

            let generation_started = Instant::now();
            let (new_world, restored_chunks, invalid_saved_chunks) = load_or_generate_region(
                config,
                self.stream_center,
                self.terrain_mode,
                self.terrain_seed,
                &self.chunk_store,
            );
            self.world = new_world;
            let generation_time = generation_started.elapsed();
            logging::info(format!(
                "Após reconfiguração: {restored_chunks} chunks restaurados; {invalid_saved_chunks} arquivos inválidos ignorados."
            ));

            let meshing_started = Instant::now();
            let mut triangles = 0usize;
            let mut mesh_cpu_bytes = 0usize;
            let mut upload_time = Duration::ZERO;

            for chunk in self.world.chunks() {
                let mesh = ChunkMesh::build_with_mode(chunk, &self.world, self.mesh_mode);
                triangles += mesh.triangle_count();
                mesh_cpu_bytes += mesh.vertices.len() * std::mem::size_of::<crate::mesh::Vertex>()
                    + mesh.indices.len() * std::mem::size_of::<u32>();

                let upload_started = Instant::now();
                self.renderer
                    .upload_chunk(&self.device, &self.queue, chunk.coord(), &mesh);
                upload_time += upload_started.elapsed();
            }

            let meshing_time = meshing_started.elapsed().saturating_sub(upload_time);
            let borders_started = Instant::now();
            self.renderer
                .set_chunk_borders(&self.device, config, self.stream_center);
            self.renderer
                .set_chunk_borders_visible(self.show_chunk_grid);
            let borders_time = borders_started.elapsed();
            self.config = config;
            self.save_world_settings();

            logging::info(format!(
                "Grade de bordas reconstruída em {:.2} ms.",
                borders_time.as_secs_f64() * 1000.0
            ));
            logging::info(format!(
                "Novo mundo pronto: {} chunks; geração {:.2} ms; malhas {:.2} ms; upload {:.2} ms; {} triângulos; malhas CPU {} bytes; buffers GPU {} bytes.",
                self.world.chunk_count(),
                generation_time.as_secs_f64() * 1000.0,
                meshing_time.as_secs_f64() * 1000.0,
                upload_time.as_secs_f64() * 1000.0,
                triangles,
                mesh_cpu_bytes,
                self.renderer.gpu_memory_bytes(),
            ));
        }

        if world_changed || zombies_changed {
            let spawn_started = Instant::now();
            self.zombies =
                ZombieSimulation::new(&self.world, self.config, self.camera.target(), zombie_count);
            self.zombie_instances = Vec::with_capacity(zombie_count + 1);
            self.zombies
                .build_render_instances(&mut self.zombie_instances);
            append_player_instance(
                &self.world,
                self.camera.target(),
                &mut self.zombie_instances,
            );
            self.renderer
                .update_zombies(&self.device, &self.queue, &self.zombie_instances);
            logging::info(format!(
                "População recriada: {zombie_count} zumbis; entidades antigas descartadas; spawn e campo inicial em {:.2} ms.",
                spawn_started.elapsed().as_secs_f64() * 1000.0
            ));
        }

        if let Some(menu) = self.menu.as_mut() {
            *menu = WorldSettingsMenu::from_config(self.config, zombie_count);
        }

        self.update_window_title(self.fps);
        self.window.request_redraw();
    }

    fn save_world_settings(&self) {
        let settings = WorldSettingsSnapshot {
            config: self.config,
            terrain_mode: self.terrain_mode,
            terrain_seed: self.terrain_seed,
            center: self.stream_center,
        };
        if let Err(error) = save_world_settings(&self.save_root, settings) {
            logging::error(format!("Falha ao salvar configurações do mundo: {error}"));
        }
    }

    fn save_loaded_chunks(&self) {
        let mut saved = 0usize;
        let mut failures = 0usize;
        for chunk in self.world.chunks() {
            match self.chunk_store.save_chunk(chunk) {
                Ok(()) => saved += 1,
                Err(error) => {
                    failures += 1;
                    logging::error(format!(
                        "Falha ao salvar chunk {:?}: {error}",
                        chunk.coord()
                    ));
                }
            }
        }
        logging::info(format!(
            "Persistência concluída: {saved} chunks salvos; {failures} falhas."
        ));
        self.save_world_settings();
    }

    fn build_desired_chunks(config: WorldConfig, center: ChunkCoord) -> HashSet<ChunkCoord> {
        let mut desired = HashSet::with_capacity(config.total_chunk_count() as usize);
        for y in 0..config.vertical_chunk_count() as i32 {
            for z in center.z - config.chunk_radius..=center.z + config.chunk_radius {
                for x in center.x - config.chunk_radius..=center.x + config.chunk_radius {
                    desired.insert(ChunkCoord::new(x, y, z));
                }
            }
        }
        desired
    }

    /// Cria a ordem de solicitação uma vez por região, não a cada quadro.
    /// Chunks próximos ao centro são gerados primeiro; empates têm ordem estável.
    fn build_chunk_request_order(config: WorldConfig, center: ChunkCoord) -> Vec<ChunkCoord> {
        let mut order = Vec::with_capacity(config.total_chunk_count() as usize);
        for y in 0..config.vertical_chunk_count() as i32 {
            for z in center.z - config.chunk_radius..=center.z + config.chunk_radius {
                for x in center.x - config.chunk_radius..=center.x + config.chunk_radius {
                    order.push(ChunkCoord::new(x, y, z));
                }
            }
        }

        order.sort_unstable_by_key(|coord| {
            let dx = i64::from(coord.x) - i64::from(center.x);
            let dz = i64::from(coord.z) - i64::from(center.z);
            (dx * dx + dz * dz, coord.y, coord.z, coord.x)
        });
        order
    }

    fn update_chunk_streaming(&mut self) {
        let center = self.camera.target_chunk(self.config.chunk_size);
        if center != self.stream_center {
            self.stream_center = center;
            self.stream_generation = self.stream_generation.wrapping_add(1);
            self.streamer.cancel_pending();
            self.pending_chunks.clear();
            self.desired_chunks = Self::build_desired_chunks(self.config, center);
            self.request_order = Self::build_chunk_request_order(self.config, center);
            self.renderer
                .set_chunk_borders(&self.device, self.config, center);
        }

        let to_unload: Vec<ChunkCoord> = self
            .world
            .chunks()
            .map(|chunk| chunk.coord())
            .filter(|coord| !self.desired_chunks.contains(coord))
            .collect();
        let mut dirty = HashSet::new();

        for coord in to_unload {
            if let Some(chunk) = self.world.remove_chunk(coord) {
                match self.streamer.request_save(self.chunk_store.clone(), chunk) {
                    Ok(()) => {}
                    Err(chunk) => {
                        if let Err(error) = self.chunk_store.save_chunk(&chunk) {
                            logging::error(format!(
                                "Falha ao salvar chunk {:?}: {error}",
                                chunk.coord()
                            ));
                        }
                    }
                }
            }
            self.renderer.remove_chunk(coord);
            Self::add_chunk_and_neighbors(coord, &mut dirty);
        }

        // A lista já foi ordenada quando a região ativa mudou.
        for coord in self.request_order.iter().copied() {
            if self.world.get_chunk(coord).is_none() && !self.pending_chunks.contains(&coord) {
                if self.streamer.request(
                    self.config,
                    coord,
                    self.terrain_mode,
                    self.terrain_seed,
                    self.stream_generation,
                    self.chunk_store.clone(),
                ) {
                    self.pending_chunks.insert(coord);
                }
            }
        }

        // Limita o trabalho de aceitação e remalhagem por quadro para evitar picos.
        for _ in 0..8 {
            let Some(result) = self.streamer.try_recv() else {
                break;
            };
            if result.generation != self.stream_generation {
                continue;
            }

            let coord = result.chunk.coord();
            self.pending_chunks.remove(&coord);
            if !self.desired_chunks.contains(&coord) {
                continue;
            }

            self.world.insert_chunk(result.chunk);
            Self::add_chunk_and_neighbors(coord, &mut dirty);
        }

        for coord in dirty {
            self.renderer.remove_chunk(coord);
            if let Some(chunk) = self.world.get_chunk(coord) {
                let mesh = ChunkMesh::build_with_mode(chunk, &self.world, self.mesh_mode);
                self.renderer
                    .upload_chunk(&self.device, &self.queue, coord, &mesh);
            }
        }
    }

    fn add_chunk_and_neighbors(coord: ChunkCoord, dirty: &mut HashSet<ChunkCoord>) {
        dirty.insert(coord);
        dirty.insert(ChunkCoord::new(coord.x - 1, coord.y, coord.z));
        dirty.insert(ChunkCoord::new(coord.x + 1, coord.y, coord.z));
        dirty.insert(ChunkCoord::new(coord.x, coord.y - 1, coord.z));
        dirty.insert(ChunkCoord::new(coord.x, coord.y + 1, coord.z));
        dirty.insert(ChunkCoord::new(coord.x, coord.y, coord.z - 1));
        dirty.insert(ChunkCoord::new(coord.x, coord.y, coord.z + 1));
    }

    fn update_and_render(&mut self) {
        let now = Instant::now();
        let delta_seconds = now
            .duration_since(self.last_frame)
            .as_secs_f32()
            .clamp(0.0, 0.05);
        self.last_frame = now;
        self.last_frame_ms = delta_seconds * 1_000.0;

        if self.menu.is_none() {
            self.camera.update(&self.input, delta_seconds);
            self.update_chunk_streaming();
            self.zombies.update(
                &self.world,
                self.config,
                self.camera.target(),
                delta_seconds,
            );
            self.zombies
                .build_render_instances(&mut self.zombie_instances);
            append_player_instance(
                &self.world,
                self.camera.target(),
                &mut self.zombie_instances,
            );
            self.renderer
                .update_zombies(&self.device, &self.queue, &self.zombie_instances);
        }
        self.refresh_system_metrics(now);
        self.frames_since_title += 1;

        if now.duration_since(self.last_title_update) >= Duration::from_millis(500) {
            let elapsed = now
                .duration_since(self.last_title_update)
                .as_secs_f32()
                .max(0.001);
            self.fps = self.frames_since_title as f32 / elapsed;
            self.update_window_title(self.fps);
            self.frames_since_title = 0;
            self.last_title_update = now;
        }

        self.render();
    }

    fn update_window_title(&mut self, fps: f32) {
        let title = window_title(
            fps,
            self.last_frame_ms,
            self.world.chunk_count(),
            self.renderer.triangle_count(),
        );
        self.window.set_title(&title);
    }

    fn render(&mut self) {
        let surface_texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture) => texture,
            wgpu::CurrentSurfaceTexture::Occluded | wgpu::CurrentSurfaceTexture::Timeout => return,
            wgpu::CurrentSurfaceTexture::Suboptimal(texture) => {
                drop(texture);
                self.configure_surface();
                return;
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.configure_surface();
                return;
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                panic!("Erro de validação da superfície wgpu.");
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                logging::error("Superfície perdida; tentando recriá-la.");
                self.surface = self
                    .instance
                    .create_surface(self.window.clone())
                    .expect("Não foi possível recriar a superfície wgpu.");
                self.configure_surface();
                return;
            }
        };

        let target_view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let view_projection = self
            .camera
            .view_projection(self.size.width, self.size.height);
        let hud_lines = self.hud_lines();
        let menu_visual = self
            .menu
            .as_ref()
            .map(|menu| menu.visual(self.show_chunk_grid));

        self.renderer.draw(
            &self.device,
            &self.queue,
            &target_view,
            surface_texture,
            &self.window,
            view_projection,
            &hud_lines,
            menu_visual.as_ref(),
            self.window.scale_factor() as f32,
        );
    }
}

#[derive(Default)]
pub struct App {
    state: Option<State>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }

        logging::info("Evento resumed recebido; criando janela.");
        let window = Arc::new(
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_title("Teste_craicao - mundo em chunks")
                        .with_inner_size(PhysicalSize::new(1440, 900)),
                )
                .expect("Não foi possível criar a janela."),
        );
        logging::info("Janela criada; iniciando inicialização gráfica.");

        match pollster::block_on(State::new(event_loop.owned_display_handle(), window)) {
            Ok(state) => {
                logging::info("Estado gráfico criado com sucesso.");
                state.window.request_redraw();
                self.state = Some(state);
            }
            Err(error) => {
                logging::error(format!("Falha ao inicializar o protótipo: {error}"));
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(state) = self.state.as_mut() else {
            return;
        };

        if state.window.id() != window_id {
            return;
        }

        match event {
            WindowEvent::CloseRequested => {
                logging::info("Solicitação de fechamento recebida pela janela.");
                state.stream_generation = state.stream_generation.wrapping_add(1);
                state.streamer.cancel_pending();
                state.pending_chunks.clear();
                state.save_loaded_chunks();
                event_loop.exit();
            }
            WindowEvent::Resized(size) => state.resize(size),
            WindowEvent::RedrawRequested => {
                state.update_and_render();
                state.window.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    let pressed = event.state == ElementState::Pressed;

                    if code == KeyCode::Escape && pressed && !event.repeat {
                        if state.menu.is_some() {
                            state.close_menu();
                        } else {
                            state.open_menu();
                        }
                        state.window.request_redraw();
                    } else if state.menu.is_some() {
                        if pressed {
                            state.handle_menu_key(code, event.text.as_deref());
                            state.window.request_redraw();
                        }
                    } else {
                        state.input.set_key(code, pressed);
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                state.cursor_position = position;
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if state.menu.is_some() {
                    let size = state.window.inner_size();
                    let target = menu_hit_test(
                        size.width,
                        size.height,
                        state.window.scale_factor() as f32,
                        state.cursor_position.x,
                        state.cursor_position.y,
                    );
                    state.handle_menu_click(target);
                    state.window.request_redraw();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => state.zoom_from_scroll(delta),
            WindowEvent::Focused(false) => state.input.clear(),
            _ => {}
        }
    }
}

fn world_save_root() -> PathBuf {
    if let Some(path) = std::env::var_os("WORLD_SAVE_DIR") {
        return PathBuf::from(path);
    }

    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(|parent| parent.join("world_chunks")))
        .unwrap_or_else(|| PathBuf::from("world_chunks"))
}

fn load_or_generate_region(
    config: WorldConfig,
    center: ChunkCoord,
    terrain_mode: TerrainMode,
    terrain_seed: u32,
    store: &ChunkStore,
) -> (World, usize, usize) {
    let mut world = World::with_config(config.total_chunk_count() as usize, config);
    let mut restored = 0usize;
    let mut invalid = 0usize;

    for y in 0..config.vertical_chunk_count() as i32 {
        for z in center.z - config.chunk_radius..=center.z + config.chunk_radius {
            for x in center.x - config.chunk_radius..=center.x + config.chunk_radius {
                let coord = ChunkCoord::new(x, y, z);
                let chunk = match store.load_chunk(config, coord) {
                    Ok(Some(chunk)) => {
                        restored += 1;
                        chunk
                    }
                    Ok(None) => generate_chunk(config, coord, terrain_mode, terrain_seed),
                    Err(error) => {
                        invalid += 1;
                        logging::error(format!(
                            "Cache de chunk {:?} inválido: {error}. Regenerando.",
                            coord
                        ));
                        generate_chunk(config, coord, terrain_mode, terrain_seed)
                    }
                };
                world.insert_chunk(chunk);
            }
        }
    }

    (world, restored, invalid)
}
