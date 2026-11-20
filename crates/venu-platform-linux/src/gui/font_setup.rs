use eframe::egui;

pub(super) fn setup_custom_fonts(ctx: &egui::Context) {
    ctx.set_fonts(font_definitions());
}

fn font_definitions() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();

    fonts.font_data.insert(
        "PlusJakartaSans".to_owned(),
        egui::FontData::from_static(include_bytes!("../../assets/fonts/PlusJakartaSans.ttf")),
    );
    fonts.font_data.insert(
        "NotoSansDevanagari".to_owned(),
        egui::FontData::from_static(include_bytes!("../../assets/fonts/NotoSansDevanagari.ttf")),
    );

    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, "PlusJakartaSans".to_owned());
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(1, "NotoSansDevanagari".to_owned());

    fonts
        .families
        .entry(egui::FontFamily::Monospace)
        .or_default()
        .insert(1, "NotoSansDevanagari".to_owned());

    // Optional Linux system emoji fallback if installed.
    for path in [
        "/usr/share/fonts/noto/NotoColorEmoji.ttf",
        "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
        "/usr/share/fonts/google-noto-emoji/NotoColorEmoji.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                "NotoColorEmoji".to_owned(),
                egui::FontData::from_owned(bytes),
            );
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .push("NotoColorEmoji".to_owned());
            }
            break;
        }
    }

    fonts
}

#[cfg(test)]
mod tests {
    use super::setup_custom_fonts;
    use eframe::egui::{self, FontId};

    #[test]
    fn production_font_setup_renders_latin_and_devanagari_fallback() {
        let ctx = egui::Context::default();
        setup_custom_fonts(&ctx);

        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.label("Venu settings");
                ui.monospace("CPU 0.0% · नमस्ते");
            });
        });

        assert!(
            !output.shapes.is_empty(),
            "the headless frame should paint text"
        );
        ctx.fonts(|fonts| {
            assert!(fonts.has_glyphs(&FontId::proportional(18.0), "Venu नमस्ते"));
            assert!(fonts.has_glyphs(&FontId::monospace(18.0), "CPU 0.0% नमस्ते"));
            assert!(
                fonts.has_glyphs(&FontId::proportional(16.0), "çğıİöşüÇĞÖŞÜ"),
                "bundled font stack must support all Turkish characters"
            );
        });
    }
}
