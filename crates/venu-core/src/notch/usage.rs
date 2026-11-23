//! Multi-provider AI usage data model, `codexbar` JSON parser, and stale-state store.
//!
//! Account emails and identity fields are intentionally never parsed, stored, or formatted.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::calendar::days_from_civil;
use super::notify::UsageSnapshot;

/// Maximum age before an unrefreshed hook provider is marked stale during a partial poll.
const HOOK_FRESH_WINDOW_SECS: u64 = 5 * 60;

/// Maximum age during which hook-only metrics (`context_used_pct`, `cost_usd`)
/// are preserved when `codexbar` refreshes the same provider.
const HOOK_METADATA_TTL_SECS: u64 = 15 * 60;

/// Single rate-limit or usage window for an AI provider (e.g. `5h`, `7d`, `Session`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RateWindow {
    pub label: String,
    pub used_pct: f32,
    pub resets_at: Option<String>,
    pub resets_at_secs: Option<u64>,
    pub window_minutes: Option<u32>,
}

/// Aggregated usage state for one AI provider (`claude`, `codex`, `antigravity`, ...).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderUsage {
    pub id: String,
    pub label: String,
    pub plan: Option<String>,
    pub context_used_pct: Option<f32>,
    pub cost_usd: Option<f64>,
    pub windows: Vec<RateWindow>,
    pub updated_at_secs: u64,
    pub stale: bool,
}

/// Shared multi-provider usage store read by the notch and updated by hooks / `codexbar`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageStore {
    pub providers: Vec<ProviderUsage>,
    pub last_poll_secs: u64,
    pub last_poll_ok: bool,
}

static PROVIDER_USAGE_STORE: parking_lot::RwLock<Option<Arc<RwLock<UsageStore>>>> =
    parking_lot::RwLock::new(None);
static PROVIDER_USAGE_REVISION: AtomicU64 = AtomicU64::new(0);

/// Returns the global multi-provider [`UsageStore`].
pub fn provider_usage_store() -> Arc<RwLock<UsageStore>> {
    let read = PROVIDER_USAGE_STORE.read();
    if let Some(store) = read.as_ref() {
        return Arc::clone(store);
    }
    drop(read);
    let mut write = PROVIDER_USAGE_STORE.write();
    if let Some(store) = write.as_ref() {
        return Arc::clone(store);
    }
    let store = Arc::new(RwLock::new(UsageStore::default()));
    *write = Some(Arc::clone(&store));
    store
}

/// Monotonic revision bumped whenever [`UsageStore`] changes.
pub fn provider_usage_revision() -> u64 {
    PROVIDER_USAGE_REVISION.load(Ordering::Acquire)
}

pub(crate) fn bump_provider_usage_revision() {
    PROVIDER_USAGE_REVISION.fetch_add(1, Ordering::AcqRel);
}

/// Canonical display label for known AI provider IDs.
pub fn provider_display_label(id: &str) -> String {
    let trimmed = id.trim();
    if trimmed.contains('@') {
        return "AI".to_string();
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "claude" => "Claude".to_string(),
        "codex" => "Codex".to_string(),
        "antigravity" => "Antigravity".to_string(),
        "opencodego" | "opencode" => "OpenCode".to_string(),
        "" => "AI".to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => "AI".to_string(),
            }
        }
    }
}

/// Returns a localized display label for known rate-limit window names in `lang`.
pub fn localized_window_label(label: &str, lang: crate::i18n::Language) -> String {
    if lang == crate::i18n::Language::En {
        return label.to_string();
    }
    match label.trim().to_ascii_lowercase().as_str() {
        "session" => "Oturum".to_string(),
        "weekly" => "Haftal\u{0131}k".to_string(),
        "daily" => "G\u{00fc}nl\u{00fc}k".to_string(),
        "monthly" => "Ayl\u{0131}k".to_string(),
        "extra" => "Ek".to_string(),
        "limit" => "Limit".to_string(),
        "5-hour" | "5h" => "5s".to_string(),
        "7d" => "7g".to_string(),
        _ => label.to_string(),
    }
}

/// Maps the `opencode` config/hook alias onto its canonical `opencodego` id.
fn canonical_provider_alias(id: &str) -> &str {
    if id.eq_ignore_ascii_case("opencode") {
        "opencodego"
    } else {
        id
    }
}

fn normalize_provider_id(id: &str) -> String {
    let trimmed = id.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.contains('@') {
        "claude".to_string()
    } else {
        canonical_provider_alias(&trimmed).to_string()
    }
}

fn sanitize_non_pii(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('@') {
        None
    } else {
        Some(trimmed.to_string())
    }
}

impl UsageStore {
    /// Inserts or updates a provider snapshot, preserving recent hook-supplied
    /// context/cost metadata if the incoming update omits them.
    pub fn upsert_provider(&mut self, mut incoming: ProviderUsage) {
        incoming.id = normalize_provider_id(&incoming.id);
        if incoming.label.trim().is_empty() || incoming.label.contains('@') {
            incoming.label = provider_display_label(&incoming.id);
        }
        incoming.plan = incoming.plan.as_deref().and_then(sanitize_non_pii);
        incoming.stale = false;

        if let Some(existing) = self.providers.iter_mut().find(|p| p.id == incoming.id) {
            let hook_meta_fresh = incoming
                .updated_at_secs
                .saturating_sub(existing.updated_at_secs)
                <= HOOK_METADATA_TTL_SECS;
            if incoming.context_used_pct.is_none() && hook_meta_fresh {
                incoming.context_used_pct = existing.context_used_pct;
            }
            if incoming.cost_usd.is_none() && hook_meta_fresh {
                incoming.cost_usd = existing.cost_usd;
            }
            *existing = incoming;
        } else {
            self.providers.push(incoming);
        }
    }

    /// Applies a successful `codexbar` poll result at `poll_secs`.
    ///
    /// Providers not refreshed by this poll are marked stale unless they received
    /// a recent webhook update within [`HOOK_FRESH_WINDOW_SECS`].
    pub fn apply_codexbar_poll(&mut self, providers: Vec<ProviderUsage>, poll_secs: u64) {
        let refreshed_ids: Vec<String> = providers
            .iter()
            .map(|p| normalize_provider_id(&p.id))
            .collect();

        for provider in providers {
            self.upsert_provider(provider);
        }

        for existing in &mut self.providers {
            if !refreshed_ids.iter().any(|id| id == &existing.id)
                && poll_secs.saturating_sub(existing.updated_at_secs) >= HOOK_FRESH_WINDOW_SECS
            {
                existing.stale = true;
            }
        }

        self.last_poll_secs = poll_secs;
        self.last_poll_ok = true;
    }

    /// Marks all stored providers as stale while retaining their last known data.
    pub fn mark_poll_failed(&mut self, poll_secs: u64) {
        for provider in &mut self.providers {
            provider.stale = true;
        }
        self.last_poll_secs = poll_secs;
        self.last_poll_ok = false;
    }

    /// Applies one provider's successful poll result immediately.
    ///
    /// Unlike [`UsageStore::apply_codexbar_poll`], providers refreshed by other
    /// concurrent workers are left untouched, so a single fast provider never
    /// waits for (or invalidates) a slow one.
    pub fn apply_provider_result(&mut self, provider: ProviderUsage, poll_secs: u64) {
        self.upsert_provider(provider);
        self.last_poll_secs = poll_secs;
        self.last_poll_ok = true;
    }

    /// Marks only `provider_id` stale, leaving other healthy providers fresh.
    pub fn mark_provider_stale(&mut self, provider_id: &str, poll_secs: u64) {
        let id = normalize_provider_id(provider_id);
        if let Some(provider) = self.providers.iter_mut().find(|p| p.id == id) {
            provider.stale = true;
        }
        self.last_poll_secs = poll_secs;
    }

    /// Returns true if a provider is flagged stale or older than `max_age_secs`.
    pub fn is_provider_stale(p: &ProviderUsage, now_secs: u64, max_age_secs: u64) -> bool {
        p.stale || now_secs.saturating_sub(p.updated_at_secs) > max_age_secs
    }
}

/// Returns non-empty usage snapshots filtered and ordered by `configured` IDs.
///
/// Providers with neither rate windows nor context percentage are omitted.
/// When `configured` is empty, all non-empty providers are returned in store order.
pub fn visible_providers(store: &UsageStore, configured: &[String]) -> Vec<ProviderUsage> {
    let non_empty = |p: &&ProviderUsage| !p.windows.is_empty() || p.context_used_pct.is_some();
    if configured.is_empty() {
        return store.providers.iter().filter(non_empty).cloned().collect();
    }
    let mut out = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for raw_id in configured {
        let raw = raw_id.trim().to_ascii_lowercase();
        let id = canonical_provider_alias(&raw).to_string();
        if id.is_empty() || seen.iter().any(|s| s == &id) {
            continue;
        }
        seen.push(id.clone());
        if let Some(found) = store
            .providers
            .iter()
            .filter(non_empty)
            .find(|p| p.id == id)
        {
            out.push(found.clone());
        }
    }
    out
}

/// Updates the multi-provider usage store from a `/usage` webhook payload, keeping
/// existing `codexbar` rate-limit windows when the hook omitted them.
pub fn update_provider_from_hook(provider: &str, snapshot: UsageSnapshot) {
    let id = normalize_provider_id(provider);

    let mut windows = Vec::new();
    if let Some(win) = hook_rate_window(
        "5h",
        snapshot.rate_5h_pct,
        snapshot.rate_5h_resets_at.as_deref(),
        snapshot.updated_at_secs,
        300,
    ) {
        windows.push(win);
    }
    if let Some(win) = hook_rate_window(
        "7d",
        snapshot.rate_7d_pct,
        snapshot.rate_7d_resets_at.as_deref(),
        snapshot.updated_at_secs,
        10080,
    ) {
        windows.push(win);
    }

    let store = provider_usage_store();
    let mut guard = store.write();
    let existing_plan = guard
        .providers
        .iter()
        .find(|p| p.id == id)
        .and_then(|p| p.plan.clone());
    let existing_windows = guard
        .providers
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.windows.clone())
        .unwrap_or_default();

    guard.upsert_provider(ProviderUsage {
        id: id.clone(),
        label: provider_display_label(&id),
        plan: existing_plan,
        context_used_pct: snapshot.context_used_pct.map(|p| p.clamp(0.0, 100.0)),
        cost_usd: snapshot.cost_usd,
        windows: if windows.is_empty() {
            existing_windows
        } else {
            windows
        },
        updated_at_secs: snapshot.updated_at_secs,
        stale: false,
    });
    drop(guard);
    bump_provider_usage_revision();
}

/// Applies a successful `codexbar` poll to the global store and bumps its revision.
pub fn apply_codexbar_poll_result(providers: Vec<ProviderUsage>, poll_secs: u64) {
    let store = provider_usage_store();
    store.write().apply_codexbar_poll(providers, poll_secs);
    bump_provider_usage_revision();
}

/// Marks the global store stale after a failed `codexbar` poll and bumps its revision.
pub fn mark_codexbar_poll_failed(poll_secs: u64) {
    let store = provider_usage_store();
    store.write().mark_poll_failed(poll_secs);
    bump_provider_usage_revision();
}

/// Applies one provider's `codexbar` result to the global store immediately.
pub fn apply_codexbar_provider_result(provider: ProviderUsage, poll_secs: u64) {
    let store = provider_usage_store();
    store.write().apply_provider_result(provider, poll_secs);
    bump_provider_usage_revision();
}

/// Marks only `provider_id` stale in the global store and bumps its revision.
pub fn mark_codexbar_provider_stale(provider_id: &str, poll_secs: u64) {
    let store = provider_usage_store();
    store.write().mark_provider_stale(provider_id, poll_secs);
    bump_provider_usage_revision();
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexbarEntry {
    provider: Option<String>,
    error: Option<Value>,
    usage: Option<CodexbarUsage>,
    rate_window_labels: Option<CodexbarWindowLabels>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexbarWindowLabels {
    primary: Option<String>,
    secondary: Option<String>,
    tertiary: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexbarUsage {
    login_method: Option<String>,
    plan_observation: Option<CodexbarPlanObservation>,
    updated_at: Option<String>,
    primary: Option<CodexbarWindow>,
    secondary: Option<CodexbarWindow>,
    tertiary: Option<CodexbarWindow>,
    #[serde(default)]
    extra_rate_windows: Vec<CodexbarExtraWindow>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexbarPlanObservation {
    raw_plan: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexbarWindow {
    used_percent: Option<f64>,
    resets_at: Option<String>,
    reset_description: Option<String>,
    window_minutes: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexbarExtraWindow {
    title: Option<String>,
    window: Option<CodexbarWindow>,
}

/// Parses `codexbar usage --provider all --format json` output into sanitized
/// [`ProviderUsage`] entries, strictly ignoring account emails and PII.
pub fn parse_codexbar_json(
    raw: &str,
    allowed_providers: &[String],
    now_secs: u64,
) -> Result<Vec<ProviderUsage>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty codexbar JSON output".to_string());
    }

    let entries: Vec<CodexbarEntry> = if trimmed.starts_with('[') {
        serde_json::from_str(trimmed).map_err(|e| format!("invalid codexbar array JSON: {e}"))?
    } else if trimmed.starts_with('{') {
        let single: CodexbarEntry = serde_json::from_str(trimmed)
            .map_err(|e| format!("invalid codexbar object JSON: {e}"))?;
        vec![single]
    } else {
        return Err("codexbar output is not a JSON array or object".to_string());
    };

    let normalized_filter: Vec<String> = allowed_providers
        .iter()
        .map(|p| p.trim().to_ascii_lowercase())
        .filter(|p| !p.is_empty())
        .collect();

    let mut parsed = Vec::new();
    for entry in entries {
        if entry.error.is_some() {
            continue;
        }
        let Some(id_raw) = entry.provider.as_deref() else {
            continue;
        };
        let id = id_raw.trim().to_ascii_lowercase();
        if id.is_empty() || id.contains('@') {
            continue;
        }
        if !normalized_filter.is_empty()
            && !normalized_filter.iter().any(|allowed| {
                canonical_provider_alias(allowed)
                    .eq_ignore_ascii_case(canonical_provider_alias(&id))
            })
        {
            continue;
        }
        let Some(usage) = entry.usage else {
            continue;
        };

        let windows = extract_windows(&usage, entry.rate_window_labels.as_ref(), now_secs);
        if windows.is_empty() {
            continue;
        }

        let plan = usage
            .plan_observation
            .as_ref()
            .and_then(|p| p.raw_plan.as_deref())
            .and_then(sanitize_non_pii)
            .or_else(|| usage.login_method.as_deref().and_then(sanitize_non_pii));

        let updated_at_secs = usage
            .updated_at
            .as_deref()
            .and_then(parse_iso8601_utc_secs)
            .map(|ts| ts.min(now_secs))
            .unwrap_or(now_secs);

        parsed.push(ProviderUsage {
            label: provider_display_label(&id),
            id,
            plan,
            context_used_pct: None,
            cost_usd: None,
            windows,
            updated_at_secs,
            stale: false,
        });
    }

    if !normalized_filter.is_empty() {
        parsed.sort_by_key(|p| {
            normalized_filter
                .iter()
                .position(|allowed| {
                    canonical_provider_alias(allowed)
                        .eq_ignore_ascii_case(canonical_provider_alias(&p.id))
                })
                .unwrap_or(usize::MAX)
        });
    }

    Ok(parsed)
}

fn extract_windows(
    usage: &CodexbarUsage,
    labels: Option<&CodexbarWindowLabels>,
    now_secs: u64,
) -> Vec<RateWindow> {
    let slots = [
        (
            usage.primary.as_ref(),
            labels.and_then(|l| l.primary.as_deref()),
            "Session",
        ),
        (
            usage.secondary.as_ref(),
            labels.and_then(|l| l.secondary.as_deref()),
            "Weekly",
        ),
        (
            usage.tertiary.as_ref(),
            labels.and_then(|l| l.tertiary.as_deref()),
            "Extra",
        ),
    ];

    let mut windows = Vec::new();
    for (maybe_win, label_hint, fallback) in slots {
        let Some(win) = maybe_win else {
            continue;
        };
        if let Some(rw) = build_rate_window(win, label_hint, fallback, now_secs) {
            windows.push(rw);
        }
    }

    if windows.is_empty() {
        for extra in usage.extra_rate_windows.iter().take(4) {
            let Some(win) = extra.window.as_ref() else {
                continue;
            };
            if let Some(rw) = build_rate_window(win, extra.title.as_deref(), "Limit", now_secs) {
                windows.push(rw);
            }
        }
    }

    windows
}

fn hook_rate_window(
    label: &str,
    pct: Option<f32>,
    resets_at_raw: Option<&str>,
    updated_at_secs: u64,
    window_minutes: u32,
) -> Option<RateWindow> {
    let pct = pct?.clamp(0.0, 100.0);
    let sanitized = resets_at_raw.and_then(sanitize_non_pii);
    let resets_at_secs = sanitized.as_deref().and_then(parse_iso8601_utc_secs);
    let resets_at = sanitized
        .as_deref()
        .and_then(|s| format_reset_value(s, updated_at_secs));
    Some(RateWindow {
        label: label.to_string(),
        used_pct: pct,
        resets_at,
        resets_at_secs,
        window_minutes: Some(window_minutes),
    })
}

fn build_rate_window(
    win: &CodexbarWindow,
    label_hint: Option<&str>,
    fallback: &str,
    now_secs: u64,
) -> Option<RateWindow> {
    let pct = win.used_percent?;
    if !pct.is_finite() {
        return None;
    }

    let label = label_hint
        .and_then(sanitize_non_pii)
        .unwrap_or_else(|| fallback_window_label(win.window_minutes, fallback));

    let sanitized_reset = win.resets_at.as_deref().and_then(sanitize_non_pii);
    let resets_at_secs = sanitized_reset.as_deref().and_then(parse_iso8601_utc_secs);
    let resets_at = sanitized_reset
        .as_deref()
        .and_then(|s| format_reset_value(s, now_secs))
        .or_else(|| {
            win.reset_description
                .as_deref()
                .and_then(sanitize_non_pii)
                .map(|d| truncate_label(&d, 32))
        });

    Some(RateWindow {
        label,
        used_pct: (pct as f32).clamp(0.0, 100.0),
        resets_at,
        resets_at_secs,
        window_minutes: win.window_minutes,
    })
}

fn fallback_window_label(window_minutes: Option<u32>, fallback: &str) -> String {
    match window_minutes {
        Some(mins) if (1..60).contains(&mins) => format!("{mins}m"),
        Some(mins) if (60..1440).contains(&mins) && mins % 60 == 0 => format!("{}h", mins / 60),
        Some(10080) => "7d".to_string(),
        Some(1440) => "24h".to_string(),
        _ => fallback.to_string(),
    }
}

fn truncate_label(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        text.to_string()
    } else {
        let head: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

fn format_reset_value(raw: &str, now_secs: u64) -> Option<String> {
    let trimmed = sanitize_non_pii(raw)?;
    if let Some(target_secs) = parse_iso8601_utc_secs(&trimmed) {
        return Some(format_relative_countdown(target_secs, now_secs));
    }
    Some(truncate_label(&trimmed, 24))
}

/// Formats a target UTC Unix timestamp into a compact countdown relative to `now_secs`.
pub fn format_relative_countdown(target_secs: u64, now_secs: u64) -> String {
    format_relative_countdown_for(target_secs, now_secs, crate::i18n::Language::En)
}

/// Formats a target UTC Unix timestamp into a localized compact countdown.
pub fn format_relative_countdown_for(
    target_secs: u64,
    now_secs: u64,
    lang: crate::i18n::Language,
) -> String {
    let s = crate::i18n::NotchStrings::for_lang(lang);
    let diff = target_secs.saturating_sub(now_secs);
    if diff < 60 {
        return s.usage_now.to_string();
    }
    let total_mins = diff / 60;
    let days = total_mins / 1440;
    let hours = (total_mins % 1440) / 60;
    let mins = total_mins % 60;

    if days > 0 {
        if hours > 0 {
            format!(
                "{days}{} {hours}{}",
                s.usage_day_suffix, s.usage_hour_suffix
            )
        } else {
            format!("{days}{}", s.usage_day_suffix)
        }
    } else if hours > 0 {
        if mins > 0 {
            format!(
                "{hours}{} {mins}{}",
                s.usage_hour_suffix, s.usage_min_suffix
            )
        } else {
            format!("{hours}{}", s.usage_hour_suffix)
        }
    } else {
        format!("{mins}{}", s.usage_min_suffix)
    }
}

/// Formats a [`RateWindow`] reset countdown for the active [`Language`].
///
/// Recomputes live countdowns from `resets_at_secs` when available and otherwise
/// falls back to localizing compact `now`/`d`/`h`/`m` strings stored in `resets_at`.
pub fn format_window_reset(
    window: &RateWindow,
    now_secs: u64,
    lang: crate::i18n::Language,
) -> Option<String> {
    if let Some(target_secs) = window.resets_at_secs {
        return Some(format_relative_countdown_for(target_secs, now_secs, lang));
    }
    let raw = window.resets_at.as_deref().and_then(sanitize_non_pii)?;
    if lang == crate::i18n::Language::En {
        return Some(raw);
    }
    if raw == "now" {
        return Some(
            crate::i18n::NotchStrings::for_lang(lang)
                .usage_now
                .to_string(),
        );
    }
    let s = crate::i18n::NotchStrings::for_lang(lang);
    let tokens: Vec<String> = raw
        .split_whitespace()
        .map(|tok| {
            if let Some(num) = tok
                .strip_suffix('d')
                .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
            {
                format!("{num}{}", s.usage_day_suffix)
            } else if let Some(num) = tok
                .strip_suffix('h')
                .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
            {
                format!("{num}{}", s.usage_hour_suffix)
            } else if let Some(num) = tok
                .strip_suffix('m')
                .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
            {
                format!("{num}{}", s.usage_min_suffix)
            } else {
                tok.to_string()
            }
        })
        .collect();
    Some(tokens.join(" "))
}

/// Parses an ISO-8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SS[...](Z|±HH:MM)`) into Unix seconds.
pub fn parse_iso8601_utc_secs(raw: &str) -> Option<u64> {
    let s = raw.trim();
    let (date_part, time_and_tz) = s.split_once('T').or_else(|| s.split_once('t'))?;
    let mut date_iter = date_part.split('-');
    let year: i64 = date_iter.next()?.parse().ok()?;
    let month: i64 = date_iter.next()?.parse().ok()?;
    let day: i64 = date_iter.next()?.parse().ok()?;
    if date_iter.next().is_some()
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || year < 1970
    {
        return None;
    }

    let (time_body, offset_secs): (&str, i64) = if let Some(stripped) = time_and_tz
        .strip_suffix('Z')
        .or_else(|| time_and_tz.strip_suffix('z'))
    {
        (stripped, 0)
    } else {
        let idx = time_and_tz.rfind(['+', '-'])?;
        let (t, off) = time_and_tz.split_at(idx);
        let sign = if off.starts_with('-') { -1 } else { 1 };
        let off_body = &off[1..];
        let (oh, om) = if let Some((h, m)) = off_body.split_once(':') {
            (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?)
        } else if off_body.len() == 4 && off_body.is_ascii() {
            (
                off_body.get(..2)?.parse::<i64>().ok()?,
                off_body.get(2..)?.parse::<i64>().ok()?,
            )
        } else {
            return None;
        };
        if !(0..=23).contains(&oh) || !(0..=59).contains(&om) {
            return None;
        }
        (t, sign * (oh * 3600 + om * 60))
    };

    let hms = time_body.split('.').next()?;
    let mut hms_iter = hms.split(':');
    let hour: i64 = hms_iter.next()?.parse().ok()?;
    let min: i64 = hms_iter.next()?.parse().ok()?;
    let sec: i64 = hms_iter.next()?.parse().ok()?;
    if hms_iter.next().is_some()
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&min)
        || !(0..=59).contains(&sec)
    {
        return None;
    }

    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + hour * 3600 + min * 60 + sec - offset_secs;
    u64::try_from(secs).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_NOW: u64 = 1_795_173_265; // 2026-11-20T11:14:25Z

    #[test]
    fn parses_codex_antigravity_and_claude_while_stripping_emails() {
        let fixture = r#"[
          {
            "provider": "codex",
            "rateWindowLabels": { "primary": "Session" },
            "usage": {
              "accountEmail": "private@example.com",
              "loginMethod": "free",
              "planObservation": { "rawPlan": "free" },
              "updatedAt": "2026-11-20T11:14:25Z",
              "primary": { "windowMinutes": 43200, "resetsAt": "2026-12-08T16:02:50Z", "usedPercent": 11 },
              "secondary": null,
              "tertiary": null,
              "identity": { "accountEmail": "private@example.com", "loginMethod": "free" }
            }
          },
          {
            "provider": "claude",
            "error": { "kind": "provider", "message": "No available fetch strategy for claude.", "code": 1 }
          },
          {
            "provider": "antigravity",
            "rateWindowLabels": { "primary": "Gemini Models", "secondary": "Claude and GPT" },
            "usage": {
              "accountEmail": "another@example.org",
              "loginMethod": "Google AI Pro",
              "updatedAt": "2026-11-20T11:14:25Z",
              "primary": { "windowMinutes": 10080, "resetsAt": "2026-11-26T07:50:08Z", "usedPercent": 22.55 },
              "secondary": { "windowMinutes": 300, "resetsAt": "2026-11-20T11:53:53Z", "usedPercent": 38.01 },
              "tertiary": null
            }
          },
          {
            "provider": "openrouter",
            "usage": { "updatedAt": "2026-11-20T11:14:25Z", "primary": null }
          }
        ]"#;

        let allowed = vec![
            "claude".to_string(),
            "codex".to_string(),
            "antigravity".to_string(),
        ];
        let parsed = parse_codexbar_json(fixture, &allowed, SAMPLE_NOW).unwrap();
        assert_eq!(parsed.len(), 2);

        assert_eq!(parsed[0].id, "codex");
        assert_eq!(parsed[0].label, "Codex");
        assert_eq!(parsed[0].plan.as_deref(), Some("free"));
        assert_eq!(parsed[0].windows.len(), 1);
        assert_eq!(parsed[0].windows[0].label, "Session");
        assert_eq!(parsed[0].windows[0].used_pct, 11.0);
        assert_eq!(parsed[0].windows[0].resets_at.as_deref(), Some("18d 4h"));

        assert_eq!(parsed[1].id, "antigravity");
        assert_eq!(parsed[1].label, "Antigravity");
        assert_eq!(parsed[1].plan.as_deref(), Some("Google AI Pro"));
        assert_eq!(parsed[1].windows.len(), 2);
        assert_eq!(parsed[1].windows[0].label, "Gemini Models");
        assert_eq!(parsed[1].windows[0].resets_at.as_deref(), Some("5d 20h"));
        assert_eq!(parsed[1].windows[1].label, "Claude and GPT");
        assert_eq!(parsed[1].windows[1].resets_at.as_deref(), Some("39m"));

        let dbg = format!("{parsed:?}");
        assert!(!dbg.contains("private@example.com"));
        assert!(!dbg.contains("another@example.org"));
        assert!(!dbg.contains('@'));
    }

    #[test]
    fn parses_extra_rate_windows_and_claude_object_fixture() {
        let fixture = r#"[
          {
            "provider": "claude",
            "rateWindowLabels": { "primary": "5-hour", "secondary": "Weekly" },
            "usage": {
              "loginMethod": "Max",
              "updatedAt": "2026-11-20T11:14:25Z",
              "primary": { "windowMinutes": 300, "resetsAt": "2026-11-20T15:52:46Z", "usedPercent": 42.5 },
              "secondary": { "windowMinutes": 10080, "resetsAt": "2026-11-27T11:14:25Z", "usedPercent": 15.0 }
            }
          },
          {
            "provider": "antigravity",
            "usage": {
              "loginMethod": "user@leaky.test",
              "primary": null,
              "extraRateWindows": [
                {
                  "title": "Gemini 5-hour",
                  "window": { "windowMinutes": 300, "usedPercent": 1.25, "resetsAt": "2026-11-20T15:52:46Z" }
                }
              ]
            }
          }
        ]"#;

        let parsed = parse_codexbar_json(fixture, &[], SAMPLE_NOW).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].id, "claude");
        assert_eq!(parsed[0].plan.as_deref(), Some("Max"));
        assert_eq!(parsed[0].windows[0].resets_at.as_deref(), Some("4h 38m"));
        assert_eq!(parsed[1].id, "antigravity");
        assert_eq!(parsed[1].plan, None);
        assert_eq!(parsed[1].windows[0].label, "Gemini 5-hour");
    }

    #[test]
    fn rejects_empty_or_invalid_codexbar_output_and_skips_errors() {
        assert!(parse_codexbar_json("", &[], SAMPLE_NOW).is_err());
        assert!(parse_codexbar_json("not json", &[], SAMPLE_NOW).is_err());

        let only_errors = r#"[{"provider":"claude","error":{"code":1,"message":"offline"}}]"#;
        let empty = parse_codexbar_json(only_errors, &[], SAMPLE_NOW).unwrap();
        assert!(empty.is_empty());
    }

    #[test]
    fn stale_transitions_preserve_existing_data_and_recover_on_success() {
        let mut store = UsageStore::default();
        store.apply_codexbar_poll(
            vec![ProviderUsage {
                id: "codex".to_string(),
                label: "Codex".to_string(),
                plan: Some("free".to_string()),
                context_used_pct: None,
                cost_usd: None,
                windows: vec![RateWindow {
                    label: "Session".to_string(),
                    used_pct: 11.0,
                    resets_at: Some("18d 4h".to_string()),
                    resets_at_secs: None,
                    window_minutes: Some(43200),
                }],
                updated_at_secs: SAMPLE_NOW,
                stale: false,
            }],
            SAMPLE_NOW,
        );
        assert!(store.last_poll_ok);
        assert!(!store.providers[0].stale);

        // Failed poll retains old data and marks it stale.
        store.mark_poll_failed(SAMPLE_NOW + 60);
        assert!(!store.last_poll_ok);
        assert_eq!(store.providers.len(), 1);
        assert!(store.providers[0].stale);
        assert_eq!(store.providers[0].windows[0].used_pct, 11.0);

        // Age-based staleness helper works even if stale flag wasn't flipped yet.
        let mut fresh = store.providers[0].clone();
        fresh.stale = false;
        assert!(!UsageStore::is_provider_stale(&fresh, SAMPLE_NOW + 30, 120));
        assert!(UsageStore::is_provider_stale(&fresh, SAMPLE_NOW + 300, 120));

        // Next successful poll clears stale.
        store.apply_codexbar_poll(
            vec![ProviderUsage {
                id: "codex".to_string(),
                label: "Codex".to_string(),
                plan: Some("free".to_string()),
                context_used_pct: None,
                cost_usd: None,
                windows: vec![RateWindow {
                    label: "Session".to_string(),
                    used_pct: 12.0,
                    resets_at: Some("18d 3h".to_string()),
                    resets_at_secs: None,
                    window_minutes: Some(43200),
                }],
                updated_at_secs: SAMPLE_NOW + 120,
                stale: false,
            }],
            SAMPLE_NOW + 120,
        );
        assert!(store.last_poll_ok);
        assert!(!store.providers[0].stale);
        assert_eq!(store.providers[0].windows[0].used_pct, 12.0);
    }

    #[test]
    fn hook_update_merges_with_codexbar_and_keeps_recent_claude_fresh() {
        let mut store = UsageStore::default();
        store.upsert_provider(ProviderUsage {
            id: "claude".to_string(),
            label: "Claude".to_string(),
            plan: None,
            context_used_pct: Some(42.5),
            cost_usd: Some(1.23),
            windows: vec![RateWindow {
                label: "5h".to_string(),
                used_pct: 15.0,
                resets_at: Some("2h".to_string()),
                resets_at_secs: None,
                window_minutes: Some(300),
            }],
            updated_at_secs: SAMPLE_NOW,
            stale: false,
        });

        // A codexbar poll returning only codex within 5 minutes keeps fresh Claude hook data active.
        store.apply_codexbar_poll(
            vec![ProviderUsage {
                id: "codex".to_string(),
                label: "Codex".to_string(),
                plan: Some("free".to_string()),
                context_used_pct: None,
                cost_usd: None,
                windows: vec![RateWindow {
                    label: "Session".to_string(),
                    used_pct: 11.0,
                    resets_at: None,
                    resets_at_secs: None,
                    window_minutes: None,
                }],
                updated_at_secs: SAMPLE_NOW + 20,
                stale: false,
            }],
            SAMPLE_NOW + 20,
        );
        let claude = store.providers.iter().find(|p| p.id == "claude").unwrap();
        assert!(!claude.stale);

        // When codexbar refreshes claude, recent context_used_pct and cost_usd are preserved.
        store.apply_codexbar_poll(
            vec![ProviderUsage {
                id: "claude".to_string(),
                label: "Claude".to_string(),
                plan: Some("Max".to_string()),
                context_used_pct: None,
                cost_usd: None,
                windows: vec![RateWindow {
                    label: "5h".to_string(),
                    used_pct: 20.0,
                    resets_at: Some("3h".to_string()),
                    resets_at_secs: None,
                    window_minutes: Some(300),
                }],
                updated_at_secs: SAMPLE_NOW + 40,
                stale: false,
            }],
            SAMPLE_NOW + 40,
        );
        let claude = store.providers.iter().find(|p| p.id == "claude").unwrap();
        assert_eq!(claude.context_used_pct, Some(42.5));
        assert_eq!(claude.cost_usd, Some(1.23));
        assert_eq!(claude.plan.as_deref(), Some("Max"));
        assert_eq!(claude.windows[0].used_pct, 20.0);
    }

    #[test]
    fn countdown_formatting_covers_past_minutes_hours_and_days() {
        assert_eq!(
            format_relative_countdown(SAMPLE_NOW - 10, SAMPLE_NOW),
            "now"
        );
        assert_eq!(
            format_relative_countdown(SAMPLE_NOW + 30, SAMPLE_NOW),
            "now"
        );
        assert_eq!(
            format_relative_countdown(SAMPLE_NOW + 39 * 60, SAMPLE_NOW),
            "39m"
        );
        assert_eq!(
            format_relative_countdown(SAMPLE_NOW + 4 * 3600 + 38 * 60, SAMPLE_NOW),
            "4h 38m"
        );
        assert_eq!(
            format_relative_countdown(SAMPLE_NOW + 5 * 86400 + 20 * 3600, SAMPLE_NOW),
            "5d 20h"
        );
    }

    #[test]
    fn parse_iso8601_utc_secs_rejects_non_ascii_offset_without_panicking() {
        assert_eq!(parse_iso8601_utc_secs("2026-11-20T12:00:00+éé"), None);
        assert_eq!(
            parse_iso8601_utc_secs("2026-11-20T12:00:00+0230"),
            Some(1795167000)
        );
    }

    #[test]
    fn countdown_localization_supports_en_and_tr() {
        use crate::i18n::Language;

        assert_eq!(
            format_relative_countdown_for(SAMPLE_NOW + 30, SAMPLE_NOW, Language::Tr),
            "\u{015f}imdi"
        );
        assert_eq!(
            format_relative_countdown_for(SAMPLE_NOW + 39 * 60, SAMPLE_NOW, Language::Tr),
            "39dk"
        );
        assert_eq!(
            format_relative_countdown_for(
                SAMPLE_NOW + 4 * 3600 + 38 * 60,
                SAMPLE_NOW,
                Language::Tr
            ),
            "4s 38dk"
        );
        assert_eq!(
            format_relative_countdown_for(
                SAMPLE_NOW + 5 * 86400 + 20 * 3600,
                SAMPLE_NOW,
                Language::Tr
            ),
            "5g 20s"
        );

        let win = RateWindow {
            label: "5h".to_string(),
            used_pct: 30.0,
            resets_at: Some("4h 38m".to_string()),
            resets_at_secs: Some(SAMPLE_NOW + 4 * 3600 + 38 * 60),
            window_minutes: Some(300),
        };
        assert_eq!(
            format_window_reset(&win, SAMPLE_NOW, Language::En).as_deref(),
            Some("4h 38m")
        );
        assert_eq!(
            format_window_reset(&win, SAMPLE_NOW, Language::Tr).as_deref(),
            Some("4s 38dk")
        );

        let fallback = RateWindow {
            label: "Session".to_string(),
            used_pct: 10.0,
            resets_at: Some("5d 20h".to_string()),
            resets_at_secs: None,
            window_minutes: None,
        };
        assert_eq!(
            format_window_reset(&fallback, SAMPLE_NOW, Language::Tr).as_deref(),
            Some("5g 20s")
        );
    }

    #[test]
    fn visible_providers_filters_orders_and_hides_empty_entries() {
        let make = |id: &str, has_data: bool| ProviderUsage {
            id: id.to_string(),
            label: provider_display_label(id),
            plan: None,
            context_used_pct: if has_data { Some(12.0) } else { None },
            cost_usd: None,
            windows: Vec::new(),
            updated_at_secs: SAMPLE_NOW,
            stale: false,
        };
        let store = UsageStore {
            providers: vec![
                make("antigravity", true),
                make("codex", false),
                make("claude", true),
            ],
            last_poll_secs: SAMPLE_NOW,
            last_poll_ok: true,
        };

        let configured = vec![
            "claude".to_string(),
            "codex".to_string(),
            "antigravity".to_string(),
            "claude".to_string(),
        ];
        let vis = visible_providers(&store, &configured);
        let ids: Vec<&str> = vis.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec!["claude", "antigravity"]);

        let unfiltered = visible_providers(&store, &[]);
        let unfiltered_ids: Vec<&str> = unfiltered.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(unfiltered_ids, vec!["antigravity", "claude"]);
    }

    #[test]
    fn parse_codexbar_json_rejects_email_in_provider_field() {
        let json = r#"[
            {
                "provider": "user@example.com",
                "usage": { "primary": { "usedPercent": 45 } }
            },
            {
                "provider": "codex",
                "usage": { "primary": { "usedPercent": 22 } }
            }
        ]"#;
        let parsed = parse_codexbar_json(json, &[], SAMPLE_NOW).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, "codex");
        assert!(!format!("{parsed:?}").contains('@'));
    }

    #[test]
    fn localized_window_label_translates_known_windows_for_turkish() {
        use crate::i18n::Language;
        assert_eq!(localized_window_label("Session", Language::En), "Session");
        assert_eq!(localized_window_label("Session", Language::Tr), "Oturum");
        assert_eq!(
            localized_window_label("Weekly", Language::Tr),
            "Haftal\u{0131}k"
        );
        assert_eq!(localized_window_label("5h", Language::Tr), "5s");
        assert_eq!(localized_window_label("5-hour", Language::Tr), "5s");
        assert_eq!(localized_window_label("7d", Language::Tr), "7g");
        assert_eq!(
            localized_window_label("Gemini Models", Language::Tr),
            "Gemini Models"
        );
    }

    /// Real `codexbar usage --provider opencodego --format json --json-only` payload.
    const OPENCODEGO_FIXTURE: &str = r#"[{"source":"local+cli","provider":"opencodego","pace":{"primary":{"deltaPercent":-74,"expectedUsedPercent":77,"stage":"farBehind"}},"usage":{"tertiary":{"usedPercent":0,"windowMinutes":43200,"resetsAt":"2026-12-21T09:14:28Z"},"secondary":{"usedPercent":1,"windowMinutes":10080,"resetsAt":"2026-11-22T23:59:59Z"},"primary":{"usedPercent":3,"windowMinutes":300,"resetsAt":"2026-11-21T14:28:56Z"},"updatedAt":"2026-11-21T13:18:49Z"},"rateWindowLabels":{"tertiary":"Monthly","secondary":"Weekly","primary":"5-hour"}}]"#;

    #[test]
    fn parses_real_opencodego_payload_with_all_three_windows() {
        use crate::i18n::Language;

        let now = parse_iso8601_utc_secs("2026-11-21T13:18:49Z").unwrap();
        let parsed =
            parse_codexbar_json(OPENCODEGO_FIXTURE, &["opencodego".to_string()], now).unwrap();
        assert_eq!(parsed.len(), 1);
        let provider = &parsed[0];
        assert_eq!(provider.id, "opencodego");
        assert_eq!(provider.label, "OpenCode");
        assert_eq!(provider.windows.len(), 3);

        let labels: Vec<&str> = provider.windows.iter().map(|w| w.label.as_str()).collect();
        assert_eq!(labels, vec!["5-hour", "Weekly", "Monthly"]);
        assert_eq!(provider.windows[0].used_pct, 3.0);
        assert_eq!(provider.windows[0].window_minutes, Some(300));
        assert_eq!(provider.windows[0].resets_at.as_deref(), Some("1h 10m"));
        assert_eq!(provider.windows[1].used_pct, 1.0);
        assert_eq!(provider.windows[2].used_pct, 0.0);

        // The `opencode` alias selects the same provider entry.
        let aliased =
            parse_codexbar_json(OPENCODEGO_FIXTURE, &["opencode".to_string()], now).unwrap();
        assert_eq!(aliased.len(), 1);
        assert_eq!(aliased[0].id, "opencodego");
        assert_eq!(
            localized_window_label(&aliased[0].windows[0].label, Language::Tr),
            "5s"
        );
        assert_eq!(
            localized_window_label(&aliased[0].windows[2].label, Language::Tr),
            "Ayl\u{0131}k"
        );
    }

    #[test]
    fn per_provider_updates_do_not_stale_healthy_concurrent_providers() {
        let mut store = UsageStore::default();
        store.apply_provider_result(
            ProviderUsage {
                id: "opencodego".to_string(),
                label: provider_display_label("opencodego"),
                windows: vec![RateWindow {
                    label: "5-hour".to_string(),
                    used_pct: 3.0,
                    ..Default::default()
                }],
                updated_at_secs: SAMPLE_NOW,
                ..Default::default()
            },
            SAMPLE_NOW,
        );
        store.apply_provider_result(
            ProviderUsage {
                id: "codex".to_string(),
                label: provider_display_label("codex"),
                windows: vec![RateWindow {
                    label: "Session".to_string(),
                    used_pct: 11.0,
                    ..Default::default()
                }],
                updated_at_secs: SAMPLE_NOW,
                ..Default::default()
            },
            SAMPLE_NOW,
        );
        assert!(store.last_poll_ok);

        // Aliased ids land on the canonical provider.
        store.apply_provider_result(
            ProviderUsage {
                id: "opencode".to_string(),
                windows: vec![RateWindow {
                    label: "5-hour".to_string(),
                    used_pct: 4.0,
                    ..Default::default()
                }],
                updated_at_secs: SAMPLE_NOW + 10,
                ..Default::default()
            },
            SAMPLE_NOW + 10,
        );
        assert_eq!(
            store
                .providers
                .iter()
                .filter(|p| p.id == "opencodego")
                .count(),
            1
        );

        // Only the failing provider becomes stale; codex stays healthy.
        store.mark_provider_stale("antigravity", SAMPLE_NOW + 20);
        store.mark_provider_stale("opencode", SAMPLE_NOW + 30);
        let opencode = store
            .providers
            .iter()
            .find(|p| p.id == "opencodego")
            .unwrap();
        let codex = store.providers.iter().find(|p| p.id == "codex").unwrap();
        assert!(opencode.stale);
        assert!(!codex.stale, "a healthy provider must not be staled");
        assert!(store.last_poll_ok, "partial failures keep the poll healthy");
        assert_eq!(store.last_poll_secs, SAMPLE_NOW + 30);
        assert_eq!(opencode.windows[0].used_pct, 4.0);
    }

    #[test]
    fn usage_store_json_round_trips() {
        let store = UsageStore {
            providers: vec![ProviderUsage {
                id: "opencodego".to_string(),
                label: "OpenCode".to_string(),
                plan: Some("Go".to_string()),
                context_used_pct: Some(12.5),
                cost_usd: Some(0.42),
                windows: vec![
                    RateWindow {
                        label: "5-hour".to_string(),
                        used_pct: 3.0,
                        resets_at: Some("4h 38m".to_string()),
                        resets_at_secs: Some(SAMPLE_NOW + 16_680),
                        window_minutes: Some(300),
                    },
                    RateWindow {
                        label: "Weekly".to_string(),
                        used_pct: 1.0,
                        resets_at: None,
                        resets_at_secs: None,
                        window_minutes: Some(10_080),
                    },
                ],
                updated_at_secs: SAMPLE_NOW,
                stale: false,
            }],
            last_poll_secs: SAMPLE_NOW,
            last_poll_ok: true,
        };

        let encoded = serde_json::to_string(&store).unwrap();
        let decoded: UsageStore = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, store);

        // Unknown future fields and missing ones stay forward compatible.
        let sparse: UsageStore =
            serde_json::from_str(r#"{"providers":[{"id":"opencodego"}]}"#).unwrap();
        assert_eq!(sparse.providers.len(), 1);
        assert_eq!(sparse.providers[0].id, "opencodego");
        assert!(sparse.providers[0].windows.is_empty());
        assert_eq!(sparse.last_poll_secs, 0);
    }
}
