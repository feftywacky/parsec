use gpui::prelude::FluentBuilder;
use gpui::*;

const fn hex(v: u32) -> Rgba {
    Rgba { r: ((v >> 16) & 0xff) as f32 / 255., g: ((v >> 8) & 0xff) as f32 / 255., b: (v & 0xff) as f32 / 255., a: 1. }
}

const fn alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a, ..c }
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

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub const ALL: [Appearance; 3] = [Appearance::System, Appearance::Light, Appearance::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Appearance::System => "System",
            Appearance::Light => "Light",
            Appearance::Dark => "Dark",
        }
    }

    pub fn is_dark(self, system: WindowAppearance) -> bool {
        match self {
            Appearance::System => matches!(system, WindowAppearance::Dark | WindowAppearance::VibrantDark),
            Appearance::Light => false,
            Appearance::Dark => true,
        }
    }

    pub fn forced(self) -> Option<WindowAppearance> {
        match self {
            Appearance::System => None,
            Appearance::Light => Some(WindowAppearance::Light),
            Appearance::Dark => Some(WindowAppearance::Dark),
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

pub fn dot(color: Rgba) -> Div {
    div().size(px(8.)).rounded_full().bg(color).flex_none()
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, enabled: bool) -> Stateful<Div> {
    let b = div()
        .id(id)
        .px_2()
        .h(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .border_1()
        .border_color(pal().border)
        .bg(pal().raised)
        .whitespace_nowrap()
        .text_color(if enabled { pal().text } else { pal().muted })
        .child(label.into());
    if enabled { b.cursor_pointer().hover(|s| s.bg(pal().selected)) } else { b.opacity(0.6) }
}

pub fn small_button(id: impl Into<ElementId>, label: &'static str) -> Stateful<Div> {
    button(id, label, true).h(px(18.)).px_1p5()
}

pub fn segment(id: impl Into<ElementId>, label: &'static str, active: bool, on: Rgba, on_text: Rgba, enabled: bool) -> Stateful<Div> {
    let b = div()
        .id(id)
        .flex_1()
        .h(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .bg(if active { on } else { pal().raised })
        .text_color(if active { on_text } else { pal().muted })
        .child(label);
    if enabled { b.cursor_pointer().hover(|s| s.border_1().border_color(pal().text.opacity(0.35))) } else { b.opacity(0.5) }
}

pub fn checkbox(id: impl Into<ElementId>, label: &'static str, checked: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1p5()
        .cursor_pointer()
        .child(
            div()
                .size(px(14.))
                .rounded(px(3.))
                .border_1()
                .border_color(pal().border)
                .bg(if checked { pal().accent } else { pal().raised })
                .flex()
                .items_center()
                .justify_center()
                .text_color(pal().on_fill)
                .text_size(px(10.))
                .child(if checked { "✓" } else { "" }),
        )
        .child(label)
}

pub struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(px(4.))
            .bg(pal().popover)
            .border_1()
            .border_color(pal().border)
            .text_color(pal().text)
            .text_size(px(13.))
            .children(self.0.split('\n').map(|line| div().child(SharedString::from(line.to_string()))).collect::<Vec<_>>())
    }
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

pub fn tabs<F, L>(labels: &[&'static str], selected: usize, on_select: F) -> Div
where
    F: Fn(usize) -> L,
    L: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    div().flex().h(px(28.)).flex_none().border_b_1().border_color(pal().border).children(labels.iter().enumerate().map(|(i, label)| {
        div()
            .id(ElementId::Name(format!("tab-{label}").into()))
            .px_3()
            .h_full()
            .flex()
            .items_center()
            .cursor_pointer()
            .text_color(if i == selected { pal().text } else { pal().muted })
            .when(i == selected, |d| d.border_b_2().border_color(pal().accent))
            .hover(|s| s.text_color(pal().text))
            .on_click(on_select(i))
            .child(*label)
    }))
}

pub fn slider(id: &'static str, fraction: f32, label: String, bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>) -> Stateful<Div> {
    let fraction = fraction.clamp(0., 1.);
    div()
        .id(id)
        .relative()
        .flex_1()
        .h(px(22.))
        .rounded(px(3.))
        .bg(pal().raised)
        .border_1()
        .border_color(pal().border)
        .cursor_pointer()
        .child(canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {}).absolute().size_full())
        .child(div().absolute().left_0().top_0().bottom_0().w(relative(fraction)).rounded(px(3.)).bg(pal().accent.opacity(0.25)))
        .child(div().absolute().top_0().bottom_0().left(relative(fraction)).w(px(3.)).ml(px(-1.5)).bg(pal().accent))
        .child(div().absolute().size_full().flex().items_center().justify_center().text_color(pal().text).child(label))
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

pub fn popup(child: impl IntoElement) -> Deferred {
    deferred(
        anchored().snap_to_window_with_margin(px(8.)).child(
            div().occlude().mt_1().p_1().rounded(px(4.)).bg(pal().popover).border_1().border_color(pal().border).shadow_md().child(child),
        ),
    )
    .with_priority(2)
}

pub fn menu_item(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_0p5()
        .rounded(px(3.))
        .cursor_pointer()
        .whitespace_nowrap()
        .text_color(if selected { pal().accent } else { pal().text })
        .hover(|s| s.bg(pal().selected))
        .child(label.into())
}

pub fn dropdown(id: impl Into<ElementId>, label: impl Into<SharedString>, width: f32) -> Stateful<Div> {
    dropdown_fit(id, label).w(px(width))
}

pub fn dropdown_fit(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div().id(id).group("dropdown").h(px(22.)).flex().items_center().cursor_pointer().child(
        div()
            .flex()
            .items_center()
            .gap_1p5()
            .h_full()
            .min_w_0()
            .px_1p5()
            .rounded(px(3.))
            .group_hover("dropdown", |s| s.bg(pal().raised))
            .child(div().min_w_0().whitespace_nowrap().overflow_hidden().child(label.into()))
            .child(txt("▾", pal().muted)),
    )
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
