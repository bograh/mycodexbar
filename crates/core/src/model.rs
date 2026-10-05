use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::SourceError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Codex,
    Claude,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Provider::Codex => "Codex",
            Provider::Claude => "Claude",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Provider::Codex => "codex",
            Provider::Claude => "claude",
        }
    }

    /// Snapshots older than this are rendered as stale.
    pub fn stale_after(self) -> Duration {
        match self {
            Provider::Codex => Duration::minutes(15),
            Provider::Claude => Duration::minutes(30),
        }
    }
}

/// One rate-limit window, e.g. the 5-hour session or the weekly limit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub label: String,
    pub used_percent: f64,
    pub duration_mins: Option<u32>,
    pub resets_at: Option<DateTime<Utc>>,
}

impl Window {
    pub fn new(used_percent: f64, duration_mins: Option<u32>, resets_at: Option<DateTime<Utc>>) -> Self {
        Window {
            label: window_label(duration_mins),
            used_percent: used_percent.clamp(0.0, 100.0),
            duration_mins,
            resets_at,
        }
    }

    /// True once the reset time has passed, i.e. the stored percentage is obsolete.
    pub fn has_reset(&self, now: DateTime<Utc>) -> bool {
        self.resets_at.is_some_and(|r| r <= now)
    }
}

pub fn window_label(duration_mins: Option<u32>) -> String {
    match duration_mins {
        None => "Limit".into(),
        Some(300) => "5h".into(),
        Some(10080) => "Weekly".into(),
        Some(43200) => "Monthly".into(),
        Some(m) if m % 1440 == 0 => format!("{}d", m / 1440),
        Some(m) if m % 60 == 0 => format!("{}h", m / 60),
        Some(m) => format!("{m}m"),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Credits {
    pub has_credits: bool,
    pub unlimited: bool,
    pub balance: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub provider: Provider,
    pub plan: Option<String>,
    pub windows: Vec<Window>,
    pub credits: Option<Credits>,
    pub fetched_at: DateTime<Utc>,
    pub source: String,
}

impl Snapshot {
    pub fn is_stale(&self, now: DateTime<Utc>) -> bool {
        now - self.fetched_at > self.provider.stale_after()
    }

    /// Highest usage among windows that have not reset yet.
    pub fn max_used_percent(&self, now: DateTime<Utc>) -> Option<f64> {
        self.windows
            .iter()
            .filter(|w| !w.has_reset(now))
            .map(|w| w.used_percent)
            .reduce(f64::max)
    }
}

/// A provider data source.
pub trait Source {
    fn provider(&self) -> Provider;
    fn fetch(&self) -> Result<Snapshot, SourceError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    fn t(secs: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(secs, 0).unwrap()
    }

    #[test]
    fn labels_known_and_derived_durations() {
        assert_eq!(window_label(Some(300)), "5h");
        assert_eq!(window_label(Some(10080)), "Weekly");
        assert_eq!(window_label(Some(43200)), "Monthly");
        assert_eq!(window_label(Some(2880)), "2d");
        assert_eq!(window_label(Some(120)), "2h");
        assert_eq!(window_label(Some(45)), "45m");
        assert_eq!(window_label(None), "Limit");
    }

    #[test]
    fn window_new_clamps_percent() {
        assert_eq!(Window::new(140.0, Some(300), None).used_percent, 100.0);
        assert_eq!(Window::new(-3.0, Some(300), None).used_percent, 0.0);
    }

    #[test]
    fn has_reset_only_when_reset_time_passed() {
        let w = Window::new(50.0, Some(300), Some(t(1000)));
        assert!(!w.has_reset(t(999)));
        assert!(w.has_reset(t(1000)));
        assert!(!Window::new(50.0, Some(300), None).has_reset(t(5000)));
    }

    fn snap(provider: Provider, fetched_at: DateTime<Utc>, windows: Vec<Window>) -> Snapshot {
        Snapshot { provider, plan: None, windows, credits: None, fetched_at, source: "test".into() }
    }

    #[test]
    fn staleness_thresholds_differ_per_provider() {
        let now = t(100_000);
        let codex = snap(Provider::Codex, now - Duration::minutes(16), vec![]);
        let claude = snap(Provider::Claude, now - Duration::minutes(16), vec![]);
        assert!(codex.is_stale(now));
        assert!(!claude.is_stale(now));
        assert!(snap(Provider::Claude, now - Duration::minutes(31), vec![]).is_stale(now));
    }

    #[test]
    fn max_used_percent_ignores_reset_windows() {
        let now = t(10_000);
        let s = snap(
            Provider::Codex,
            now,
            vec![
                Window::new(90.0, Some(300), Some(t(9_000))), // already reset
                Window::new(40.0, Some(10080), Some(t(20_000))),
            ],
        );
        assert_eq!(s.max_used_percent(now), Some(40.0));
        assert_eq!(snap(Provider::Codex, now, vec![]).max_used_percent(now), None);
    }

    #[test]
    fn provider_serializes_lowercase() {
        assert_eq!(serde_json::to_string(&Provider::Codex).unwrap(), "\"codex\"");
        assert_eq!(Provider::Claude.id(), "claude");
        assert_eq!(Provider::Claude.name(), "Claude");
    }
}
