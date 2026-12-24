use gpui::*;

const fn hex(v: u32) -> Rgba {
    Rgba { r: ((v >> 16) & 0xff) as f32 / 255., g: ((v >> 8) & 0xff) as f32 / 255., b: (v & 0xff) as f32 / 255., a: 1. }
}

const fn alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a, ..c }
}

pub fn mix(from: Rgba, to: Rgba, t: f32) -> Rgba {
    let part = |a: f32, b: f32| a + (b - a) * t;
    Rgba { r: part(from.r, to.r), g: part(from.g, to.g), b: part(from.b, to.b), a: part(from.a, to.a) }
}

pub struct Palette {
    pub canvas: Rgba,
    pub bg: Rgba,
    pub sunken: Rgba,
    pub raised: Rgba,
    pub popover: Rgba,
    pub selected: Rgba,
    pub hover: Rgba,
    pub border: Rgba,
    pub grid: Rgba,
    pub chip: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub faint: Rgba,
    pub axis: Rgba,
    pub accent: Rgba,
    pub on_fill: Rgba,
    pub bid: Rgba,
    pub ask: Rgba,
    pub warn: Rgba,
    pub bid_soft: Rgba,
    pub ask_soft: Rgba,
    pub crosshair: Rgba,
    pub measure: Rgba,
    pub scrim: Rgba,
}

const DARK_BID: Rgba = hex(0x3FD3B0);
const DARK_ASK: Rgba = hex(0xEE6F86);
const LIGHT_BID: Rgba = hex(0x087F62);
const LIGHT_ASK: Rgba = hex(0xC4365A);

pub const DARK: Palette = Palette {
    canvas: hex(0x0A1216),
    bg: hex(0x0F1A1F),
    sunken: hex(0x0A1216),
    raised: hex(0x17242A),
    popover: hex(0x16252B),
    selected: hex(0x203139),
    hover: Rgba { r: 1., g: 1., b: 1., a: 0.05 },
    border: hex(0x1E2C33),
    grid: hex(0x142228),
    chip: hex(0x22343C),
    text: hex(0xF2F7F7),
    muted: hex(0x8FA0A3),
    faint: hex(0x44575C),
    axis: hex(0xC3D0D2),
    accent: hex(0x50D2C1),
    on_fill: hex(0x062019),
    bid: DARK_BID,
    ask: DARK_ASK,
    warn: hex(0xF2C66D),
    bid_soft: alpha(DARK_BID, 0.14),
    ask_soft: alpha(DARK_ASK, 0.14),
    crosshair: hex(0x7F9396),
    measure: hex(0x1B6F68),
    scrim: Rgba { r: 0., g: 0., b: 0., a: 0.6 },
};

pub const LIGHT: Palette = Palette {
    canvas: hex(0xEBF2F2),
    bg: hex(0xFAFDFD),
    sunken: hex(0xEBF2F2),
    raised: hex(0xEEF4F4),
    popover: hex(0xFFFFFF),
    selected: hex(0xDDE9E9),
    hover: Rgba { r: 0., g: 0., b: 0., a: 0.04 },
    border: hex(0xDCE7E7),
    grid: hex(0xEAF2F2),
    chip: hex(0xDCE8E8),
    text: hex(0x0C1D22),
    muted: hex(0x52676B),
    faint: hex(0xAFC0C2),
    axis: hex(0x2E4247),
    accent: hex(0x0B8275),
    on_fill: hex(0xFFFFFF),
    bid: LIGHT_BID,
    ask: LIGHT_ASK,
    warn: hex(0x97650C),
    bid_soft: alpha(LIGHT_BID, 0.12),
    ask_soft: alpha(LIGHT_ASK, 0.12),
    crosshair: hex(0x95A7AA),
    measure: hex(0x0A7468),
    scrim: Rgba { r: 0., g: 0., b: 0., a: 0.28 },
};

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Light,
    Dark,
}

impl Appearance {
    pub fn of(system: WindowAppearance) -> Self {
        if matches!(system, WindowAppearance::Dark | WindowAppearance::VibrantDark) { Appearance::Dark } else { Appearance::Light }
    }

    pub fn flipped(self) -> Self {
        match self {
            Appearance::Light => Appearance::Dark,
            Appearance::Dark => Appearance::Light,
        }
    }

    pub fn window(self) -> WindowAppearance {
        match self {
            Appearance::Light => WindowAppearance::Light,
            Appearance::Dark => WindowAppearance::Dark,
        }
    }
}

static DARK_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn pal() -> &'static Palette {
    if DARK_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) { &DARK } else { &LIGHT }
}

pub fn set_dark(dark: bool) -> bool {
    DARK_ACTIVE.swap(dark, std::sync::atomic::Ordering::Relaxed) != dark
}

pub const COLUMN_GAP: f32 = 8.;
pub const TEXT: f32 = 13.;
pub const SMALL: f32 = 12.;
pub const LINE: f32 = 18.;

pub fn wash(strength: f32) -> Rgba {
    pal().text.opacity(strength)
}

pub fn signed(value: i64) -> Rgba {
    if value >= 0 { pal().bid } else { pal().ask }
}

pub fn txt(text: impl Into<SharedString>, color: Rgba) -> Div {
    div().text_color(color).whitespace_nowrap().child(text.into())
}

pub fn slot(text: impl Into<SharedString>, color: Rgba, width: f32, right: bool) -> Div {
    let d = txt(text, color).w(px(width)).flex_none().overflow_hidden();
    if right { d.flex().justify_end() } else { d }
}

pub fn stat(label: &str, value: impl Into<SharedString>, color: Rgba, width: f32) -> Div {
    div().flex().gap_1p5().items_center().child(txt(label.to_string(), pal().muted)).child(slot(value, color, width, false))
}

pub struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(6.))
            .rounded(px(6.))
            .shadow_md()
            .bg(pal().popover)
            .border_1()
            .border_color(pal().border)
            .text_color(pal().text)
            .font_family(ui_font().family)
            .font_weight(FontWeight::MEDIUM)
            .text_size(px(SMALL))
            .line_height(px(17.))
            .children(self.0.split('\n').map(|line| div().child(SharedString::from(line.to_string()))).collect::<Vec<_>>())
    }
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

pub fn panel() -> Div {
    div().flex().flex_col().overflow_hidden().border_1().border_color(pal().canvas).bg(pal().bg)
}

pub fn fit_columns<const N: usize>(available: f32, cols: [(&'static str, f32, f32); N]) -> [(&'static str, f32); N] {
    let gaps = COLUMN_GAP * N.saturating_sub(1) as f32;
    let (full, least) = cols.iter().fold((gaps, gaps), |(f, l), c| (f + c.1, l + c.2));
    let keep = if full > least { ((available - least) / (full - least)).clamp(0., 1.) } else { 1. };
    cols.map(|(name, width, min)| (name, min + (width - min) * keep))
}

pub fn columns_width(cols: &[(&'static str, f32)]) -> f32 {
    cols.iter().map(|c| c.1).sum::<f32>() + COLUMN_GAP * cols.len().saturating_sub(1) as f32
}

pub fn scroll_bar(handle: &ScrollHandle, axis: Axis) -> impl IntoElement + use<> {
    let handle = handle.clone();
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let (track, hidden, offset) = match axis {
                Axis::Horizontal => (f32::from(b.size.width), f32::from(handle.max_offset().x), f32::from(handle.offset().x)),
                Axis::Vertical => (f32::from(b.size.height), f32::from(handle.max_offset().y), f32::from(handle.offset().y)),
            };
            if hidden <= 1. || track <= 0. {
                return;
            }
            let length = (track * track / (track + hidden)).max(24.).min(track);
            let start = (-offset / hidden).clamp(0., 1.) * (track - length);
            let thumb = match axis {
                Axis::Horizontal => Bounds::new(point(b.left() + px(start), b.bottom() - px(4.)), size(px(length), px(4.))),
                Axis::Vertical => Bounds::new(point(b.right() - px(4.), b.top() + px(start)), size(px(4.), px(length))),
            };
            window.paint_quad(fill(thumb, pal().muted.opacity(0.5)).corner_radii(px(2.)));
        },
    )
    .absolute()
    .inset_0()
}

pub fn scroll_y(id: &'static str, handle: &ScrollHandle, child: impl IntoElement) -> Div {
    div()
        .size_full()
        .relative()
        .child(div().id(id).size_full().overflow_y_scroll().restrict_scroll_to_axis().track_scroll(handle).child(child))
        .child(scroll_bar(handle, Axis::Vertical))
}

pub fn ui_font() -> Font {
    static FAMILY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let family = FAMILY.get_or_init(|| std::env::var("PARSEC_FONT").ok().filter(|f| !f.is_empty()).unwrap_or_else(|| "Avenir Next".into()));
    Font { weight: FontWeight::MEDIUM, ..font(family.clone()) }
}

pub fn text_width(window: &Window, text: &str, size: f32) -> f32 {
    let run = TextRun { len: text.len(), font: ui_font(), color: pal().text.into(), background_color: None, underline: None, strikethrough: None };
    f32::from(window.text_system().shape_line(text.to_string().into(), px(size), &[run], None).width)
}

pub fn wrapped_height(window: &Window, text: &str, width: f32) -> f32 {
    let run = TextRun { len: text.len(), font: ui_font(), color: pal().text.into(), background_color: None, underline: None, strikethrough: None };
    let lines = window.text_system().shape_text(text.to_string().into(), px(TEXT), &[run], Some(px(width)), None).unwrap_or_default();
    lines.iter().map(|line| f32::from(line.size(px(LINE)).height)).sum::<f32>().max(LINE)
}

pub fn text_nudge(window: &Window, size: f32) -> f32 {
    let system = window.text_system();
    let (font, size) = (system.resolve_font(&ui_font()), px(size));
    let (ascent, descent, cap) = (system.ascent(font, size), system.descent(font, size), system.cap_height(font, size));
    (f32::from(cap) - f32::from(ascent) + f32::from(descent).abs()) / 2.
}
