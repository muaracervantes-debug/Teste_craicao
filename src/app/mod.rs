mod input;

pub use input::InputState;

use std::{
    error::Error,
    sync::Arc,
    time::{Duration, Instant},
};

use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{ElementState, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, OwnedDisplayHandle},
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

use crate::{
    debug::window_title,
    logging,
    mesh::ChunkMesh,
    renderer::{OrbitCamera, Renderer},
    world::{World, generate_flat_world},
};

const INITIAL_CHUNK_RADIUS: i32 = 4;

struct State {
    instance: wgpu::Instance,
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    surface_format: wgpu::TextureFormat,
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    world: World,
    camera: OrbitCamera,
    input: InputState,
    size: PhysicalSize<u32>,
    last_frame: Instant,
    last_title_update: Instant,
    frames_since_title: u32,
    last_frame_ms: f32,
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
        let chunk_radius = std::env::var("CHUNK_RADIUS")
            .ok()
            .and_then(|value| value.parse::<i32>().ok())
            .unwrap_or(INITIAL_CHUNK_RADIUS)
            .clamp(0, 32);
        logging::info(format!("Gerando mundo; raio de chunks: {chunk_radius}."));
        let generation_started = Instant::now();
        let world = generate_flat_world(chunk_radius);
        let generation_time = generation_started.elapsed();
        let world_chunk_count = world.chunk_count();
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
            let mesh = ChunkMesh::build(chunk, &world);
            generated_triangles += mesh.triangle_count();
            mesh_cpu_bytes += mesh.vertices.len() * std::mem::size_of::<crate::mesh::Vertex>()
                + mesh.indices.len() * std::mem::size_of::<u32>();
            let upload_started = Instant::now();
            renderer.upload_chunk(&device, chunk.coord(), &mesh);
            upload_time += upload_started.elapsed();
        }
        let meshing_time = meshing_started.elapsed().saturating_sub(upload_time);
        let world_cpu_bytes = world.memory_bytes();

        let mut state = Self {
            instance,
            window,
            surface,
            surface_format,
            device,
            queue,
            renderer,
            world,
            camera: OrbitCamera::default(),
            input: InputState::default(),
            size,
            last_frame: Instant::now(),
            last_title_update: Instant::now(),
            frames_since_title: 0,
            last_frame_ms: 0.0,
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
        let amount = match delta {
            MouseScrollDelta::LineDelta(_, vertical) => vertical,
            MouseScrollDelta::PixelDelta(position) => (position.y as f32) / 50.0,
        };

        self.camera.zoom(amount);
    }

    fn update_and_render(&mut self) {
        let now = Instant::now();
        let delta_seconds = now
            .duration_since(self.last_frame)
            .as_secs_f32()
            .clamp(0.0, 0.05);
        self.last_frame = now;
        self.last_frame_ms = delta_seconds * 1_000.0;

        self.camera.update(&self.input, delta_seconds);
        self.frames_since_title += 1;

        if now.duration_since(self.last_title_update) >= Duration::from_millis(500) {
            let elapsed = now
                .duration_since(self.last_title_update)
                .as_secs_f32()
                .max(0.001);
            let fps = self.frames_since_title as f32 / elapsed;
            self.update_window_title(fps);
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

        self.renderer.draw(
            &self.device,
            &self.queue,
            &target_view,
            surface_texture,
            &self.window,
            view_projection,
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
                        .with_title("Teste_craicao — mundo em chunks")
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
                    state.input.set_key(code, pressed);

                    if code == KeyCode::Escape && pressed {
                        logging::info("Tecla Escape pressionada; encerrando aplicação.");
                        event_loop.exit();
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => state.zoom_from_scroll(delta),
            WindowEvent::Focused(false) => state.input.clear(),
            _ => {}
        }
    }
}
