//! Dev harness for the VibeCheck engine: add folders, scan, search, inspect, evaluate. Logic lives in `vc-core`; this
//! crate parses arguments and prints.

mod cli;
mod commands;
mod env;
mod eval_cmd;
mod table;

use clap::Parser;

fn main() {
    let cli = cli::Cli::parse();
    if let Err(e) = commands::run(cli) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
