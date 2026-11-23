//! AI Usage settings tab (`codexbar` polling, provider toggles, live store preview).

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Color32, Frame, Margin, RichText, Rounding, Stroke};

use venu_core::config::{SlideKind, UsageConfig};
use venu_core::i18n::{Language, NotchStrings};
use venu_core::notch::usage::{
    format_window_reset, localized_window_label, provider_usage_store, visible_providers,
    UsageStore,
};

use crate::usage_poller::{is_codexbar_available, load_usage_snapshot, usage_snapshot_path};

use super::{theme, PageCtx, SettingsApp, ToggleExt};

const CODEXBAR_PROBE_TTL: Duration = Duration::from_secs(5);

const CANONICAL_PROVIDERS: [(&str, &str, Color32, &str, &str); 4] = [
    (
        "claude",
        "Claude",
        Color32::from_rgb(217, 120, 87),
        "Claude Code & API rate windows",
        "Claude Code ve API limit pencereleri",
    ),
    (
        "codex",
        "Codex",
        Color32::from_rgb(15, 163, 128),
        "OpenAI Codex usage limits",
        "OpenAI Codex kullan\u{0131}m limitleri",
    ),
    (
        "antigravity",
        "Antigravity",
        Color32::from_rgb(99, 102, 242),
        "Antigravity quota windows",
        "Antigravity kota pencereleri",
    ),
    (
        "opencodego",
        "OpenCode",
        Color32::from_rgb(56, 189, 248),
        "OpenCode Go 5h / weekly / monthly limits",
        "OpenCode Go 5 saatlik / haftal\u{0131}k / ayl\u{0131}k limitler",
    ),
];

/// Maps the `opencode` config alias onto its canonical provider id.
fn canonical_provider_id(id: &str) -> &str {
    if id.eq_ignore_ascii_case("opencode") {
        "opencodego"
    } else {
        id
    }
}

impl SettingsApp {
    /// Renders the AI Usage tab under the Slides settings page.
    pub(super) fn tab_slides_usage(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        // Keep the live snapshot fresh while the tab is open: the notch process
        // writes `usage-snapshot.json` and this window re-reads it.
        ui.ctx().request_repaint_after(Duration::from_secs(2));
        Self::deck_hint(ui, cx.cfg, SlideKind::Usage, cx.changed);
        let lang = cx.cfg.language;
        let available = cached_codexbar_probe(ui.ctx(), false);

        Self::section_title(ui, lang.pick("POLLING", "SORGULAMA"));
        draw_codexbar_status_card(ui, lang, available);
        ui.add_space(10.0);

        Self::row_inline(
            ui,
            lang.pick("Automatic polling", "Otomatik sorgulama"),
            |ui| {
                *cx.changed |= ui
                    .toggle(&mut cx.cfg.notch.usage.codexbar_enabled, "")
                    .changed();
            },
        );

        let interval_suffix = lang.pick(" s", " sn");
        Self::row_stacked(
            ui,
            lang.pick("Poll interval", "Sorgulama aral\u{0131}\u{011f}\u{0131}"),
            Some(lang.pick(
                "How often codexbar refreshes rate-limit quotas (15s\u{2013}3600s).",
                "codexbar arac\u{0131}n\u{0131}n kota bilgilerini ne s\u{0131}kl\u{0131}kla yenileyece\u{011f}i (15\u{2013}3600 sn).",
            )),
            |ui| {
                let changed = Self::slider_line(
                    ui,
                    lang.pick("Interval", "Aral\u{0131}k"),
                    egui::Slider::new(
                        &mut cx.cfg.notch.usage.poll_interval_secs,
                        UsageConfig::MIN_POLL_INTERVAL_SECS..=UsageConfig::MAX_POLL_INTERVAL_SECS,
                    )
                    .suffix(interval_suffix),
                );
                if changed {
                    cx.cfg.notch.usage.clamp();
                    *cx.changed = true;
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    for (secs, en_lbl, tr_lbl) in
                        [(30, "30s", "30sn"), (60, "60s", "60sn"), (300, "5m", "5dk")]
                    {
                        let picked = cx.cfg.notch.usage.poll_interval_secs == secs;
                        if Self::segment(ui, lang.pick(en_lbl, tr_lbl), picked).clicked()
                            && !picked
                        {
                            cx.cfg.notch.usage.poll_interval_secs = secs;
                            cx.cfg.notch.usage.clamp();
                            *cx.changed = true;
                        }
                    }
                });
            },
        );

        Self::divider(ui);
        Self::section_title(ui, lang.pick("PROVIDERS", "SA\u{011e}LAYICILAR"));
        draw_provider_toggles(ui, lang, &mut cx.cfg.notch.usage.providers, cx.changed);

        Self::divider(ui);
        Self::section_title(ui, lang.pick("LIVE SNAPSHOT", "CANLI \u{00d6}ZET"));
        draw_live_snapshot(ui, lang, &cx.cfg.notch.usage.providers);
    }
}

fn cached_codexbar_probe(ctx: &egui::Context, force: bool) -> bool {
    let id = egui::Id::new("venu_codexbar_probe");
    let now = Instant::now();
    if !force {
        if let Some((checked_at, cached)) = ctx.data(|d| d.get_temp::<(Instant, bool)>(id)) {
            if now.saturating_duration_since(checked_at) < CODEXBAR_PROBE_TTL {
                return cached;
            }
        }
    }
    let available = is_codexbar_available();
    ctx.data_mut(|d| d.insert_temp(id, (now, available)));
    available
}

fn draw_codexbar_status_card(ui: &mut egui::Ui, lang: Language, available: bool) {
    let (dot_color, title) = if available {
        (
            Color32::from_rgb(52, 211, 153),
            lang.pick("codexbar detected", "codexbar alg\u{0131}land\u{0131}"),
        )
    } else {
        (
            Color32::from_rgb(245, 158, 11),
            lang.pick("codexbar not found", "codexbar bulunamad\u{0131}"),
        )
    };

    Frame::none()
        .fill(theme::surface())
        .rounding(Rounding::same(8.0))
        .stroke(Stroke::new(1.0_f32, theme::divider()))
        .inner_margin(Margin::symmetric(12.0, 9.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (dot_rect, _) =
                    ui.allocate_exact_size(egui::vec2(8.0, 14.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 4.0, dot_color);
                ui.label(RichText::new(title).size(12.5).color(theme::text_primary()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button(lang.pick("Recheck", "Yeniden Kontrol Et"))
                        .clicked()
                    {
                        let _ = cached_codexbar_probe(ui.ctx(), true);
                    }
                    if ui
                        .small_button(lang.pick("Refresh now", "\u{015e}imdi Yenile"))
                        .clicked()
                    {
                        let _ = cached_codexbar_probe(ui.ctx(), true);
                        let _ = crate::ipc::send_control_command("refresh-usage");
                    }
                });
            });
            if !available {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(lang.pick(
                        "Install codexbar or push updates to the local /usage webhook.",
                        "codexbar kurun veya yerel /usage webhook ucuna veri g\u{00f6}nderin.",
                    ))
                    .size(11.0)
                    .color(theme::text_secondary()),
                );
            }
        });
}

fn draw_provider_toggles(
    ui: &mut egui::Ui,
    lang: Language,
    configured: &mut Vec<String>,
    changed: &mut bool,
) {
    for (id, label, color, desc_en, desc_tr) in CANONICAL_PROVIDERS {
        let mut enabled = configured
            .iter()
            .any(|p| canonical_provider_id(p).eq_ignore_ascii_case(id));
        ui.horizontal(|ui| {
            let (dot_rect, _) =
                ui.allocate_exact_size(egui::vec2(10.0, 20.0), egui::Sense::hover());
            ui.painter().circle_filled(dot_rect.center(), 4.0, color);
            ui.vertical(|ui| {
                ui.label(RichText::new(label).size(13.0).color(theme::text_primary()));
                ui.label(
                    RichText::new(lang.pick(desc_en, desc_tr))
                        .size(11.0)
                        .color(theme::text_secondary()),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.toggle(&mut enabled, "").changed() {
                    update_provider_list(configured, id, enabled);
                    *changed = true;
                }
            });
        });
        ui.add_space(8.0);
    }
}

fn update_provider_list(configured: &mut Vec<String>, target_id: &str, enabled: bool) {
    let target = canonical_provider_id(target_id).to_ascii_lowercase();
    let matches_target = |p: &String| canonical_provider_id(p).eq_ignore_ascii_case(&target);
    if enabled {
        if !configured.iter().any(matches_target) {
            configured.push(target_id.to_string());
        }
        let custom: Vec<String> = configured
            .iter()
            .filter(|id| {
                !CANONICAL_PROVIDERS.iter().any(|(canon, _, _, _, _)| {
                    canonical_provider_id(id).eq_ignore_ascii_case(canon)
                })
            })
            .cloned()
            .collect();
        let mut ordered = Vec::with_capacity(configured.len());
        for (canon, _, _, _, _) in CANONICAL_PROVIDERS {
            if configured
                .iter()
                .any(|p| canonical_provider_id(p).eq_ignore_ascii_case(canon))
            {
                ordered.push(canon.to_string());
            }
        }
        ordered.extend(custom);
        *configured = ordered;
    } else {
        configured.retain(|p| !matches_target(p));
    }
}

/// Reads the live usage store for the Settings window.
///
/// The notch process persists `usage-snapshot.json`; this reads it (cached by
/// file mtime so the 2s auto-repaint does not re-parse it every frame) and
/// falls back to the in-process store when no snapshot exists yet.
fn live_usage_store(ctx: &egui::Context) -> UsageStore {
    let path = usage_snapshot_path();
    let Ok(mtime) = std::fs::metadata(&path).and_then(|meta| meta.modified()) else {
        return provider_usage_store().read().clone();
    };
    let id = egui::Id::new("venu_usage_snapshot");
    if let Some((cached_mtime, cached)) =
        ctx.data(|data| data.get_temp::<(SystemTime, UsageStore)>(id))
    {
        if cached_mtime == mtime {
            return cached;
        }
    }
    let store = load_usage_snapshot().unwrap_or_else(|| provider_usage_store().read().clone());
    ctx.data_mut(|data| data.insert_temp(id, (mtime, store.clone())));
    store
}

fn draw_live_snapshot(ui: &mut egui::Ui, lang: Language, configured: &[String]) {
    let store = live_usage_store(ui.ctx());
    let providers = visible_providers(&store, configured);
    let strings = NotchStrings::for_lang(lang);

    if providers.is_empty() {
        ui.label(
            RichText::new(lang.pick(
                "No provider metrics collected yet.",
                "Hen\u{00fc}z sa\u{011f}lay\u{0131}c\u{0131} verisi al\u{0131}nmad\u{0131}.",
            ))
            .size(12.0)
            .color(theme::text_secondary()),
        );
        return;
    }

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    for provider in providers {
        let dot_color = CANONICAL_PROVIDERS
            .iter()
            .find(|(id, _, _, _, _)| {
                canonical_provider_id(id).eq_ignore_ascii_case(canonical_provider_id(&provider.id))
            })
            .map(|(_, _, c, _, _)| *c)
            .unwrap_or(theme::accent());

        let mut parts: Vec<String> = provider
            .windows
            .iter()
            .take(3)
            .map(|w| {
                let mut s = format!(
                    "{} {:.0}%",
                    localized_window_label(&w.label, lang),
                    w.used_pct.clamp(0.0, 100.0)
                );
                if let Some(reset) = format_window_reset(w, now_secs, lang) {
                    s.push_str(" (");
                    s.push_str(&reset);
                    s.push(')');
                }
                s
            })
            .collect();
        if let Some(ctx) = provider.context_used_pct {
            parts.push(format!("{} {:.0}%", strings.usage_context_short, ctx));
        }
        if let Some(cost) = provider.cost_usd {
            parts.push(format!("${cost:.2}"));
        }

        Frame::none()
            .fill(theme::surface())
            .rounding(Rounding::same(8.0))
            .stroke(Stroke::new(1.0_f32, theme::divider()))
            .inner_margin(Margin::symmetric(10.0, 7.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (dot_rect, _) =
                        ui.allocate_exact_size(egui::vec2(8.0, 14.0), egui::Sense::hover());
                    ui.painter()
                        .circle_filled(dot_rect.center(), 3.5, dot_color);
                    ui.label(
                        RichText::new(&provider.label)
                            .size(12.5)
                            .color(theme::text_primary()),
                    );
                    if let Some(plan) = provider
                        .plan
                        .as_deref()
                        .map(str::trim)
                        .filter(|p| !p.is_empty() && !p.contains('@'))
                    {
                        ui.label(
                            RichText::new(plan)
                                .font(egui::FontId::monospace(10.5))
                                .color(theme::text_tertiary()),
                        );
                    }
                    if provider.stale || !store.last_poll_ok {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(strings.usage_stale)
                                    .font(egui::FontId::monospace(10.0))
                                    .color(Color32::from_rgb(245, 158, 11)),
                            );
                        });
                    }
                });
                if !parts.is_empty() {
                    ui.label(
                        RichText::new(parts.join("  \u{00B7}  "))
                            .font(egui::FontId::monospace(11.0))
                            .color(theme::text_secondary()),
                    );
                }
            });
        ui.add_space(6.0);
    }
}
