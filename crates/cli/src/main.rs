use std::process::ExitCode;

use chrono::{Duration, Utc};
use clap::{Parser, Subcommand};
use mycodexbar_core::fetch::{CLI_CACHE_MAX_AGE_SECS, fetch_all};
use mycodexbar_core::{Config, ProviderResult, cache, render};
use serde_json::json;

#[derive(Parser)]
#[command(name = "mycodexbar", version, about = "Show Codex and Claude Code usage limits")]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show usage for each provider (default)
    Status {
        /// Print JSON instead of text
        #[arg(long)]
        json: bool,
        /// Ignore the 60 s Codex cache
        #[arg(long)]
        refresh: bool,
    },
    /// Print one JSON line for a Waybar custom module
    Waybar {
        /// Ignore the 60 s Codex cache
        #[arg(long)]
        refresh: bool,
    },
    /// Claude Code statusline bridge: reads statusline JSON on stdin and saves usage
    ClaudeStatusline {
        /// Existing statusline command to run with the same stdin, after `--`
        #[arg(last = true)]
        wrapped: Vec<String>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command.unwrap_or(Cmd::Status { json: false, refresh: false }) {
        Cmd::Status { json, refresh } => status(json, refresh),
        Cmd::Waybar { refresh } => waybar(refresh),
        Cmd::ClaudeStatusline { wrapped: _ } => ExitCode::SUCCESS, // Task 8
    }
}

fn collect(refresh: bool) -> Vec<ProviderResult> {
    let max_age = (!refresh).then(|| Duration::seconds(CLI_CACHE_MAX_AGE_SECS));
    fetch_all(&Config::load(), &cache::cache_dir(), max_age)
}

fn status(as_json: bool, refresh: bool) -> ExitCode {
    let results = collect(refresh);
    let now = Utc::now();
    if as_json {
        let items: Vec<_> = results
            .iter()
            .map(|(provider, outcome)| match outcome {
                Ok(s) => json!({ "provider": provider, "snapshot": s, "error": null }),
                Err(e) => json!({ "provider": provider, "snapshot": null, "error": e.to_string() }),
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&items).expect("serializable"));
    } else {
        let blocks: Vec<String> = results.iter().map(|r| render::provider_block(r, now).join("\n")).collect();
        println!("{}", blocks.join("\n\n"));
    }
    if results.iter().any(|(_, r)| r.is_ok()) { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn waybar(refresh: bool) -> ExitCode {
    let results = collect(refresh);
    println!("{}", render::waybar_json(&results, Utc::now()));
    ExitCode::SUCCESS
}
