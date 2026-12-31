use std::{fs::File, sync::Arc};

use eframe::egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Margin, Shadow, Stroke, Style, TextStyle,
    Theme, Ui, vec2,
};

pub struct Look {
    pub bg: Color32,
    pub ink: Color32,
    pub quiet: Color32,
    pub panel: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub edge: Color32,
    pub bar: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub blush: Color32,
    pub select: Color32,
    pub text_value: Color32,
    pub number_value: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Marks a button that destroys something for good. It is darker than the red of ordinary main buttons.
pub const DANGER: Color32 = Color32::from_rgb(140, 0, 26);
/// The red of the toast and of a protected environment. It is the same in both themes.
pub const ALARM: Color32 = rgb(0xb3260f);
pub const BAR_HOVER: Color32 = rgb(0x353c42);

const LIGHT: Look = Look {
    bg: rgb(0xffffff),
    ink: rgb(0x15181b),
    quiet: rgb(0x56606a),
    panel: rgb(0xeceff1),
    hover: rgb(0xf2f4f6),
    line: rgb(0xcfd5d9),
    edge: rgb(0x8a959d),
    bar: rgb(0x15181b),
    accent: rgb(0xb3260f),
    on_accent: rgb(0xffffff),
    blush: rgb(0xfbe4df),
    select: rgb(0xcfe0ec),
    text_value: rgb(0x1f5f8b),
    number_value: rgb(0x7a4a00),
};
const DARK: Look = Look {
    bg: rgb(0x16191c),
    ink: rgb(0xeef1f3),
    quiet: rgb(0xa3adb5),
    panel: rgb(0x1f2428),
    hover: rgb(0x242a2f),
    line: rgb(0x363e45),
    edge: rgb(0x59646d),
    bar: rgb(0x0b0d0f),
    accent: rgb(0xff8a73),
    on_accent: rgb(0x16191c),
    blush: rgb(0x43211b),
    select: rgb(0x2d4a5e),
    text_value: rgb(0x8cc4ea),
    number_value: rgb(0xf0b866),
};

pub fn look(ui: &Ui) -> &'static Look {
    of(ui.visuals().dark_mode)
}

impl Look {
    pub fn method(&self, method: &str) -> Color32 {
        match method {
            "GET" => self.text_value,
            "POST" | "PUT" | "PATCH" => self.number_value,
            "DELETE" => self.accent,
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
    spacing.combo_height = 320.0;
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
    ctx.style_mut_of(Theme::Light, |s| style(s, &LIGHT));
    ctx.style_mut_of(Theme::Dark, |s| style(s, &DARK));
    egui_extras::install_image_loaders(ctx);
}

pub fn of(dark: bool) -> &'static Look {
    if dark { &DARK } else { &LIGHT }
}
