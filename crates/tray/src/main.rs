mod icon;

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use chrono::Utc;
use ksni::blocking::TrayMethods;
use ksni::menu::StandardItem;
use ksni::{MenuItem, ToolTip};
use mycodexbar_core::fetch::fetch_provider;
use mycodexbar_core::{Config, Provider, ProviderResult, Snapshot, SourceError, cache, render};

/// How often the Claude snapshot file is re-read; Codex follows `refresh_secs`.
const TICK: Duration = Duration::from_secs(30);

struct UsageTray {
    results: Vec<ProviderResult>,
    refresh: Sender<()>,
}

impl UsageTray {
    fn level(&self, provider: Provider) -> Option<f64> {
        let now = Utc::now();
        self.results
            .iter()
            .find(|(p, _)| *p == provider)
            .and_then(|(_, r)| r.as_ref().ok())
            .and_then(|s| s.max_used_percent(now))
    }

    fn text(&self) -> String {
        let now = Utc::now();
        self.results.iter().map(|r| render::provider_block(r, now).join("\n")).collect::<Vec<_>>().join("\n\n")
    }
}

/// Menu labels treat `_` as an access-key marker; double it to show it literally.
fn label(text: &str) -> String {
    text.replace('_', "__")
}

impl ksni::Tray for UsageTray {
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "mycodexbar".into()
    }

    fn title(&self) -> String {
        "AI usage".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let (codex, claude) = (self.level(Provider::Codex), self.level(Provider::Claude));
        vec![icon::render(codex, claude, 1), icon::render(codex, claude, 2)]
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip { title: "mycodexbar".into(), description: self.text(), ..Default::default() }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let now = Utc::now();
        let mut items: Vec<MenuItem<Self>> = Vec::new();
        for result in &self.results {
            for line in render::provider_block(result, now) {
                items.push(StandardItem { label: label(line.trim_start()), enabled: false, ..Default::default() }.into());
            }
            items.push(MenuItem::Separator);
        }
        items.push(
            StandardItem {
                label: "Refresh now".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.refresh.send(());
                }),
                ..Default::default()
            }
            .into(),
        );
        items.push(
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|_: &mut Self| std::process::exit(0)),
                ..Default::default()
            }
            .into(),
        );
        items
    }
}

fn main() {
    let cfg = Config::load();
    let dir = cache::cache_dir();
    let (tx, rx) = mpsc::channel();
    let tray = UsageTray { results: Vec::new(), refresh: tx };
    let handle = match tray.spawn() {
        Ok(h) => h,
        Err(e) => {
            eprintln!(
                "mycodexbar-tray: could not register tray icon: {e}\n\
                 Is a StatusNotifierItem host running? (GNOME needs the AppIndicator extension.)"
            );
            std::process::exit(1);
        }
    };

    let mut codex: Option<Result<Snapshot, SourceError>> = None;
    let mut last_codex: Option<Instant> = None;
    let mut force = true;
    loop {
        let codex_due = force || last_codex.is_none_or(|t| t.elapsed() >= cfg.refresh_interval());
        if codex_due && cfg.providers.contains(&Provider::Codex) {
            codex = Some(fetch_provider(&cfg, &dir, Provider::Codex, None));
            last_codex = Some(Instant::now());
        }
        let results: Vec<ProviderResult> = cfg
            .providers
            .iter()
            .filter_map(|&p| match p {
                Provider::Codex => codex.clone().map(|r| (p, r)),
                Provider::Claude => Some((p, fetch_provider(&cfg, &dir, p, None))),
            })
            .collect();
        if handle.update(|t| t.results = results).is_none() {
            break; // tray service shut down
        }
        force = match rx.recv_timeout(TICK) {
            Ok(()) => true,
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => break,
        };
    }
}
