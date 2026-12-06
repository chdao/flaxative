//! `fluxer-devserver --fixtures fixtures --scenario basic [--update-scenario newer]`: runs the
//! fixture server until it is interrupted and prints the instance URL to point a client at.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use fluxer_devserver::{DevServer, UpdateScenario};

/// Serve the recorded fixtures as a Fluxer instance on an ephemeral loopback port.
#[derive(Debug, Parser)]
#[command(name = "fluxer-devserver", version)]
struct Args {
    /// Directory holding `gateway/`, `rest/` and `scenarios/`.
    #[arg(long, default_value = "fixtures")]
    fixtures: PathBuf,
    /// Scenario to play: `<fixtures>/scenarios/<scenario>.toml`.
    #[arg(long, default_value = "basic")]
    scenario: String,
    /// What the fake update feed (`/_update/feed`) offers: newer, newest, same, bad-sha,
    /// malformed or none.
    #[arg(long, default_value = "newer", value_parser = parse_update_scenario)]
    update_scenario: UpdateScenario,
}

fn parse_update_scenario(name: &str) -> Result<UpdateScenario, String> {
    name.parse().map_err(|error| format!("{error}"))
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = Args::parse();
    let server = match DevServer::try_spawn(&args.fixtures, &args.scenario) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("fluxer-devserver: {error}");
            return ExitCode::FAILURE;
        }
    };
    server.update_feed().set_scenario(args.update_scenario);
    // The one line of output: scripts read the instance URL from it.
    println!("{}", server.instance_url);
    // Serves until the process is interrupted.
    std::future::pending::<()>().await;
    ExitCode::SUCCESS
}
