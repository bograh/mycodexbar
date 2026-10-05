use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;

use crate::{Credits, Provider, Snapshot, SourceError, Window};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawWindow {
    used_percent: f64,
    window_duration_mins: Option<u32>,
    resets_at: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCredits {
    has_credits: bool,
    unlimited: bool,
    balance: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLimit {
    primary: Option<RawWindow>,
    secondary: Option<RawWindow>,
    credits: Option<RawCredits>,
    plan_type: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRateLimits {
    rate_limits: Option<RawLimit>,
    rate_limits_by_limit_id: Option<HashMap<String, RawLimit>>,
}

/// Maps `account/rateLimits/read` (and optionally `account/read`) results to a Snapshot.
/// Account email and ID are deliberately ignored.
pub fn parse_snapshot(
    account: Option<&Value>,
    rate_limits: &Value,
    fetched_at: DateTime<Utc>,
) -> Result<Snapshot, SourceError> {
    let raw = RawRateLimits::deserialize(rate_limits)
        .map_err(|e| SourceError::ProtocolDrift(format!("account/rateLimits/read: {e}")))?;
    let limit = raw
        .rate_limits_by_limit_id
        .and_then(|mut by_id| by_id.remove("codex"))
        .or(raw.rate_limits)
        .ok_or_else(|| SourceError::ProtocolDrift("no rate limits in response".into()))?;

    let windows = [limit.primary, limit.secondary]
        .into_iter()
        .flatten()
        .map(|w| {
            let resets_at = w.resets_at.and_then(|s| DateTime::from_timestamp(s, 0));
            Window::new(w.used_percent, w.window_duration_mins, resets_at)
        })
        .collect();

    let plan = limit.plan_type.or_else(|| {
        account
            .and_then(|a| a.pointer("/account/planType"))
            .and_then(Value::as_str)
            .map(String::from)
    });

    let credits = limit.credits.map(|c| Credits {
        has_credits: c.has_credits,
        unlimited: c.unlimited,
        balance: match c.balance {
            Some(Value::String(s)) => Some(s),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        },
    });

    Ok(Snapshot {
        provider: Provider::Codex,
        plan,
        windows,
        credits,
        fetched_at,
        source: "codex app-server".into(),
    })
}

/// `account/read` reports `account: null` plus `requiresOpenaiAuth: true` when logged out.
pub fn check_account(account: &Value) -> Result<(), SourceError> {
    let has_account = account.get("account").is_some_and(|a| !a.is_null());
    let requires_auth = account.get("requiresOpenaiAuth").and_then(Value::as_bool) == Some(true);
    if !has_account && requires_auth {
        Err(SourceError::NotLoggedIn)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    const FREE: &str = include_str!("../../tests/fixtures/codex_rate_limits_free.json");
    const PLUS: &str = include_str!("../../tests/fixtures/codex_rate_limits_plus.json");
    const ACCOUNT: &str = include_str!("../../tests/fixtures/codex_account.json");

    fn json(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    fn now() -> DateTime<Utc> {
        Utc.timestamp_opt(1_790_000_000, 0).unwrap()
    }

    #[test]
    fn parses_real_free_plan_response() {
        let s = parse_snapshot(None, &json(FREE), now()).unwrap();
        assert_eq!(s.provider, Provider::Codex);
        assert_eq!(s.plan.as_deref(), Some("free"));
        assert_eq!(s.windows.len(), 1);
        assert_eq!(s.windows[0].label, "Monthly");
        assert_eq!(s.windows[0].used_percent, 39.0);
        assert_eq!(s.windows[0].resets_at, Some(Utc.timestamp_opt(4_102_444_800, 0).unwrap()));
        assert_eq!(s.credits, Some(Credits { has_credits: false, unlimited: false, balance: None }));
        assert_eq!(s.source, "codex app-server");
        assert_eq!(s.fetched_at, now());
    }

    #[test]
    fn falls_back_to_rate_limits_and_account_plan() {
        let s = parse_snapshot(Some(&json(ACCOUNT)), &json(PLUS), now()).unwrap();
        assert_eq!(s.plan.as_deref(), Some("plus"));
        let labels: Vec<_> = s.windows.iter().map(|w| w.label.as_str()).collect();
        assert_eq!(labels, ["5h", "Weekly"]);
        assert_eq!(s.windows[1].used_percent, 71.0);
        assert_eq!(s.credits.unwrap().balance.as_deref(), Some("42"));
    }

    #[test]
    fn missing_limits_is_protocol_drift() {
        let err = parse_snapshot(None, &json(r#"{"somethingElse":1}"#), now()).unwrap_err();
        assert!(matches!(err, SourceError::ProtocolDrift(_)), "{err:?}");
    }

    #[test]
    fn wrong_types_are_protocol_drift() {
        let bad = r#"{"rateLimits":{"primary":{"usedPercent":"lots"}}}"#;
        assert!(matches!(parse_snapshot(None, &json(bad), now()), Err(SourceError::ProtocolDrift(_))));
    }

    #[test]
    fn check_account_detects_logged_out() {
        assert_eq!(check_account(&json(ACCOUNT)), Ok(()));
        let logged_out = json(r#"{"account":null,"requiresOpenaiAuth":true}"#);
        assert_eq!(check_account(&logged_out), Err(SourceError::NotLoggedIn));
        let no_auth_needed = json(r#"{"account":null,"requiresOpenaiAuth":false}"#);
        assert_eq!(check_account(&no_auth_needed), Ok(()));
    }
}
