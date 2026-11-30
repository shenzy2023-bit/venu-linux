//! The AI Usage slide.
//!
//! Split out of `paint.rs` to keep the frame painter navigable; the drawing
//! itself is unchanged and `golden_usage_*` covers it pixel for pixel.

use super::*;

impl Painter {
    pub(super) fn paint_usage(
        &mut self,
        r: &mut dyn Renderer2D,
        cfg: &AppConfig,
        state: &NotchState,
        body: Rect,
        alpha: f32,
    ) {
        let s = NotchStrings::for_lang(cfg.language);
        let family = &cfg.notch.font_family;
        let store = notify::provider_usage_store().read().clone();
        let providers = notify::visible_providers(&store, &cfg.notch.usage.providers);
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let per_page = layout::usage_rows_per_page(body).max(1);
        let total_pages = providers.len().div_ceil(per_page);
        let page = if total_pages > 0 {
            state.usage_page % total_pages
        } else {
            0
        };
        let is_stale =
            !providers.is_empty() && (providers.iter().any(|p| p.stale) || !store.last_poll_ok);

        self.label(
            r,
            TextBlock {
                family,
                text: s.usage_title,
                size: theme::SIZE_LABEL,
                weight: FontWeight::ExtraBold,
                tracking: theme::TRACK_LABEL,
                max_w: (body.right - body.left - 120.0).max(60.0),
                x: body.left,
                y: body.top,
                color: theme::fade(self.pal.text_lo, alpha * 0.9),
            },
        );

        let mut right_cursor = body.right;
        if total_pages > 1 {
            let (prev_r, next_r) = layout::usage_page_rects(body);
            let btn_bg = theme::fade(self.pal.well, alpha * 1.8);
            self.fill_rrect(r, prev_r, 4.0, btn_bg);
            self.fill_rrect(r, next_r, 4.0, btn_bg);

            let glyph_style = TextStyle {
                family: Some(family.clone()),
                size: 11.5,
                weight: FontWeight::SemiBold,
                align: TextAlign::Center,
                valign: TextVAlign::Center,
                ..Default::default()
            };
            self.draw_text_styled(
                r,
                "\u{2039}",
                &glyph_style,
                prev_r,
                theme::fade(self.pal.text_hi, alpha * 0.85),
            );
            self.draw_text_styled(
                r,
                "\u{203A}",
                &glyph_style,
                next_r,
                theme::fade(self.pal.text_hi, alpha * 0.85),
            );

            let count_rect = Rect::new(prev_r.right, prev_r.top, next_r.left, prev_r.bottom);
            let count_style = TextStyle {
                family: Some(GEIST_MONO.to_string()),
                size: 9.5,
                weight: FontWeight::SemiBold,
                align: TextAlign::Center,
                valign: TextVAlign::Center,
                ..Default::default()
            };
            self.draw_text_styled(
                r,
                &format!("{}/{}", page + 1, total_pages),
                &count_style,
                count_rect,
                theme::fade(self.pal.text_mid, alpha * 0.9),
            );
            right_cursor = prev_r.left - 8.0;
        }

        if is_stale {
            let stale_style = TextStyle {
                family: Some(GEIST_MONO.to_string()),
                size: 8.5,
                weight: FontWeight::Bold,
                align: TextAlign::Center,
                valign: TextVAlign::Center,
                ..Default::default()
            };
            let measured = r.measure_text(s.usage_stale, &stale_style, 100.0);
            let badge_w = (measured.width + 12.0).max(40.0);
            let badge_rect = Rect::new(
                right_cursor - badge_w,
                body.top - 1.0,
                right_cursor,
                body.top + 15.0,
            );
            self.fill_rrect(
                r,
                badge_rect,
                4.0,
                theme::fade([0.96, 0.62, 0.04, 1.0], alpha * 0.22),
            );
            self.draw_text_styled(
                r,
                s.usage_stale,
                &stale_style,
                badge_rect,
                theme::fade([0.98, 0.76, 0.24, 1.0], alpha * 0.95),
            );
        }

        if providers.is_empty() {
            self.label(
                r,
                TextBlock {
                    family,
                    text: s.usage_no_data_title,
                    size: theme::SIZE_BODY,
                    weight: FontWeight::SemiBold,
                    tracking: 0.0,
                    max_w: body.right - body.left,
                    x: body.left,
                    y: body.top + 32.0,
                    color: theme::fade(self.pal.text_hi, alpha * 0.88),
                },
            );
            let hint_style = TextStyle {
                family: Some(family.clone()),
                size: theme::SIZE_LABEL,
                weight: FontWeight::Normal,
                wrap: true,
                ..Default::default()
            };
            self.draw_text_styled(
                r,
                s.usage_no_data_hint,
                &hint_style,
                Rect::new(body.left, body.top + 54.0, body.right, body.bottom),
                theme::fade(self.pal.text_mid, alpha * 0.85),
            );
            return;
        }

        let start = page * per_page;
        let end = (start + per_page).min(providers.len());
        let slice = &providers[start..end];
        let top_y = body.top + 24.0;
        let gap = 5.0;
        let avail_h = (body.bottom - top_y).max(38.0);
        let card_h = ((avail_h - gap * (slice.len().saturating_sub(1) as f32))
            / slice.len() as f32)
            .clamp(38.0, 56.0);

        for (idx, provider) in slice.iter().enumerate() {
            let card_top = top_y + idx as f32 * (card_h + gap);
            let card = Rect {
                left: body.left,
                top: card_top,
                right: body.right,
                bottom: card_top + card_h,
            };
            let accent = usage_provider_color(&provider.id, cfg.notch.accent);
            self.fill_rrect(r, card, 8.0, theme::fade(self.pal.well, alpha * 1.4));

            let compact = card_h < 43.0;
            let hdr_y = card.top + if compact { 3.5 } else { 5.0 };
            let dot_y = hdr_y + 6.5;
            let dot_color = if provider.stale {
                [0.96, 0.62, 0.04, 1.0]
            } else {
                accent
            };
            self.dot(
                r,
                card.left + 10.0,
                dot_y,
                3.0,
                theme::fade(dot_color, alpha),
            );

            let name_style = TextStyle {
                family: Some(family.clone()),
                size: 11.0,
                weight: FontWeight::SemiBold,
                ellipsis: true,
                ..Default::default()
            };
            let name_x = card.left + 18.0;
            let name_m = r.measure_text(&provider.label, &name_style, 130.0);
            self.draw_text_styled(
                r,
                &provider.label,
                &name_style,
                Rect::new(name_x, hdr_y, name_x + 130.0, hdr_y + 15.0),
                theme::fade(self.pal.text_hi, alpha),
            );

            let mut cost_w = 0.0f32;
            if let Some(cost) = provider.cost_usd {
                let cost_txt = format!("${:.2}", cost);
                let cost_style = TextStyle {
                    family: Some(GEIST_MONO.to_string()),
                    size: 9.5,
                    weight: FontWeight::SemiBold,
                    align: TextAlign::Right,
                    ..Default::default()
                };
                cost_w = r.measure_text(&cost_txt, &cost_style, 70.0).width + 8.0;
                self.draw_text_styled(
                    r,
                    &cost_txt,
                    &cost_style,
                    Rect::new(
                        card.right - 78.0,
                        hdr_y + 1.0,
                        card.right - 10.0,
                        hdr_y + 15.0,
                    ),
                    theme::fade(self.pal.text_mid, alpha * 0.9),
                );
            }

            if let Some(plan) = provider
                .plan
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty() && !p.contains('@'))
            {
                let plan_x = name_x + name_m.width.min(120.0) + 7.0;
                let max_plan_w = (card.right - 12.0 - cost_w - plan_x).max(0.0);
                if max_plan_w >= 26.0 {
                    let plan_style = TextStyle {
                        family: Some(GEIST_MONO.to_string()),
                        size: 8.5,
                        weight: FontWeight::SemiBold,
                        align: TextAlign::Center,
                        valign: TextVAlign::Center,
                        ellipsis: true,
                        ..Default::default()
                    };
                    let pm = r.measure_text(plan, &plan_style, max_plan_w - 8.0);
                    let pill_w = (pm.width + 10.0).min(max_plan_w);
                    let pill_rect = Rect::new(plan_x, hdr_y, plan_x + pill_w, hdr_y + 13.0);
                    self.fill_rrect(r, pill_rect, 3.5, theme::fade(self.pal.well, alpha * 2.2));
                    self.draw_text_styled(
                        r,
                        plan,
                        &plan_style,
                        pill_rect,
                        theme::fade(self.pal.text_mid, alpha * 0.9),
                    );
                }
            }

            let inner_w = (card.right - card.left - 20.0).max(40.0);
            let max_windows = if inner_w >= 340.0 { 3 } else { 2 };
            let mut bars: Vec<(String, f32, Option<String>)> = Vec::with_capacity(max_windows);
            for w in provider.windows.iter().take(max_windows) {
                bars.push((
                    crate::notch::usage::localized_window_label(&w.label, cfg.language),
                    w.used_pct,
                    crate::notch::usage::format_window_reset(w, now_secs, cfg.language),
                ));
            }
            if bars.len() < 2 {
                if let Some(ctx) = provider.context_used_pct {
                    bars.push((s.usage_context_short.to_string(), ctx, None));
                }
            }
            if bars.is_empty() {
                continue;
            }

            let bar_bottom = card.bottom - if compact { 4.5 } else { 6.0 };
            let bar_y = bar_bottom - 3.5;
            let metric_top = (bar_y - 12.5).max(hdr_y + 14.0);
            let inner_left = card.left + 10.0;
            let col_gap = 10.0;
            let col_w = if bars.len() > 1 {
                (inner_w - col_gap * (bars.len() - 1) as f32) / bars.len() as f32
            } else {
                inner_w
            };

            for (col_idx, (lbl, raw_pct, reset_opt)) in bars.iter().enumerate() {
                let pct = raw_pct.clamp(0.0, 100.0);
                let col_x = inner_left + col_idx as f32 * (col_w + col_gap);
                let left_txt = format!("{} {:.0}%", lbl, pct);
                let left_style = TextStyle {
                    family: Some(GEIST_MONO.to_string()),
                    size: 8.8,
                    weight: FontWeight::SemiBold,
                    ellipsis: true,
                    tracking: theme::TRACK_LABEL * 0.5,
                    ..Default::default()
                };
                let left_m = r.measure_text(&left_txt, &left_style, col_w);
                let mut left_max = col_w;

                if let Some(reset_txt) = reset_opt.as_deref().filter(|t| !t.is_empty()) {
                    let avail_reset = col_w - left_m.width.min(col_w * 0.65) - 6.0;
                    if avail_reset >= 24.0 {
                        let reset_style = TextStyle {
                            family: Some(GEIST_MONO.to_string()),
                            size: 8.3,
                            weight: FontWeight::Normal,
                            align: TextAlign::Right,
                            ellipsis: true,
                            ..Default::default()
                        };
                        let reset_w = r
                            .measure_text(reset_txt, &reset_style, avail_reset)
                            .width
                            .min(avail_reset);
                        left_max = (col_w - reset_w - 6.0).max(30.0);
                        self.draw_text_styled(
                            r,
                            reset_txt,
                            &reset_style,
                            Rect::new(
                                col_x + col_w - avail_reset,
                                metric_top,
                                col_x + col_w,
                                metric_top + 12.0,
                            ),
                            theme::fade(self.pal.text_mid, alpha * 0.72),
                        );
                    }
                }

                self.draw_text_styled(
                    r,
                    &left_txt,
                    &left_style,
                    Rect::new(col_x, metric_top, col_x + left_max, metric_top + 12.0),
                    theme::fade(self.pal.text_mid, alpha * 0.95),
                );

                let track = Rect::new(col_x, bar_y, col_x + col_w, bar_y + 3.5);
                self.fill_rrect(r, track, 1.75, theme::fade(self.pal.well, alpha * 2.4));

                let fill_color = if provider.stale {
                    [0.85, 0.62, 0.20, 1.0]
                } else if pct >= 90.0 {
                    [0.94, 0.27, 0.27, 1.0]
                } else if pct >= 70.0 {
                    [0.96, 0.62, 0.04, 1.0]
                } else {
                    accent
                };
                let fill_w = col_w * (pct / 100.0);
                if fill_w > 0.5 {
                    let filled = Rect::new(col_x, bar_y, col_x + fill_w, bar_y + 3.5);
                    self.fill_rrect(r, filled, 1.75, theme::fade(fill_color, alpha));
                }
            }
        }
    }
}
