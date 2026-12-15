use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily};

/// Embedded Noto Sans SC subset (ASCII, punctuation, GB2312 and every
/// non-ASCII character used by the UI). Keeps the interface readable on
/// systems without Chinese fonts installed.
const EMBEDDED_CJK: &[u8] = include_bytes!("../assets/NotoSansSC-subset.ttf");

const WINDOWS_CJK_FONTS: &[&str] = &[
    "C:/Windows/Fonts/Deng.ttf",
    "C:/Windows/Fonts/simhei.ttf",
    "C:/Windows/Fonts/simsun.ttc",
];

/// Installs the embedded CJK subset first and, when present, a Windows CJK
/// font as a fallback for characters outside the subset (rare hanzi, etc.).
pub fn install_cjk_font(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "cjk-embedded".to_string(),
        Arc::new(FontData::from_static(EMBEDDED_CJK)),
    );
    for (index, path) in WINDOWS_CJK_FONTS.iter().enumerate() {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                format!("cjk-windows-{index}"),
                Arc::new(FontData::from_owned(bytes)),
            );
            break;
        }
    }
    let has_windows_font = fonts
        .font_data
        .keys()
        .any(|name| name.starts_with("cjk-windows-"));
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        let list = fonts.families.entry(family).or_default();
        list.push("cjk-embedded".to_string());
        if has_windows_font {
            for index in 0..WINDOWS_CJK_FONTS.len() {
                let name = format!("cjk-windows-{index}");
                if fonts.font_data.contains_key(&name) {
                    list.push(name);
                }
            }
        }
    }
    ctx.set_fonts(fonts);
}

pub fn apply_theme(ctx: &egui::Context, dark: bool) {
    let theme = if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(theme);
    let visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    ctx.set_visuals_of(theme, visuals);
}
