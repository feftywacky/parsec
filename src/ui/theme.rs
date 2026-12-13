use gpui::prelude::FluentBuilder;
use gpui::*;

const fn hex(v: u32) -> Rgba {
    Rgba { r: ((v >> 16) & 0xff) as f32 / 255., g: ((v >> 8) & 0xff) as f32 / 255., b: (v & 0xff) as f32 / 255., a: 1. }
}

pub const BG: Rgba = hex(0x1F2023);
pub const RAISED: Rgba = hex(0x282A2E);
pub const SUNKEN: Rgba = hex(0x191A1D);
pub const BORDER: Rgba = hex(0x34373C);
pub const TEXT: Rgba = hex(0xD3D6DA);
pub const MUTED: Rgba = hex(0x868C95);
pub const BID: Rgba = hex(0x5CC299);
pub const ASK: Rgba = hex(0xDC707D);
pub const WARN: Rgba = hex(0xD2AE6D);
pub const ACCENT: Rgba = hex(0x8AA4C8);
pub const BID_MUTED: Rgba = hex(0x2C443D);
pub const ASK_MUTED: Rgba = hex(0x493237);
pub const SEGMENT_ON: Rgba = hex(0x3C3F45);
pub const GRID: Rgba = hex(0x2A2C31);
pub const CHIP: Rgba = hex(0x32353A);
pub const AXIS_MAJOR: Rgba = hex(0xB2B7BE);

pub fn signed(value: i64) -> Rgba {
    if value >= 0 { BID } else { ASK }
}

pub fn txt(text: impl Into<SharedString>, color: Rgba) -> Div {
    div().text_color(color).whitespace_nowrap().child(text.into())
}

pub fn slot(text: impl Into<SharedString>, color: Rgba, width: f32, right: bool) -> Div {
    let d = txt(text, color).w(px(width)).flex_none().overflow_hidden();
    if right { d.flex().justify_end() } else { d }
}

pub fn stat(label: &str, value: impl Into<SharedString>, color: Rgba, width: f32) -> Div {
    div().flex().gap_1p5().items_center().child(txt(label.to_string(), MUTED)).child(slot(value, color, width, false))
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
        .border_color(BORDER)
        .bg(RAISED)
        .whitespace_nowrap()
        .text_color(if enabled { TEXT } else { MUTED })
        .child(label.into());
    if enabled { b.cursor_pointer().hover(|s| s.bg(SEGMENT_ON)) } else { b.opacity(0.6) }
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
        .bg(if active { on } else { RAISED })
        .text_color(if active { on_text } else { MUTED })
        .child(label);
    if enabled { b.cursor_pointer().hover(|s| s.border_1().border_color(TEXT.opacity(0.35))) } else { b.opacity(0.5) }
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
                .border_color(BORDER)
                .bg(if checked { ACCENT } else { RAISED })
                .flex()
                .items_center()
                .justify_center()
                .text_color(BG)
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
            .bg(RAISED)
            .border_1()
            .border_color(BORDER)
            .text_color(TEXT)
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
    div().flex().h(px(28.)).flex_none().border_b_1().border_color(BORDER).children(labels.iter().enumerate().map(|(i, label)| {
        div()
            .id(ElementId::Name(format!("tab-{label}").into()))
            .px_3()
            .h_full()
            .flex()
            .items_center()
            .cursor_pointer()
            .text_color(if i == selected { TEXT } else { MUTED })
            .when(i == selected, |d| d.border_b_2().border_color(ACCENT))
            .hover(|s| s.text_color(TEXT))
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
        .bg(RAISED)
        .border_1()
        .border_color(BORDER)
        .cursor_pointer()
        .child(canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {}).absolute().size_full())
        .child(div().absolute().left_0().top_0().bottom_0().w(relative(fraction)).rounded(px(3.)).bg(ACCENT.opacity(0.25)))
        .child(div().absolute().top_0().bottom_0().left(relative(fraction)).w(px(3.)).ml(px(-1.5)).bg(ACCENT))
        .child(div().absolute().size_full().flex().items_center().justify_center().text_color(TEXT).child(label))
}

pub fn panel() -> Div {
    div().flex().flex_col().overflow_hidden().border_1().border_color(BORDER).bg(BG)
}

pub fn popup(child: impl IntoElement) -> Deferred {
    deferred(
        anchored().snap_to_window_with_margin(px(8.)).child(
            div().occlude().mt_1().p_1().rounded(px(4.)).bg(RAISED).border_1().border_color(BORDER).shadow_md().child(child),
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
        .text_color(if selected { ACCENT } else { TEXT })
        .hover(|s| s.bg(SEGMENT_ON))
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
            .group_hover("dropdown", |s| s.bg(RAISED))
            .child(div().min_w_0().whitespace_nowrap().overflow_hidden().child(label.into()))
            .child(txt("▾", MUTED)),
    )
}

pub fn ui_font() -> Font {
    static FAMILY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let family = FAMILY.get_or_init(|| std::env::var("PARSEC_FONT").ok().filter(|f| !f.is_empty()).unwrap_or_else(|| "Avenir Next".into()));
    Font { weight: FontWeight::MEDIUM, ..font(family.clone()) }
}

pub fn text_width(window: &Window, text: &str, size: f32) -> f32 {
    let run = TextRun { len: text.len(), font: ui_font(), color: TEXT.into(), background_color: None, underline: None, strikethrough: None };
    f32::from(window.text_system().shape_line(text.to_string().into(), px(size), &[run], None).width)
}
