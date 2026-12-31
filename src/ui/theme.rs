use std::{fs::File, sync::Arc};

use eframe::egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Id, Margin, Shadow, Stroke, Style, TextStyle,
    Theme, ThemePreference, Ui, vec2,
};

pub use super::themes::Look;
use super::themes::{DARK, LIGHT, THEMES, rgb};
use crate::model::ThemeChoice;

/// Marks a button that destroys something for good. It is darker than the red of ordinary main buttons.
pub const DANGER: Color32 = Color32::from_rgb(140, 0, 26);
/// The red of the toast and of a protected environment. It is the same in every theme.
pub const ALARM: Color32 = rgb(0xb3260f);

/// The themes for a light and for a dark Windows. Both are the same unless the theme follows Windows.
type Pair = [&'static Look; 2];

fn pair_id() -> Id {
    Id::unique("theme colours")
}

pub fn look(ui: &Ui) -> &'static Look {
    of(ui.ctx(), ui.visuals().dark_mode)
}
pub fn of(ctx: &Context, dark: bool) -> &'static Look {
    ctx.data(|d| d.get_temp::<Pair>(pair_id())).unwrap_or([&LIGHT, &DARK])[usize::from(dark)]
}

impl Look {
    /// The colour of a status. None means that no reply came.
    pub fn status(&self, status: Option<u16>) -> Color32 {
        match status {
            Some(200..300) => self.good,
            Some(..400) => self.ink,
            _ => self.bad,
        }
    }
    pub fn method(&self, method: &str) -> Color32 {
        match method {
            "GET" => self.reads,
            "POST" | "PUT" | "PATCH" => self.writes,
            "DELETE" => self.bad,
            _ => self.quiet,
        }
    }
}

pub fn strong_family() -> FontFamily {
    FontFamily::Name("strong".into())
}
pub fn strong(size: f32) -> FontId {
    FontId::new(size, strong_family())
}
pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}
pub fn text(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Uses the fonts that come with Windows. Any that are missing fall back to the ones inside egui.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    fonts.families.insert(strong_family(), fonts.families[&FontFamily::Proportional].clone());
    let folder = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let folder = std::path::Path::new(&folder).join("Fonts");
    for (family, file) in
        [(FontFamily::Proportional, "segoeui.ttf"), (strong_family(), "seguisb.ttf"), (FontFamily::Monospace, "consola.ttf")]
    {
        let Ok(opened) = File::open(folder.join(file)) else { continue };
        // SAFETY: Windows keeps its own font files unchanged while they are in use.
        let Ok(map) = (unsafe { memmap2::Mmap::map(&opened) }) else { continue };
        // Consolas sits higher in its line than Segoe UI, so it is moved down to share a baseline.
        let y_offset_factor = if family == FontFamily::Monospace { 0.2 } else { 0.0 };
        let data = FontData::from_blob(Arc::new(map), 0).tweak(FontTweak { y_offset_factor, ..Default::default() });
        fonts.font_data.insert(file.into(), Arc::new(data));
        fonts.families.entry(family).or_default().insert(0, file.into());
    }
    fonts
}

fn style(style: &mut Style, look: &Look) {
    style.text_styles = [
        (TextStyle::Small, text(13.0)),
        (TextStyle::Body, text(14.0)),
        (TextStyle::Button, strong(14.0)),
        (TextStyle::Monospace, mono(13.5)),
        (TextStyle::Heading, strong(18.0)),
    ]
    .into();
    let spacing = &mut style.spacing;
    spacing.item_spacing = vec2(8.0, 8.0);
    spacing.button_padding = vec2(11.0, 5.0);
    spacing.interact_size = vec2(32.0, 32.0);
    spacing.icon_width = 17.0;
    spacing.icon_width_inner = 10.0;
    spacing.combo_height = 420.0;
    spacing.menu_margin = Margin::same(5);
    style.interaction.selectable_labels = false;

    let v = &mut style.visuals;
    v.panel_fill = look.bg;
    v.window_fill = look.bg;
    v.extreme_bg_color = look.bg;
    v.text_edit_bg_color = Some(look.bg);
    v.faint_bg_color = look.panel;
    v.weak_text_color = Some(look.quiet);
    v.selection.bg_fill = look.select;
    v.selection.stroke = Stroke::new(1.0, look.ink);
    v.window_stroke = Stroke::new(1.0, look.edge);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.popup_shadow = Shadow { offset: [0, 6], blur: 24, spread: 0, color: Color32::from_black_alpha(60) };
    v.window_shadow = v.popup_shadow;
    v.text_cursor.stroke = Stroke::new(1.5, look.ink);
    let widgets = &mut v.widgets;
    for (state, fill, edge) in [
        (&mut widgets.noninteractive, look.bg, Stroke::new(1.0, look.line)),
        (&mut widgets.inactive, look.bg, Stroke::new(1.0, look.edge)),
        (&mut widgets.hovered, look.hover, Stroke::new(1.0, look.edge)),
        (&mut widgets.active, look.panel, Stroke::new(2.0, look.accent)),
        (&mut widgets.open, look.panel, Stroke::new(1.0, look.edge)),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = edge;
        state.fg_stroke = Stroke::new(1.0, look.ink);
        state.corner_radius = CornerRadius::same(6);
        state.expansion = 0.0;
    }
}

pub fn install(ctx: &Context) {
    ctx.set_fonts(fonts());
    egui_extras::install_image_loaders(ctx);
}

pub fn apply(ctx: &Context, choice: ThemeChoice) {
    let named = THEMES.iter().find(|(theme, ..)| *theme == choice).map(|(.., look)| *look);
    let pair: Pair = named.map_or([&LIGHT, &DARK], |look| [look, look]);
    ctx.data_mut(|d| d.insert_temp(pair_id(), pair));
    ctx.style_mut_of(Theme::Light, |s| style(s, pair[0]));
    ctx.style_mut_of(Theme::Dark, |s| style(s, pair[1]));
    ctx.set_theme(match named {
        None => ThemePreference::System,
        Some(look) if look.dark => ThemePreference::Dark,
        Some(_) => ThemePreference::Light,
    });
}
