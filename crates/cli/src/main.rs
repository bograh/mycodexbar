use std::io::{Read, Write};
use std::process::{Command, ExitCode, Stdio};

use chrono::{Duration, Utc};
use clap::{Parser, Subcommand};
use mycodexbar_core::fetch::{CLI_CACHE_MAX_AGE_SECS, fetch_all};
use mycodexbar_core::{Config, ProviderResult, cache, claude, render};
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
        Cmd::ClaudeStatusline { wrapped } => claude_statusline(&wrapped),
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

/// Must never break Claude Code's statusline: every error is swallowed and we exit 0.
fn claude_statusline(wrapped: &[String]) -> ExitCode {
    let mut input = Vec::new();
    let _ = std::io::stdin().take(1 << 20).read_to_end(&mut input);
    let now = Utc::now();
    let snapshot = claude::parse_statusline(&input, now);
    if let Some(s) = &snapshot {
        let _ = cache::save(&cache::cache_dir(), s);
    }
    let mut out = std::io::stdout();
    if wrapped.is_empty() {
        if let Some(s) = &snapshot {
            let _ = writeln!(out, "{}", render::compact_line(s, now));
        }
    } else {
        let _ = out.write_all(&run_wrapped(wrapped, input));
    }
    let _ = out.flush();
    ExitCode::SUCCESS
}

/// Runs the user's own statusline command with the same stdin and returns its stdout.
fn run_wrapped(cmd: &[String], input: Vec<u8>) -> Vec<u8> {
    let Ok(mut child) = Command::new(&cmd[0])
        .args(&cmd[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
    else {
        return Vec::new();
    };
    if let Some(mut stdin) = child.stdin.take() {
        // Write on a thread so a command that prints before reading can't deadlock us.
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    child.wait_with_output().map(|o| o.stdout).unwrap_or_default()
}
