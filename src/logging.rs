use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

static LOG_FILE: OnceLock<Mutex<File>> = OnceLock::new();

/// Cria o arquivo de log ao lado do executável e instala um registrador de panics.
pub fn init() -> io::Result<PathBuf> {
    let executable = std::env::current_exe()?;
    let directory = executable
        .parent()
        .ok_or_else(|| io::Error::other("Não foi possível determinar a pasta do executável."))?;
    let path = directory.join("teste_craicao.log");
    let file = OpenOptions::new().create(true).append(true).open(&path)?;

    LOG_FILE
        .set(Mutex::new(file))
        .map_err(|_| io::Error::other("O sistema de log já foi inicializado."))?;

    info("============================================================");
    info("INÍCIO DA EXECUÇÃO");
    info(format!("Executável: {}", executable.display()));
    info(format!(
        "Diretório atual: {}",
        std::env::current_dir()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|error| format!("<indisponível: {error}>"))
    ));
    info(format!(
        "Argumentos: {:?}",
        std::env::args().collect::<Vec<_>>()
    ));

    std::panic::set_hook(Box::new(|panic_info| {
        error(format!("PANIC: {panic_info}"));
        error(format!(
            "Backtrace:\n{}",
            std::backtrace::Backtrace::force_capture()
        ));
    }));

    info("Registrador de panics instalado.");
    Ok(path)
}

/// Registra uma mensagem com horário e força a gravação no disco.
pub fn info(message: impl AsRef<str>) {
    write_line("INFO", message.as_ref());
}

/// Registra uma falha com horário e força a gravação no disco.
pub fn error(message: impl AsRef<str>) {
    write_line("ERRO", message.as_ref());
}

fn write_line(level: &str, message: &str) {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64())
        .unwrap_or_default();

    let line = format!("[{elapsed:.3}] [{level}] {message}");
    if let Some(file) = LOG_FILE.get() {
        match file.lock() {
            Ok(mut file) => {
                let _ = writeln!(file, "{line}");
                let _ = file.flush();
            }
            Err(_) => {
                eprintln!("{line}");
            }
        }
    } else {
        eprintln!("{line}");
    }
}
