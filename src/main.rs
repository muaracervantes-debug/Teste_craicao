mod app;
mod benchmark;
mod debug;
mod logging;
mod mesh;
mod renderer;
mod world;
mod zombies;

use winit::event_loop::{ControlFlow, EventLoop};

const DEFAULT_BENCHMARK_REPEATS: usize = 3;
const MAX_BENCHMARK_REPEATS: usize = 1000;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    // Modo interno usado para medir cada algoritmo em um processo limpo.
    if arguments
        .first()
        .is_some_and(|argument| argument == "--benchmark-memory-worker")
    {
        if let Err(error) = benchmark::run_memory_worker(&arguments[1..]) {
            eprintln!("[benchmark-memory-worker] falha: {error}");
            std::process::exit(1);
        }
        return;
    }

    let benchmark_mode = arguments.iter().find(|argument| {
        matches!(
            argument.as_str(),
            "--benchmark"
                | "--benchmark-partial-update"
                | "--benchmark-boundary-update"
                | "--benchmark-multi-chunk-update"
                | "--benchmark-parallel"
                | "--benchmark-parallel-world"
                | "--benchmark-terrain-profiles"
                | "--benchmark-build-destroy"
                | "--benchmark-streaming"
                | "--benchmark-rendering"
                | "--benchmark-stability"
                | "--benchmark-memory"
                | "--benchmark-gpu"
                | "--benchmark-zombies"
                | "--benchmark-zombie-grid"
                | "--benchmark-zombie-crowd"
                | "--benchmark-all"
        )
    });

    if let Some(mode) = benchmark_mode {
        let (repeats, source) = match parse_benchmark_repeats(&arguments) {
            Ok(value) => value,
            Err(error) => {
                eprintln!("[benchmark] {error}");
                std::process::exit(2);
            }
        };

        eprintln!("[benchmark] quantidade de repetições: {repeats} (origem: {source})");

        let result = match mode.as_str() {
            "--benchmark" => benchmark::run(repeats),
            "--benchmark-partial-update" => benchmark::run_partial_update(repeats),
            "--benchmark-boundary-update" => benchmark::run_boundary_update(repeats),
            "--benchmark-multi-chunk-update" => benchmark::run_multi_chunk_update(repeats),
            "--benchmark-parallel" => benchmark::run_parallel(repeats),
            "--benchmark-parallel-world" => benchmark::run_parallel_world(repeats),
            "--benchmark-terrain-profiles" => benchmark::run_terrain_profiles(repeats),
            "--benchmark-build-destroy" => benchmark::run_build_destroy(repeats),
            "--benchmark-streaming" => benchmark::run_streaming(repeats),
            "--benchmark-rendering" => benchmark::run_rendering(repeats),
            "--benchmark-stability" => benchmark::run_stability(),
            "--benchmark-memory" => benchmark::run_memory(repeats),
            "--benchmark-gpu" => benchmark::run_gpu(repeats),
            "--benchmark-zombies" => benchmark::run_zombies(repeats),
            "--benchmark-zombie-grid" => benchmark::run_zombie_grid(repeats),
            "--benchmark-zombie-crowd" => benchmark::run_zombie_crowd(repeats),
            "--benchmark-all" => benchmark::run_all(repeats),
            _ => unreachable!("Modo de benchmark filtrado anteriormente."),
        };

        if let Err(error) = result {
            eprintln!("[benchmark] falha em {mode}: {error}");
            std::process::exit(1);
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

fn parse_benchmark_repeats(arguments: &[String]) -> Result<(usize, String), String> {
    let mut cli_value = None;
    let mut index = 0;

    while index < arguments.len() {
        let argument = &arguments[index];

        if argument == "--repeats" {
            if cli_value.is_some() {
                return Err("A opção --repeats foi informada mais de uma vez.".to_owned());
            }

            index += 1;
            let value = arguments
                .get(index)
                .ok_or_else(|| "Falta o número depois de --repeats.".to_owned())?;
            cli_value = Some(value.as_str());
        } else if let Some(value) = argument.strip_prefix("--repeats=") {
            if cli_value.is_some() {
                return Err("A opção --repeats foi informada mais de uma vez.".to_owned());
            }
            cli_value = Some(value);
        }

        index += 1;
    }

    let (raw_value, source) = if let Some(value) = cli_value {
        (value.to_owned(), "argumento --repeats")
    } else {
        match std::env::var("BENCHMARK_REPEATS") {
            Ok(value) => (value, "variável BENCHMARK_REPEATS"),
            Err(std::env::VarError::NotPresent) => {
                return Ok((DEFAULT_BENCHMARK_REPEATS, "padrão do programa".to_owned()));
            }
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err("BENCHMARK_REPEATS contém um valor que não é texto válido.".to_owned());
            }
        }
    };

    let repeats = raw_value.parse::<usize>().map_err(|_| {
        format!(
            "Valor inválido para {source}: '{raw_value}'. Informe um inteiro entre 1 e {MAX_BENCHMARK_REPEATS}."
        )
    })?;

    if !(1..=MAX_BENCHMARK_REPEATS).contains(&repeats) {
        return Err(format!(
            "Quantidade de repetições fora do limite: {repeats}. Informe um valor entre 1 e {MAX_BENCHMARK_REPEATS}."
        ));
    }

    Ok((repeats, source.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_repetition_count_from_cli_argument() {
        let arguments = vec![
            "--benchmark-all".to_owned(),
            "--repeats".to_owned(),
            "20".to_owned(),
        ];

        assert_eq!(
            parse_benchmark_repeats(&arguments).unwrap(),
            (20, "argumento --repeats".to_owned())
        );
    }

    #[test]
    fn parses_repetition_count_from_equals_syntax() {
        let arguments = vec!["--repeats=7".to_owned()];

        assert_eq!(
            parse_benchmark_repeats(&arguments).unwrap(),
            (7, "argumento --repeats".to_owned())
        );
    }

    #[test]
    fn rejects_zero_repetitions() {
        let arguments = vec!["--repeats".to_owned(), "0".to_owned()];

        assert!(parse_benchmark_repeats(&arguments).is_err());
    }

    #[test]
    fn rejects_repetition_count_above_limit() {
        let arguments = vec!["--repeats=1001".to_owned()];

        assert!(parse_benchmark_repeats(&arguments).is_err());
    }
}
