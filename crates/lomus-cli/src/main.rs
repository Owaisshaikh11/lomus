use clap::Parser;
use lomus_cli::{Cli, run_with_exit};
use std::io::{self, Write};
use std::process::ExitCode;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    if cli.is_update_command() {
        // Keep stdout clean for `lomus update --check --json`.
        tracing_subscriber::fmt()
            .with_env_filter(EnvFilter::from_default_env())
            .with_writer(io::stderr)
            .init();
    } else if !cli.is_tui_command() {
        tracing_subscriber::fmt()
            .with_env_filter(EnvFilter::from_default_env())
            .init();
    }

    match run_with_exit(cli).await {
        Ok(out) => {
            if !out.stdout.is_empty() {
                println!("{}", out.stdout);
                let _ = io::stdout().flush();
            }
            if !out.stderr.is_empty() {
                eprintln!("{}", out.stderr);
                let _ = io::stderr().flush();
            }
            ExitCode::from(out.exit_code)
        }
        Err(err) => {
            eprintln!("Error: {err:?}");
            let _ = io::stderr().flush();
            ExitCode::FAILURE
        }
    }
}
