//! Flash Screen settings page (General, Content, Style, Animation tabs).

use eframe::egui::{self, Align, Layout, RichText};

use venu_core::config::{AppConfig, FlashAnim, FlashBackground, FlashContent, FlashLayout};
use venu_core::Language;

use super::{color_picker, filedlg, theme, PageCtx, SettingsApp, ToggleExt};

fn flash_interval_text(v: f64, lang: Language) -> String {
    let s = v.round() as u64;
    let sec_sfx = lang.pick("s", "sn");
    let min_sfx = lang.pick("min", "dk");
    let hr_sfx = lang.pick("h", "sa");
    if s < 60 {
        format!("{s} {sec_sfx}")
    } else if s < 3600 {
        if s.is_multiple_of(60) {
            format!("{} {min_sfx}", s / 60)
        } else {
            format!("{:.1} {min_sfx}", s as f64 / 60.0)
        }
    } else {
        let (h, m) = (s / 3600, (s % 3600) / 60);
        if m == 0 {
            format!("{h} {hr_sfx}")
        } else {
            format!("{h} {hr_sfx} {m} {min_sfx}")
        }
    }
}

impl SettingsApp {
    pub(super) fn tab_flash_general(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_flash_master(ui, cx.cfg, cx.changed);
        Self::divider(ui);
        Self::sec_flash_schedule(ui, cx.cfg, cx.changed);
        Self::divider(ui);
        Self::sec_flash_behavior(ui, cx.cfg, cx.changed);
    }

    pub(super) fn tab_flash_content(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_flash_content(ui, cx.cfg, cx.changed);
    }

    pub(super) fn tab_flash_style(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        // An image brings its own look; there is no type to set.
        if cx.cfg.flash.content != FlashContent::Image {
            Self::sec_flash_type(ui, cx.cfg, cx.changed);
            Self::divider(ui);
        }
        Self::sec_flash_backdrop(ui, cx.cfg, cx.changed);
    }

    pub(super) fn tab_flash_animation(ui: &mut egui::Ui, cx: &mut PageCtx<'_>) {
        Self::sec_flash_anim(ui, cx.cfg, cx.changed);
    }

    fn sec_flash_master(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("MASTER SWITCH", "ANA ANAHTAR"));
        if ui
            .toggle(
                &mut cfg.flash.enabled,
                lang.pick(
                    "Show FlashScreen reminders",
                    "H\u{0131}zl\u{0131} hat\u{0131}rlat\u{0131}c\u{0131}lar\u{0131} g\u{00f6}ster",
                ),
            )
            .changed()
        {
            *changed = true;
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(lang.pick(
                "Between flashes nothing is on screen and nothing is rendered. When one is \
                 due, the flash appears at the center of the monitor, stays for its duration, \
                 and leaves — no toast to dismiss, no sound, no click needed.",
                "Hat\u{0131}rlatmalar aras\u{0131}nda ekranda hi\u{00e7}bir \u{015f}ey g\u{00f6}sterilmez. Zaman\u{0131} gelince ekran ortas\u{0131}nda belirir ve s\u{00fc}resi dolunca kendili\u{011f}inden kaybolur.",
            ))
            .size(11.0)
            .color(theme::text_secondary()),
        );
        ui.add_space(10.0);
        if ui
            .button(
                RichText::new(lang.pick(
                    "\u{26a1} Preview a flash now",
                    "\u{26a1} \u{015e}imdi \u{00f6}nizle",
                ))
                .strong(),
            )
            .on_hover_text(lang.pick(
                "Plays one flash immediately — works even with the switch off",
                "Anahtar kapal\u{0131} olsa bile hemen bir hat\u{0131}rlatma g\u{00f6}sterir",
            ))
            .clicked()
        {
            crate::flash::request_flash_preview();
        }
    }

    fn sec_flash_schedule(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("SCHEDULE", "ZAMANLAMA"));

        Self::row_stacked(
            ui,
            lang.pick("Repeat every", "Tekrar aral\u{0131}\u{011f}\u{0131}"),
            Some(lang.pick(
                "How long the screen stays quiet between flashes.",
                "Hat\u{0131}rlatmalar aras\u{0131}nda ekran\u{0131}n sessiz kalaca\u{011f}\u{0131} s\u{00fc}re.",
            )),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (label, secs) in [
                        (lang.pick("30 s", "30 sn"), 30.0),
                        (lang.pick("1 min", "1 dk"), 60.0),
                        (lang.pick("2 min", "2 dk"), 120.0),
                        (lang.pick("5 min", "5 dk"), 300.0),
                        (lang.pick("15 min", "15 dk"), 900.0),
                        (lang.pick("1 hour", "1 saat"), 3600.0),
                    ] {
                        let picked = (cfg.flash.interval_secs - secs).abs() < 1.0;
                        if Self::segment(ui, label, picked).clicked() {
                            cfg.flash.interval_secs = secs;
                            *changed = true;
                        }
                    }
                });
                ui.add_space(8.0);
                let mut secs = cfg.flash.interval_secs.clamp(5.0, 14400.0);
                if ui
                    .add(
                        egui::Slider::new(&mut secs, 5.0..=14400.0)
                            .logarithmic(true)
                            .custom_formatter(|v, _| flash_interval_text(v, lang)),
                    )
                    .changed()
                {
                    cfg.flash.interval_secs = secs;
                    *changed = true;
                }
            },
        );

        Self::row_stacked(
            ui,
            lang.pick("Flash for", "G\u{00f6}r\u{00fc}nme s\u{00fc}resi"),
            Some(lang.pick(
                "How long each flash stays at full presence before it starts to leave.",
                "Her hat\u{0131}rlatman\u{0131}n tam g\u{00f6}r\u{00fc}n\u{00fc}r kalaca\u{011f}\u{0131} s\u{00fc}re.",
            )),
            |ui| {
                if ui
                    .add(
                        egui::Slider::new(&mut cfg.flash.duration_secs, 1.0..=60.0)
                            .suffix(lang.pick(" s", " sn"))
                            .step_by(0.5),
                    )
                    .changed()
                {
                    *changed = true;
                }
            },
        );
    }

    fn sec_flash_content(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("CONTENT", "\u{0130}\u{00c7}ER\u{0130}K"));

        Self::row_stacked(
            ui,
            lang.pick("What appears", "G\u{00f6}sterim t\u{00fc}r\u{00fc}"),
            None,
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for option in FlashContent::ALL {
                        let picked = cfg.flash.content == option;
                        let label = match (lang, option) {
                            (Language::Tr, FlashContent::Text) => "Metin",
                            (Language::Tr, FlashContent::Image) => "G\u{00f6}rsel",
                            (Language::Tr, FlashContent::Both) => "\u{0130}kisi de",
                            _ => option.label(),
                        };
                        if Self::segment(ui, label, picked).clicked() {
                            cfg.flash.content = option;
                            *changed = true;
                        }
                    }
                });
            },
        );

        if cfg.flash.content == FlashContent::Both {
            Self::row_stacked(
                ui,
                lang.pick("Layout", "Yerle\u{015f}im"),
                Some(lang.pick(
                    "How the text sits against the image.",
                    "Metnin g\u{00f6}rsele g\u{00f6}re konumu.",
                )),
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for option in FlashLayout::ALL {
                            let picked = cfg.flash.layout == option;
                            let label = match (lang, option) {
                                (Language::Tr, FlashLayout::TextTop) => "Metin \u{00fc}stte",
                                (Language::Tr, FlashLayout::TextBottom) => "Metin altta",
                                (Language::Tr, FlashLayout::TextLeft) => "Metin solda",
                                (Language::Tr, FlashLayout::TextRight) => "Metin sa\u{011f}da",
                                _ => option.label(),
                            };
                            if Self::segment(ui, label, picked).clicked() {
                                cfg.flash.layout = option;
                                *changed = true;
                            }
                        }
                    });
                },
            );
        }

        let wants_text = cfg.flash.content != FlashContent::Image;
        let wants_image = cfg.flash.content != FlashContent::Text;

        if wants_text {
            Self::row_stacked(
                ui,
                lang.pick("Messages", "Mesajlar"),
                Some(lang.pick(
                    "With more than one, each flash shows the next in turn. Write or paste \
                      anything — Unicode, Devanagari/Hindi, CJK and emoji are supported.",
                    "Birden fazla varsa s\u{0131}rayla g\u{00f6}sterilir.",
                )),
                |ui| {
                    let mut remove: Option<usize> = None;
                    for (i, text) in cfg.flash.texts.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{}.", i + 1))
                                    .size(12.0)
                                    .color(theme::text_tertiary()),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button(lang.pick("Remove", "Kald\u{0131}r")).clicked() {
                                    remove = Some(i);
                                }
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(text)
                                            .desired_width(ui.available_width())
                                            .hint_text(
                                                RichText::new(lang.pick(
                                                    "What should flash across your screen?",
                                                    "Ekranda ne g\u{00f6}r\u{00fc}ns\u{00fc}n?",
                                                ))
                                                .color(theme::text_tertiary()),
                                            ),
                                    )
                                    .changed()
                                {
                                    *changed = true;
                                }
                            });
                        });
                        ui.add_space(4.0);
                    }
                    if let Some(i) = remove {
                        cfg.flash.texts.remove(i);
                        *changed = true;
                    }
                    if ui
                        .add_enabled(
                            cfg.flash.texts.len() < 8,
                            egui::Button::new(lang.pick("Add message", "Mesaj ekle")),
                        )
                        .clicked()
                    {
                        cfg.flash.texts.push(String::new());
                        *changed = true;
                    }
                },
            );
        }

        if wants_image {
            Self::row_stacked(
                ui,
                lang.pick("Images", "G\u{00f6}rseller"),
                Some(lang.pick(
                    "Choose pictures from your PC. With more than one, each flash shows the \
                      next in turn. PNG, JPG, BMP, GIF or WebP.",
                    "Bilgisayar\u{0131}ndan g\u{00f6}rsel se\u{00e7}. PNG, JPG, BMP, GIF veya WebP desteklenir.",
                )),
                |ui| {
                    let mut remove: Option<usize> = None;
                    for (i, path) in cfg.flash.images.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{}.", i + 1))
                                    .size(12.0)
                                    .color(theme::text_tertiary()),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button(lang.pick("Remove", "Kald\u{0131}r")).clicked() {
                                    remove = Some(i);
                                }
                                if ui.button(lang.pick("Browse...", "G\u{00f6}zat...")).clicked() {
                                    if let Some(picked) = filedlg::pick_image(
                                        path,
                                        lang.pick("Choose a flash image", "Hat\u{0131}rlatma G\u{00f6}rseli Se\u{00e7}"),
                                    ) {
                                        *path = picked;
                                        *changed = true;
                                    }
                                }
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(path)
                                            .desired_width(ui.available_width())
                                            .hint_text(
                                                RichText::new("/home/.../flash.jpg")
                                                    .color(theme::text_tertiary()),
                                            ),
                                    )
                                    .changed()
                                {
                                    *changed = true;
                                }
                            });
                        });
                        ui.add_space(4.0);
                    }
                    if let Some(i) = remove {
                        cfg.flash.images.remove(i);
                        *changed = true;
                    }
                    if ui
                        .add_enabled(
                            cfg.flash.images.len() < 8,
                            egui::Button::new(lang.pick("Add image", "G\u{00f6}rsel ekle")),
                        )
                        .clicked()
                    {
                        cfg.flash.images.push(String::new());
                        *changed = true;
                    }
                },
            );

            Self::row_stacked(
                ui,
                lang.pick("Image size", "G\u{00f6}rsel boyutu"),
                Some(lang.pick(
                    "How much of the screen height the image takes up.",
                    "G\u{00f6}rselin ekran y\u{00fc}ksekli\u{011f}ine oran\u{0131}.",
                )),
                |ui| {
                    if ui
                        .add(
                            egui::Slider::new(&mut cfg.flash.image_scale, 0.1..=1.0)
                                .fixed_decimals(2)
                                .suffix("×"),
                        )
                        .changed()
                    {
                        *changed = true;
                    }
                },
            );
        }
    }

    fn sec_flash_type(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("TYPE", "YAZI T\u{0130}P\u{0130}"));

        Self::row_inline(ui, lang.pick("Font Family", "Yaz\u{0131} Tipi"), |ui| {
            let fonts = [
                "Geist",
                "Geist Mono",
                "Segoe UI",
                "Plus Jakarta Sans",
                "Arial",
                "Consolas",
                "Impact",
                "Microsoft YaHei",
                "Yu Gothic",
            ];
            egui::ComboBox::from_id_salt("flash_font_combo")
                .selected_text(cfg.flash.font.family.as_str())
                .show_ui(ui, |ui| {
                    for f in fonts {
                        if ui
                            .selectable_value(&mut cfg.flash.font.family, f.to_string(), f)
                            .clicked()
                        {
                            *changed = true;
                        }
                    }
                });
        });

        Self::row_stacked(
            ui,
            lang.pick("Font Size", "Yaz\u{0131} Boyutu"),
            Some(lang.pick(
                "Flash type runs far larger than the marquees — it is meant to be read from \
                  across the room for a few seconds, not sat next to all day.",
                "Ekran ortas\u{0131}nda birka\u{00e7} saniyede kolayca okunacak b\u{00fc}y\u{00fc}kl\u{00fc}ktedir.",
            )),
            |ui| {
                if ui
                    .add(egui::Slider::new(&mut cfg.flash.font.size, 12.0..=400.0).text("pt"))
                    .changed()
                {
                    *changed = true;
                }
            },
        );

        ui.horizontal(|ui| {
            if ui
                .toggle(&mut cfg.flash.font.bold, lang.pick("Bold", "Kal\u{0131}n"))
                .changed()
            {
                *changed = true;
            }
            ui.add_space(16.0);
            if ui
                .toggle(
                    &mut cfg.flash.font.italic,
                    lang.pick("Italic", "\u{0130}talik"),
                )
                .changed()
            {
                *changed = true;
            }
        });
        ui.add_space(10.0);

        Self::row_stacked(
            ui,
            lang.pick("Text colors", "Metin renkleri"),
            Some(lang.pick(
                "One color is used as-is. With several, each flash takes the next in turn — \
                  or turn Gradient on to sweep all of them across the text at once.",
                "Tek renk do\u{011f}rudan kullan\u{0131}l\u{0131}r; birden fazla renkte s\u{0131}rayla veya gradyan olarak ge\u{00e7}er.",
            )),
            |ui| {
                let mut remove: Option<usize> = None;
                let color_count = cfg.flash.text_colors.len();
                for (i, color) in cfg.flash.text_colors.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{}.", i + 1))
                                .size(12.0)
                                .color(theme::text_tertiary()),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add_enabled(
                                    color_count > 1,
                                    egui::Button::new(lang.pick("Remove", "Kald\u{0131}r")),
                                )
                                .clicked()
                            {
                                remove = Some(i);
                            }
                            if color_picker::color_picker_button(
                                ui,
                                &format!("flash_color_{i}"),
                                color,
                            )
                            .changed()
                            {
                                *changed = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                }
                if let Some(i) = remove {
                    cfg.flash.text_colors.remove(i);
                    *changed = true;
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            cfg.flash.text_colors.len() < 6,
                            egui::Button::new(lang.pick("Add color", "Renk ekle")),
                        )
                        .clicked()
                    {
                        let last = cfg.flash.text_colors.last().copied().unwrap_or([1.0; 4]);
                        let (h, s, v) = color_picker::rgb_to_hsv(last[0], last[1], last[2]);
                        let (r, g, b) = color_picker::hsv_to_rgb((h + 0.12) % 1.0, s, v);
                        cfg.flash.text_colors.push([r, g, b, last[3]]);
                        *changed = true;
                    }
                    ui.add_space(14.0);
                    if ui
                        .add_enabled(
                            cfg.flash.text_colors.len() >= 2,
                            egui::Checkbox::new(
                                &mut cfg.flash.gradient_text,
                                lang.pick("Gradient sweep", "Gradyan ge\u{00e7}i\u{015f}"),
                            ),
                        )
                        .on_hover_text(lang.pick(
                            "Paints every color as one gradient across the text. Each flash \
                             starts the sweep on the next color, so it still changes every turn.",
                            "Metin boyunca t\u{00fc}m renkleri gradyan olarak uygular.",
                        ))
                        .changed()
                    {
                        *changed = true;
                    }
                    ui.add_space(14.0);
                    if ui
                        .toggle(
                            &mut cfg.flash.shine,
                            lang.pick("Shine sweep", "Parlama ge\u{00e7}i\u{015f}i"),
                        )
                        .on_hover_text(lang.pick(
                            "After the text has appeared, a single wave crosses it from the \
                             left end to the right, roughly at reading pace. The Shine speed \
                             control below sets how long that one pass takes.",
                            "Metin g\u{00f6}r\u{00fc}nd\u{00fc}kten sonra soldan sa\u{011f}a tek bir \u{0131}\u{015f}\u{0131}k dalgas\u{0131} ge\u{00e7}er.",
                        ))
                        .changed()
                    {
                        *changed = true;
                    }
                });
            },
        );

        ui.add_enabled_ui(cfg.flash.shine, |ui| {
            Self::row_stacked(
                ui,
                lang.pick("Shine speed", "Parlama h\u{0131}z\u{0131}"),
                Some(lang.pick(
                    "How long the single wave takes to cross the text, once it has settled \
                      on screen. Around a second reads like natural reading pace.",
                    "I\u{015f}\u{0131}k dalgas\u{0131}n\u{0131}n metni ge\u{00e7}me s\u{00fc}resi.",
                )),
                |ui| {
                    if ui
                        .add(
                            egui::Slider::new(&mut cfg.flash.shine_speed_secs, 0.2..=5.0)
                                .suffix(lang.pick(" s", " sn"))
                                .step_by(0.1),
                        )
                        .changed()
                    {
                        *changed = true;
                    }
                },
            );
        });
    }

    fn sec_flash_backdrop(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("BACKGROUND", "ARKA PLAN"));

        Self::row_stacked(
            ui,
            lang.pick("Style", "Stil"),
            Some(lang.pick(
                "Drawn behind the message itself — never the whole screen.",
                "Yaln\u{0131}zca mesaj\u{0131}n arkas\u{0131}na \u{00e7}izilir — t\u{00fc}m ekran\u{0131} kaplamaz.",
            )),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for option in FlashBackground::ALL {
                        let picked = cfg.flash.bg_kind == option;
                        let label = match (lang, option) {
                            (Language::Tr, FlashBackground::Transparent) => "\u{015e}effaf",
                            (Language::Tr, FlashBackground::Frosted) => "Buzlu",
                            (Language::Tr, FlashBackground::White) => "Beyaz",
                            (Language::Tr, FlashBackground::Dark) => "Koyu",
                            (Language::Tr, FlashBackground::Blur) => "Bulan\u{0131}k",
                            _ => option.label(),
                        };
                        if Self::segment(ui, label, picked).clicked() {
                            cfg.flash.bg_kind = option;
                            *changed = true;
                        }
                    }
                });
            },
        );

        Self::row_stacked(
            ui,
            lang.pick("Effectiveness", "Etki Yo\u{011f}unlu\u{011f}u"),
            Some(lang.pick(
                "0% is invisible; 100% is the full effect. For Frosted and Blur this also \
                  scales how strong the blur is.",
                "%0 g\u{00f6}r\u{00fc}nmez, %100 tam etkidir.",
            )),
            |ui| {
                let mut pct = (cfg.flash.bg_strength.clamp(0.0, 1.0) * 100.0).round() as i32;
                if ui
                    .add(
                        egui::Slider::new(&mut pct, 0..=100)
                            .custom_formatter(|v, _| format!("{}%", v.round() as i64)),
                    )
                    .changed()
                {
                    cfg.flash.bg_strength = pct as f32 / 100.0;
                    *changed = true;
                }
            },
        );

        Self::row_stacked(
            ui,
            lang.pick("Padding", "\u{0130}\u{00e7} Bo\u{015f}luk"),
            Some(lang.pick(
                "How far the background reaches beyond the message, on every side. Small hugs \
                  the text; large makes a broad plate of it.",
                "Arka plan\u{0131}n mesaj\u{0131}n her yan\u{0131}ndan ta\u{015f}ma miktar\u{0131}.",
            )),
            |ui| {
                if ui
                    .add(egui::Slider::new(&mut cfg.flash.bg_padding, 0.0..=200.0).suffix(" px"))
                    .changed()
                {
                    *changed = true;
                }
            },
        );

        if cfg.flash.bg_kind.samples_desktop() {
            ui.label(
                RichText::new(lang.pick(
                    "While Frosted or Blur is on, the flash is kept out of screenshots and \
                     screen sharing — that is what stops the blur from sampling itself and \
                     smearing. Switch to any other style to be captured again.",
                    "Buzlu veya Bulan\u{0131}k se\u{00e7}iliyken uyar\u{0131} kendini \u{00f6}rneklememek i\u{00e7}in ekran yakalaman\u{0131}n d\u{0131}\u{015f}\u{0131}nda tutulur.",
                ))
                .size(11.0)
                .color(theme::text_secondary()),
            );
        }
    }

    fn sec_flash_anim(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("ANIMATION", "AN\u{0130}MASYON"));

        Self::row_stacked(
            ui,
            lang.pick("Style", "Stil"),
            Some(lang.pick(
                "How the flash arrives — and how it leaves. Each style covers both halves.",
                "Hat\u{0131}rlatman\u{0131}n ekrana giri\u{015f} ve \u{00e7}\u{0131}k\u{0131}\u{015f} bi\u{00e7}imi.",
            )),
            |ui| {
                egui::ComboBox::from_id_salt("flash_anim_combo")
                    .selected_text(cfg.flash.anim.label())
                    .show_ui(ui, |ui| {
                        for anim in FlashAnim::ALL {
                            if ui
                                .selectable_value(&mut cfg.flash.anim, anim, anim.label())
                                .clicked()
                            {
                                *changed = true;
                            }
                        }
                    });
            },
        );

        Self::row_stacked(
            ui,
            lang.pick("Animation length", "Animasyon s\u{00fc}resi"),
            Some(lang.pick(
                "Short is snappy, long is smooth. Applies to the entry and the exit alike.",
                "K\u{0131}sa de\u{011f}erler seri, uzun de\u{011f}erler ak\u{0131}c\u{0131}d\u{0131}r.",
            )),
            |ui| {
                if ui
                    .add(
                        egui::Slider::new(&mut cfg.flash.anim_speed_secs, 0.1..=3.0)
                            .suffix(lang.pick(" s", " sn"))
                            .step_by(0.05),
                    )
                    .changed()
                {
                    *changed = true;
                }
            },
        );
    }

    fn sec_flash_behavior(ui: &mut egui::Ui, cfg: &mut AppConfig, changed: &mut bool) {
        let lang = cfg.language;
        Self::section_title(ui, lang.pick("ON SCREEN", "EKRANDA"));

        Self::row_inline(ui, lang.pick("Monitor", "Monit\u{00f6}r"), |ui| {
            let monitors = Vec::<venu_core::notch::layout::Rect>::new();
            let current = cfg
                .flash
                .monitor_index
                .min(monitors.len().saturating_sub(1));
            let disp = lang.pick("Display", "Ekran");
            let label = monitors
                .get(current)
                .map(|m| {
                    format!(
                        "{disp} {} \u{2014} {}x{}",
                        current + 1,
                        m.right - m.left,
                        m.bottom - m.top
                    )
                })
                .unwrap_or_else(|| format!("{disp} 1"));

            egui::ComboBox::from_id_salt("flash_monitor_combo")
                .selected_text(label)
                .show_ui(ui, |ui| {
                    for (i, m) in monitors.iter().enumerate() {
                        let text = format!(
                            "{disp} {} \u{2014} {}x{}",
                            i + 1,
                            m.right - m.left,
                            m.bottom - m.top
                        );
                        if ui
                            .selectable_value(&mut cfg.flash.monitor_index, i, text)
                            .clicked()
                        {
                            *changed = true;
                        }
                    }
                });
        });

        Self::row_inline(
            ui,
            lang.pick("Always On Top", "Her Zaman \u{00dc}stte"),
            |ui| {
                if ui
                .toggle(&mut cfg.flash.always_on_top, "")
                .on_hover_text(lang.pick(
                    "Keep the flash above all open windows",
                    "Hat\u{0131}rlatmay\u{0131} t\u{00fc}m pencerelerin \u{00fc}st\u{00fc}nde tut",
                ))
                .changed()
            {
                *changed = true;
            }
            },
        );

        Self::row_inline(
            ui,
            lang.pick(
                "Click-Through Mode",
                "T\u{0131}klama Ge\u{00e7}i\u{015f} Modu",
            ),
            |ui| {
                if ui
                    .toggle(&mut cfg.flash.click_through, "")
                    .on_hover_text(lang.pick(
                        "Let clicks pass through the flash to whatever is underneath",
                        "T\u{0131}klamalar\u{0131}n alttaki pencereye ge\u{00e7}mesine izin ver",
                    ))
                    .changed()
                {
                    *changed = true;
                }
            },
        );
    }
}
