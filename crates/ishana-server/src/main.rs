use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
#[cfg(unix)]
use ishana_server::KeyControl;
use ishana_server::{Config, LogFormat, LogLevel, Logs, Server, new_key};
use tokio::signal;
use tracing::level_filters::LevelFilter;
#[cfg(unix)]
use tracing::{error, info, warn};

/// Threads hand each other a lot of memory here, and system allocators are slow
/// at that. With the one in musl, the server is several times slower.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// The Ishana realtime database server.
#[derive(Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Arguments {
    #[command(subcommand)]
    command: Option<Command>,
    /// The config file. Without one, the server uses its defaults.
    #[arg(long, value_name = "FILE")]
    config: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Command {
    /// Make a new access key, and print it with its lines for the config file.
    NewKey {
        /// What to call the key in the config file and the logs, such as "web".
        #[arg(value_parser = clap::builder::NonEmptyStringValueParser::new())]
        name: String,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Arguments::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(arguments: Arguments) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(Command::NewKey { name }) = arguments.command {
        print!("{}", new_key(&name)?);
        return Ok(());
    }
    let config = match &arguments.config {
        Some(path) => Config::read(path)?,
        None => Config::default(),
    };
    start_logs(config.logs);
    // Listen for the signal before saying that the server is ready.
    let stop = stop_signal()?;
    let server = Server::bind(&config).await?;
    #[cfg(unix)]
    if let (Some(path), false) = (arguments.config, config.keys.is_open()) {
        let signals = signal::unix::signal(signal::unix::SignalKind::hangup())?;
        tokio::spawn(reload_keys(signals, server.key_control(), path, config));
    }
    server.run(stop).await?;
    Ok(())
}

fn start_logs(logs: Logs) {
    let level = match logs.level {
        LogLevel::Error => LevelFilter::ERROR,
        LogLevel::Warn => LevelFilter::WARN,
        LogLevel::Info => LevelFilter::INFO,
        LogLevel::Debug => LevelFilter::DEBUG,
    };
    let builder = tracing_subscriber::fmt()
        .with_max_level(level)
        .with_ansi(std::io::stderr().is_terminal())
        .with_writer(std::io::stderr);
    match logs.format {
        LogFormat::Text => builder.with_target(false).init(),
        LogFormat::Json => builder.json().init(),
    }
}

/// Reads the access keys again after each hangup signal. If anything is wrong
/// with the file, the old keys stay.
#[cfg(unix)]
async fn reload_keys(
    mut signals: signal::unix::Signal,
    mut control: KeyControl,
    path: PathBuf,
    old: Config,
) {
    while signals.recv().await.is_some() {
        let new = match Config::read(&path) {
            Ok(config) => config,
            Err(error) => {
                error!("kept the old access keys: {error}");
                continue;
            }
        };
        let count = new.keys.count();
        if (new.listen, &new.data, new.logs, new.limits)
            != (old.listen, &old.data, old.logs, old.limits)
        {
            warn!("only access keys can change while running, so other changes need a restart");
        }
        match control.replace(new.keys).await {
            Ok(()) => info!("read the config file again: {count} access keys"),
            Err(error) => error!("kept the old access keys: {error}"),
        }
    }
}

/// Completes on Ctrl+C, or when the system asks the server to stop.
#[cfg(unix)]
fn stop_signal() -> std::io::Result<impl Future<Output = ()>> {
    use signal::unix::{SignalKind, signal};

    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
        }
    })
}

#[cfg(not(unix))]
fn stop_signal() -> std::io::Result<impl Future<Output = ()>> {
    Ok(async {
        let _ = signal::ctrl_c().await;
    })
}
