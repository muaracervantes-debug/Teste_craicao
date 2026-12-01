mod app;
mod benchmark;
mod debug;
mod logging;
mod mesh;
mod renderer;
mod world;

use winit::event_loop::{ControlFlow, EventLoop};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let benchmark_mode = arguments.iter().find(|argument| {
        matches!(
            argument.as_str(),
            "--benchmark"
                | "--benchmark-partial-update"
                | "--benchmark-boundary-update"
                | "--benchmark-parallel"
                | "--benchmark-gpu"
                | "--benchmark-all"
        )
    });

    if let Some(mode) = benchmark_mode {
        let repeats = std::env::var("BENCHMARK_REPEATS")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(3)
            .clamp(1, 20);

        match mode.as_str() {
            "--benchmark" => benchmark::run(repeats),
            "--benchmark-partial-update" => benchmark::run_partial_update(repeats),
            "--benchmark-boundary-update" => benchmark::run_boundary_update(repeats),
            "--benchmark-parallel" => benchmark::run_parallel(repeats),
            "--benchmark-gpu" => benchmark::run_gpu(repeats),
            "--benchmark-all" => benchmark::run_all(repeats),
            _ => unreachable!("Modo de benchmark filtrado anteriormente."),
        }
        return;
    }

    match logging::init() {
        Ok(path) => logging::info(format!("Arquivo de log: {}", path.display())),
        Err(error) => eprintln!("Não foi possível criar o arquivo de log: {error}"),
    }

    logging::info("Criando o event loop.");
    let event_loop = match EventLoop::new() {
        Ok(event_loop) => event_loop,
        Err(error) => {
            logging::error(format!("Falha ao criar o event loop: {error}"));
            return;
        }
    };
    event_loop.set_control_flow(ControlFlow::Poll);

    logging::info("Criando a aplicação.");
    let mut app = app::App::default();
    logging::info("Iniciando o event loop da janela.");
    if let Err(error) = event_loop.run_app(&mut app) {
        logging::error(format!("O event loop terminou com erro: {error}"));
    }
    logging::info("Aplicação encerrada.");
}
