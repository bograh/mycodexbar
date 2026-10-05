//! Pure text formatting shared by the CLI, the Waybar module, and the tray.

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use crate::{Provider, ProviderResult, Snapshot, SourceError};

pub fn countdown(resets_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let mins = (resets_at - now).num_minutes();
    if mins <= 0 {
        return "now".into();
    }
    let (d, h, m) = (mins / 1440, (mins % 1440) / 60, mins % 60);
    if d > 0 {
        format!("in {d}d {h}h")
    } else if h > 0 {
        format!("in {h}h {m:02}m")
    } else {
        format!("in {m}m")
    }
}

pub fn age(fetched_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let mins = (now - fetched_at).num_minutes();
    if mins < 1 {
        "just now".into()
    } else if mins < 60 {
        format!("{mins}m ago")
    } else if mins < 1440 {
        format!("{}h ago", mins / 60)
    } else {
        format!("{}d ago", mins / 1440)
    }
}

pub fn usage_class(percent: f64) -> &'static str {
    if percent >= 90.0 {
        "crit"
    } else if percent >= 70.0 {
        "warn"
    } else {
        "ok"
    }
}

fn header(snapshot: &Snapshot, now: DateTime<Utc>) -> String {
    let mut line = snapshot.provider.name().to_string();
    if let Some(plan) = &snapshot.plan {
        line.push_str(&format!(" ({plan})"));
    }
    if snapshot.is_stale(now) {
        line.push_str(&format!(" — as of {}", age(snapshot.fetched_at, now)));
    }
    line
}

/// Header plus one line per window, e.g. `"  5h        12%  resets in 2h 05m"`.
pub fn provider_block(result: &ProviderResult, now: DateTime<Utc>) -> Vec<String> {
    let (provider, outcome) = result;
    let snapshot = match outcome {
        Ok(s) => s,
        Err(e) => return vec![error_line(*provider, e)],
    };
    let mut lines = vec![header(snapshot, now)];
    for w in &snapshot.windows {
        let detail = if w.has_reset(now) {
            "reset — awaiting data".to_string()
        } else {
            let pct = format!("{:>3.0}%", w.used_percent);
            match w.resets_at {
                Some(r) => format!("{pct}  resets {}", countdown(r, now)),
                None => pct,
            }
        };
        lines.push(format!("  {:<8} {detail}", w.label));
    }
    if let Some(c) = &snapshot.credits {
        if c.unlimited {
            lines.push(format!("  {:<8} unlimited", "Credits"));
        } else if c.has_credits {
            lines.push(format!("  {:<8} {}", "Credits", c.balance.as_deref().unwrap_or("yes")));
        }
    }
    lines
}

fn error_line(provider: Provider, err: &SourceError) -> String {
    format!("{}: {err}", provider.name())
}

fn short_label(label: &str) -> &str {
    match label {
        "Weekly" => "W",
        "Monthly" => "M",
        other => other,
    }
}

/// One-line summary for the Claude statusline, e.g. `"5h 42% · W 15%"`.
pub fn compact_line(snapshot: &Snapshot, now: DateTime<Utc>) -> String {
    snapshot
        .windows
        .iter()
        .filter(|w| !w.has_reset(now))
        .map(|w| format!("{} {:.0}%", short_label(&w.label), w.used_percent))
        .collect::<Vec<_>>()
        .join(" · ")
}

fn provider_tag(provider: Provider) -> &'static str {
    match provider {
        Provider::Codex => "Cx",
        Provider::Claude => "Cl",
    }
}

/// A Waybar custom-module JSON object: text, tooltip, class, percentage.
pub fn waybar_json(results: &[ProviderResult], now: DateTime<Utc>) -> Value {
    let mut parts = Vec::new();
    let mut max: Option<f64> = None;
    for (provider, outcome) in results {
        if let Ok(s) = outcome
            && let Some(p) = s.max_used_percent(now)
        {
            parts.push(format!("{} {p:.0}%", provider_tag(*provider)));
            max = Some(max.map_or(p, |m| m.max(p)));
        }
    }
    let tooltip = results
        .iter()
        .map(|r| provider_block(r, now).join("\n"))
        .collect::<Vec<_>>()
        .join("\n\n");
    json!({
        "text": if parts.is_empty() { "—".to_string() } else { parts.join(" · ") },
        "tooltip": tooltip,
        "class": max.map_or("none", usage_class),
        "percentage": max.map_or(0, |p| p.round() as i64),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Credits, Window};
    use chrono::{Duration, TimeZone};

    fn now() -> DateTime<Utc> {
        Utc.timestamp_opt(1_790_000_000, 0).unwrap()
    }

    fn codex(fetched_ago: Duration) -> Snapshot {
        Snapshot {
            provider: Provider::Codex,
            plan: Some("plus".into()),
            windows: vec![
                Window::new(12.4, Some(300), Some(now() + Duration::minutes(125))),
                Window::new(71.0, Some(10080), Some(now() + Duration::hours(76))),
            ],
            credits: Some(Credits { has_credits: true, unlimited: false, balance: Some("42".into()) }),
            fetched_at: now() - fetched_ago,
            source: "codex app-server".into(),
        }
    }

    #[test]
    fn countdown_formats() {
        assert_eq!(countdown(now() + Duration::minutes(125), now()), "in 2h 05m");
        assert_eq!(countdown(now() + Duration::hours(76), now()), "in 3d 4h");
        assert_eq!(countdown(now() + Duration::minutes(12), now()), "in 12m");
        assert_eq!(countdown(now() - Duration::minutes(1), now()), "now");
    }

    #[test]
    fn age_formats() {
        assert_eq!(age(now() - Duration::seconds(20), now()), "just now");
        assert_eq!(age(now() - Duration::minutes(5), now()), "5m ago");
        assert_eq!(age(now() - Duration::hours(2), now()), "2h ago");
        assert_eq!(age(now() - Duration::days(3), now()), "3d ago");
    }

    #[test]
    fn usage_class_thresholds() {
        assert_eq!(usage_class(69.9), "ok");
        assert_eq!(usage_class(70.0), "warn");
        assert_eq!(usage_class(89.9), "warn");
        assert_eq!(usage_class(90.0), "crit");
    }

    #[test]
    fn provider_block_fresh() {
        let lines = provider_block(&(Provider::Codex, Ok(codex(Duration::zero()))), now());
        assert_eq!(
            lines,
            [
                "Codex (plus)",
                "  5h        12%  resets in 2h 05m",
                "  Weekly    71%  resets in 3d 4h",
                "  Credits  42",
            ]
        );
    }

    #[test]
    fn provider_block_stale_and_reset() {
        let mut s = codex(Duration::hours(2));
        s.windows[0].resets_at = Some(now() - Duration::minutes(1));
        s.credits = None;
        let lines = provider_block(&(Provider::Codex, Ok(s)), now());
        assert_eq!(lines[0], "Codex (plus) — as of 2h ago");
        assert_eq!(lines[1], "  5h       reset — awaiting data");
    }

    #[test]
    fn provider_block_error() {
        let lines = provider_block(&(Provider::Claude, Err(SourceError::NoData)), now());
        assert_eq!(lines, ["Claude: no data yet; set up the Claude statusline bridge (see README)"]);
    }

    #[test]
    fn compact_line_abbreviates() {
        assert_eq!(compact_line(&codex(Duration::zero()), now()), "5h 12% · W 71%");
    }

    #[test]
    fn waybar_output() {
        let results = vec![
            (Provider::Codex, Ok(codex(Duration::zero()))),
            (Provider::Claude, Err(SourceError::NoData)),
        ];
        let v = waybar_json(&results, now());
        assert_eq!(v["text"], "Cx 71%");
        assert_eq!(v["class"], "warn");
        assert_eq!(v["percentage"], 71);
        let tooltip = v["tooltip"].as_str().unwrap();
        assert!(tooltip.contains("Codex (plus)") && tooltip.contains("Claude: no data yet"));

        let v = waybar_json(&[(Provider::Claude, Err(SourceError::NoData))], now());
        assert_eq!(v["text"], "—");
        assert_eq!(v["class"], "none");
        assert_eq!(v["percentage"], 0);
    }
}
