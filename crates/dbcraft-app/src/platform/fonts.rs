use egui::ThemePreference;
use egui_pop_core::fonts::{self as pop_fonts, Face, Weight};
use egui_pop_core::theme::{self, ThemeSpec, Themes};
use serde_json::json;

/// Embedded Noto Sans SC subset (ASCII, punctuation, GB2312 and every
/// non-ASCII character used by the UI). Keeps the interface readable on
/// systems without Chinese fonts installed.
const EMBEDDED_CJK: &[u8] = include_bytes!("../../assets/NotoSansSC-subset.ttf");

/// Reference project's UI stack is `Inter, "Segoe UI", "Microsoft YaHei"`:
/// Inter draws the Latin text (bundled by egui-pop), Windows' Microsoft
/// YaHei draws the Chinese. Bold falls back to the bold face so headings
/// and `.strong()` text keep their weight.
const WINDOWS_FAMILY: &str = "Microsoft YaHei";
const WINDOWS_REGULAR_FONTS: &[&str] = &[
    "C:/Windows/Fonts/msyh.ttc",
    "C:/Windows/Fonts/Deng.ttf",
    "C:/Windows/Fonts/simhei.ttf",
    "C:/Windows/Fonts/simsun.ttc",
];
const WINDOWS_BOLD_FONTS: &[&str] = &["C:/Windows/Fonts/msyhbd.ttc"];

const EMBEDDED_FAMILY: &str = "DBCraftCJK";

/// Type scale aligned with the reference project's CSS: 13px body text,
/// 11px small labels, 16px dialog headings and 13px monospace / editor
/// text (egui-pop defaults to 12.5px monospace and 18px headings).
const FONT_SIZE_OVERRIDES: &[(&str, f32)] = &[
    ("font.size.xs", 11.0),
    ("font.size.s", 12.0),
    ("font.size.m", 13.0),
    ("font.size.l", 15.0),
    ("font.size.xl", 16.0),
    ("font.text-style.monospace", 13.0),
];

/// Dark palette reference, aligned with the Electron project's
/// `D:\\Code\\dbcraft` dark theme (`styles.css` variables and SQL syntax colours).
const DARK_OVERRIDES: &[(&str, &str)] = &[
    ("surface.canvas", "#0b1120"),
    ("surface.panel", "#0d1526"),
    ("surface.raised", "#111c30"),
    ("surface.hover", "#17253d"),
    ("surface.active", "#1f304d"),
    ("surface.overlay", "#0f172a"),
    ("surface.sunken", "#0a1020"),
    ("border.default", "#1e293b"),
    ("border.strong", "#334155"),
    ("text.default", "#e2e8f0"),
    ("text.muted", "#94a3b8"),
    ("text.strong", "#f8fafc"),
    ("text.on-accent", "#f8fafc"),
    ("accent.default", "#38bdf8"),
    ("accent.hover", "#7dd3fc"),
    ("accent.active", "#0ea5e9"),
    ("accent.subtle", "#12314d"),
    ("danger", "#f87171"),
    ("warning", "#fbbf24"),
    ("success", "#34d399"),
    ("info", "#38bdf8"),
    ("focus.ring", "#38bdf8"),
    ("selection", "#1d3b5c"),
    ("editor-frame.rest.fill", "#0f172a"),
    ("editor-frame.rest.border-color", "#1e293b"),
    ("editor.gutter", "#0f172a"),
    ("editor.current-line", "#15243c"),
    ("editor.line-number", "#64748b"),
    ("editor.line-number-active", "#94a3b8"),
    ("editor.cursor", "#e2e8f0"),
    ("editor.selection", "#1d3b5c"),
    ("syntax.plain", "#e2e8f0"),
    ("syntax.keyword", "#7dd3fc"),
    ("syntax.string", "#86efac"),
    ("syntax.number", "#fcd34d"),
    ("syntax.constant", "#fcd34d"),
    ("syntax.escape", "#fcd34d"),
    ("syntax.comment", "#64748b"),
    ("syntax.function", "#c4b5fd"),
    ("syntax.type", "#f0abfc"),
    ("syntax.macro", "#f0abfc"),
    ("syntax.tag", "#7dd3fc"),
    ("syntax.operator", "#cbd5e1"),
    ("syntax.punctuation", "#94a3b8"),
    ("syntax.invalid", "#f87171"),
];

/// Light palette from the same reference project's `[data-theme='light']`.
const LIGHT_OVERRIDES: &[(&str, &str)] = &[
    ("surface.canvas", "#f1f5f9"),
    ("surface.panel", "#f8fafc"),
    ("surface.raised", "#e2e8f0"),
    ("surface.hover", "#e2e8f0"),
    ("surface.active", "#cbd5e1"),
    ("surface.overlay", "#ffffff"),
    ("surface.sunken", "#ffffff"),
    ("border.default", "#cbd5e1"),
    ("border.strong", "#94a3b8"),
    ("text.default", "#0f172a"),
    ("text.muted", "#475569"),
    ("text.strong", "#0f172a"),
    ("text.on-accent", "#ffffff"),
    ("accent.default", "#0284c7"),
    ("accent.hover", "#0369a1"),
    ("accent.active", "#075985"),
    ("accent.subtle", "#e0f2fe"),
    ("danger", "#dc2626"),
    ("warning", "#b45309"),
    ("success", "#047857"),
    ("info", "#0284c7"),
    ("focus.ring", "#0284c7"),
    ("selection", "#bae6fd"),
    ("editor-frame.rest.fill", "#ffffff"),
    ("editor-frame.rest.border-color", "#cbd5e1"),
    ("editor.gutter", "#ffffff"),
    ("editor.current-line", "#eef7ff"),
    ("editor.line-number", "#64748b"),
    ("editor.line-number-active", "#0f172a"),
    ("editor.cursor", "#0f172a"),
    ("editor.selection", "#bae6fd"),
    ("syntax.plain", "#0f172a"),
    ("syntax.keyword", "#0369a1"),
    ("syntax.string", "#047857"),
    ("syntax.number", "#b45309"),
    ("syntax.constant", "#b45309"),
    ("syntax.escape", "#b45309"),
    ("syntax.comment", "#5b677b"),
    ("syntax.function", "#6d28d9"),
    ("syntax.type", "#9d174d"),
    ("syntax.macro", "#9d174d"),
    ("syntax.tag", "#0369a1"),
    ("syntax.operator", "#475569"),
    ("syntax.punctuation", "#64748b"),
    ("syntax.invalid", "#dc2626"),
];

/// Registers the CJK faces with egui-pop's font installer so the theme's
/// UI and monospace chains fall back to them after the bundled Latin faces.
/// Microsoft YaHei (regular + bold) comes first on Windows, matching the
/// reference project; the embedded Noto Sans SC Regular subset covers
/// systems without it.
fn register_cjk_fonts(ctx: &egui::Context) {
    let registered = pop_fonts::registered(ctx);
    if registered
        .iter()
        .any(|face| face.family == EMBEDDED_FAMILY)
    {
        return;
    }
    pop_fonts::register(
        ctx,
        Face::from_static(EMBEDDED_FAMILY, Weight::REGULAR, EMBEDDED_CJK),
    );
    if let Some(path) = WINDOWS_REGULAR_FONTS
        .iter()
        .find(|path| std::path::Path::new(path).is_file())
        && let Ok(bytes) = std::fs::read(*path)
    {
        let is_yahei = path.ends_with("msyh.ttc");
        pop_fonts::register(
            ctx,
            Face::from_owned(WINDOWS_FAMILY, Weight::REGULAR, bytes),
        );
        if is_yahei
            && let Some(bold_path) = WINDOWS_BOLD_FONTS
                .iter()
                .find(|path| std::path::Path::new(path).is_file())
            && let Ok(bold) = std::fs::read(*bold_path)
        {
            pop_fonts::register(
                ctx,
                Face::from_owned(WINDOWS_FAMILY, Weight::BOLD, bold),
            );
        }
    }
}

fn local_font_paths(file_name: &str) -> Vec<String> {
    let mut paths = vec![format!("C:/Windows/Fonts/{file_name}")];
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        paths.push(
            std::path::PathBuf::from(local)
                .join("Microsoft/Windows/Fonts")
                .join(file_name)
                .to_string_lossy()
                .into_owned(),
        );
    }
    paths
}

fn register_font_choice(ctx: &egui::Context, family: &str, files: &[&str]) {
    if pop_fonts::registered(ctx)
        .iter()
        .any(|face| face.family == family)
    {
        return;
    }
    let mut regular = None;
    let mut bold = None;
    for file in files {
        for path in local_font_paths(file) {
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let lower = file.to_ascii_lowercase();
            let is_bold = lower.contains("bold")
                || lower.contains("semibold")
                || lower.ends_with("consolab.ttf");
            if is_bold {
                bold.get_or_insert(bytes);
            } else {
                regular.get_or_insert(bytes);
            }
        }
    }
    if let Some(bytes) = regular {
        pop_fonts::register(ctx, Face::from_owned(family, Weight::REGULAR, bytes));
    }
    if let Some(bytes) = bold {
        pop_fonts::register(ctx, Face::from_owned(family, Weight::BOLD, bytes));
    }
}

fn register_editor_fonts(ctx: &egui::Context) {
    register_font_choice(
        ctx,
        "Consolas",
        &["consola.ttf", "consolab.ttf", "consolai.ttf"],
    );
    register_font_choice(
        ctx,
        "Cascadia Code",
        &[
            "CascadiaCode.ttf",
            "CascadiaCode-Regular.ttf",
            "CascadiaMono.ttf",
            "CascadiaMono-Regular.ttf",
        ],
    );
    register_font_choice(
        ctx,
        "JetBrains Mono",
        &[
            "JetBrainsMono-Regular.ttf",
            "JetBrainsMono-Bold.ttf",
            "JetBrainsMonoNL-Regular.ttf",
        ],
    );
}

/// Sets the native window theme before the window is first shown, matching
/// the egui theme preference (`None` follows the system theme).
pub fn apply_window_theme(window: &winit::window::Window, preference: ThemePreference) {
    window.set_theme(match preference {
        ThemePreference::Light => Some(winit::window::Theme::Light),
        ThemePreference::Dark => Some(winit::window::Theme::Dark),
        ThemePreference::System => None,
    });
}

/// Installs the paired dark / light themes (egui visuals, widgets, fonts and
/// the `egui-pop-editors` SQL editor tokens) using the reference project's
/// palette, then selects the requested theme preference.
pub fn apply_theme(
    ctx: &egui::Context,
    preference: ThemePreference,
    editor_font_size: u32,
    editor_font_family: &str,
) {
    register_cjk_fonts(ctx);
    register_editor_fonts(ctx);
    let registered = pop_fonts::registered(ctx);
    let has_face = |family: &str| registered.iter().any(|face| face.family == family);
    let has_windows_fallback = has_face(WINDOWS_FAMILY);

    let mut ui_families = vec![json!("sans-serif")];
    let mut mono_families: Vec<serde_json::Value> = Vec::new();
    match editor_font_family {
        "consolas" => {
            if has_face("Consolas") {
                mono_families.push(json!("Consolas"));
            }
        }
        "cascadia" => {
            if has_face("Cascadia Code") {
                mono_families.push(json!("Cascadia Code"));
            } else if has_face("Consolas") {
                mono_families.push(json!("Consolas"));
            }
        }
        "jetbrains" => {
            if has_face("JetBrains Mono") {
                mono_families.push(json!("JetBrains Mono"));
            } else if has_face("Consolas") {
                mono_families.push(json!("Consolas"));
            }
        }
        _ => {
            for family in ["Cascadia Code", "JetBrains Mono", "Consolas"] {
                if has_face(family) {
                    mono_families.push(json!(family));
                }
            }
        }
    }
    if has_windows_fallback {
        ui_families.push(json!(WINDOWS_FAMILY));
        mono_families.push(json!(WINDOWS_FAMILY));
    }
    ui_families.push(json!(EMBEDDED_FAMILY));
    mono_families.push(json!("monospace"));
    mono_families.push(json!(EMBEDDED_FAMILY));

    let mut spec = ThemeSpec::new("pop-dark")
        .counterpart("pop-light")
        .override_token("font.family.ui", json!(ui_families))
        .override_token("font.family.mono", json!(mono_families))
        .override_token(
            "font.text-style.monospace",
            json!({ "value": editor_font_size.clamp(8, 48) as f32, "unit": "px" }),
        );
    for (path, size) in FONT_SIZE_OVERRIDES {
        if *path == "font.text-style.monospace" {
            continue;
        }
        spec = spec.override_token(*path, json!({ "value": size, "unit": "px" }));
    }
    for (path, value) in DARK_OVERRIDES {
        spec = spec.override_token(*path, json!(value));
    }
    for (path, value) in LIGHT_OVERRIDES {
        spec = spec.counterpart_override(*path, json!(value));
    }

    let themes = Themes::default();
    theme::install_with(ctx, &themes, &spec);
    theme::set_preference(ctx, preference);
}
