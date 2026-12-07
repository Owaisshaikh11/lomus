use anyhow::Result;
use clap::Parser;
use lomus_cli::{Cli, run};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    let cli = Cli::parse();
    let output = run(cli).await?;
    println!("{output}");
    Ok(())
}
