//! Display-only subscription metadata. Never infer a billing period from token expiry or quota.
use crate::jwt_meta::decode_jwt_payload;
use chrono::{DateTime, Local};
use serde::Serialize;
use serde_json::Value;
use std::time::SystemTime;

const DAY: i64 = 86_400;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Subscription {
    pub start: Option<i64>,
    pub until: Option<i64>,
    pub checked_at: Option<i64>,
}

fn timestamp(value: &Value) -> Option<i64> {
    let seconds = if let Some(n) = value.as_i64() {
        if n >= 100_000_000_000 {
            n / 1000
        } else {
            n
        }
    } else {
        DateTime::parse_from_rfc3339(value.as_str()?.trim())
            .ok()?
            .timestamp()
    };
    (1..253_402_300_800).contains(&seconds).then_some(seconds)
}

impl Subscription {
    pub fn from_auth(auth: &Value) -> Self {
        let mut selected = Self::default();
        for key in ["id_token", "access_token"] {
            let payload = decode_jwt_payload(auth["tokens"][key].as_str());
            let Some(claims) = payload.get("https://api.openai.com/auth") else {
                continue;
            };
            let period = Self {
                start: timestamp(&claims["chatgpt_subscription_active_start"]),
                until: timestamp(&claims["chatgpt_subscription_active_until"]),
                checked_at: timestamp(&claims["chatgpt_subscription_last_checked"]),
            };
            if period.start.zip(period.until).is_some_and(|(s, e)| e <= s) {
                continue;
            }
            // Keep one coherent period when the two snapshots disagree.
            let rank = |p: Self| (p.until.is_some(), p.checked_at, p.start.is_some());
            if (period.start.is_some() || period.until.is_some()) && rank(period) > rank(selected) {
                selected = period;
            }
        }
        selected
    }

    pub fn summary(self, now: i64) -> String {
        if self.start.is_none() && self.until.is_none() {
            return "未提供".to_string();
        }
        let local = |ts: Option<i64>| {
            ts.and_then(|t| DateTime::from_timestamp(t, 0))
                .map(|t| t.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_else(|| "未提供".to_string())
        };
        let remaining = match self.until.map(|t| t - now) {
            None => "到期时间未知".to_string(),
            Some(s) if s <= 0 => "本期已结束，续订待确认".to_string(),
            Some(s) if s < 3600 => format!("剩 {} 分钟", (s + 59) / 60),
            Some(s) if s < DAY => format!("剩 {} 小时", (s + 3599) / 3600),
            Some(s) => format!("剩 {} 天", (s + DAY - 1) / DAY),
        };
        format!(
            "{} 至 {}  {}",
            local(self.start),
            local(self.until),
            remaining
        )
    }
}

// Only timestamps and the last notified threshold live in memory, never the underlying tokens.
pub struct CachedSubscription {
    pub modified: SystemTime,
    pub period: Subscription,
    notified: i64,
}

impl CachedSubscription {
    pub fn new(modified: SystemTime, period: Subscription, previous: Option<&Self>) -> Self {
        let notified = previous
            .filter(|p| p.period.until == period.until)
            .map_or(i64::MAX, |p| p.notified);
        Self {
            modified,
            period,
            notified,
        }
    }

    pub fn take_reminder(&mut self, now: i64) -> Option<i64> {
        let left = self.period.until? - now;
        let threshold = [1, 3, 7].into_iter().find(|days| left <= days * DAY)?;
        if left <= 0 || threshold >= self.notified {
            return None;
        }
        self.notified = threshold;
        Some(threshold)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use serde_json::json;

    fn token(claims: Value) -> String {
        let body = json!({"exp": 1999999999, "https://api.openai.com/auth": claims});
        format!("demo.{}.invalid", URL_SAFE_NO_PAD.encode(body.to_string()))
    }

    #[test]
    fn dates_use_subscription_claims_only() {
        let id = token(json!({
            "chatgpt_subscription_active_start":"2026-01-01 08:00:00.123456+08:00",
            "chatgpt_subscription_active_until":"2026-02-01T00:00:00Z",
            "chatgpt_subscription_last_checked":1767225600000_i64
        }));
        let period = Subscription::from_auth(&json!({"tokens":{"id_token":id}}));
        assert_eq!(period.start, Some(1767225600));
        assert_eq!(period.until, Some(1769904000));
        assert_eq!(period.checked_at, period.start);
        let unknown = token(json!({"chatgpt_subscription_active_until":null}));
        for bad in [
            unknown,
            "broken".into(),
            token(json!({
                "chatgpt_subscription_active_start":1900000000,
                "chatgpt_subscription_active_until":1800000000
            })),
        ] {
            assert_eq!(
                Subscription::from_auth(&json!({"tokens":{"id_token":bad}})),
                Subscription::default()
            );
        }
    }

    #[test]
    fn prefers_newer_valid_snapshot_and_handles_missing_start() {
        let old = token(json!({"chatgpt_subscription_active_until":1780000000,
                               "chatgpt_subscription_last_checked":1779000000}));
        let new = token(json!({"chatgpt_subscription_active_until":1783000000,
                               "chatgpt_subscription_last_checked":1781000000}));
        let period =
            Subscription::from_auth(&json!({"tokens":{"access_token":new,"id_token":old}}));
        assert_eq!(period.until, Some(1783000000));
        assert_eq!(period.start, None);
        assert!(period.summary(1783000000 - 60).contains("剩 1 分钟"));
        assert!(period.summary(1783000000).contains("已结束"));
    }

    #[test]
    fn thresholds_are_inclusive_and_not_repeated_after_refresh() {
        let end = 1800000000;
        let mut period = Subscription {
            until: Some(end),
            ..Default::default()
        };
        let mut cached = CachedSubscription::new(SystemTime::now(), period, None);
        assert_eq!(cached.take_reminder(end - 7 * DAY - 1), None);
        for days in [7, 3, 1] {
            assert_eq!(cached.take_reminder(end - days * DAY), Some(days));
            cached = CachedSubscription::new(SystemTime::now(), period, Some(&cached));
            assert_eq!(cached.take_reminder(end - days * DAY + 1), None);
        }
        assert_eq!(cached.take_reminder(end), None);
        period.until = Some(end + 30 * DAY);
        cached = CachedSubscription::new(SystemTime::now(), period, Some(&cached));
        assert_eq!(cached.take_reminder(end + 24 * DAY), Some(7));
    }
}
