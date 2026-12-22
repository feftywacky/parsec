use super::icons::{self, icon};
use super::input::TextInput;
use super::theme::*;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub const CONTROL: f32 = 28.;
pub const FIELD: f32 = 36.;
const RADIUS: f32 = 6.;
const GLIDE: SpringConfig = SpringConfig::new(560., 44., 1.);
const FADE: SpringConfig = SpringConfig::new(1400., 75., 1.);
const TAB_PAD: f32 = 12.;

fn sub(id: &ElementId, name: &'static str) -> ElementId {
    ElementId::from((id.clone(), name))
}

fn glide<T: SpringTarget>(target: T) -> SpringAnimation<T> {
    SpringAnimation::new(GLIDE).to(target).with_epsilon(0.002)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    Primary,
    Neutral,
    Ghost,
    Plain,
    Bare,
    Link,
    Danger,
    Buy,
    Sell,
}

impl Tone {
    fn colors(self, active: bool, enabled: bool) -> (Rgba, Rgba, Rgba, Rgba) {
        let p = pal();
        let solid = |c: Rgba| if enabled { (c, mix(c, p.text, 0.16), p.on_fill, p.on_fill) } else { (wash(0.04), wash(0.04), p.muted, p.muted) };
        match self {
            Tone::Primary => solid(p.accent),
            Tone::Buy => solid(p.bid),
            Tone::Sell => solid(p.ask),
            Tone::Danger => (p.ask.opacity(0.12), p.ask.opacity(0.24), p.ask, p.ask),
            Tone::Bare => (wash(0.), wash(0.), p.text, p.accent),
            Tone::Link => (wash(0.), wash(0.), p.accent, p.text),
            _ if active => (p.accent.opacity(0.14), p.accent.opacity(0.22), p.accent, p.accent),
            Tone::Neutral => (wash(0.07), wash(0.13), p.text, p.text),
            Tone::Ghost => (wash(0.), wash(0.08), p.muted, p.text),
            Tone::Plain => (wash(0.), wash(0.08), p.text, p.text),
        }
    }

    fn solid(self) -> bool {
        matches!(self, Tone::Primary | Tone::Buy | Tone::Sell)
    }

    fn boxed(self) -> bool {
        !matches!(self, Tone::Bare | Tone::Link)
    }
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    lead: Option<&'static str>,
    trail: Option<(&'static str, bool)>,
    tone: Tone,
    height: f32,
    width: Option<f32>,
    grow: bool,
    active: bool,
    enabled: bool,
    text: f32,
    tip: Option<SharedString>,
    click: Option<Click>,
}

impl Button {
    fn new(id: impl Into<ElementId>, label: Option<SharedString>) -> Self {
        Self {
            id: id.into(),
            label,
            lead: None,
            trail: None,
            tone: Tone::Neutral,
            height: CONTROL,
            width: None,
            grow: false,
            active: false,
            enabled: true,
            text: TEXT,
            tip: None,
            click: None,
        }
    }

    pub fn tone(self, tone: Tone) -> Self {
        Self { tone, ..self }
    }

    pub fn lead(self, icon: &'static str) -> Self {
        Self { lead: Some(icon), ..self }
    }

    pub fn active(self, active: bool) -> Self {
        Self { active, ..self }
    }

    pub fn height(self, height: f32) -> Self {
        Self { height, ..self }
    }

    pub fn width(self, width: f32) -> Self {
        Self { width: Some(width), ..self }
    }

    pub fn grow(self) -> Self {
        Self { grow: true, ..self }
    }

    pub fn enabled(self, enabled: bool) -> Self {
        Self { enabled, ..self }
    }

    pub fn text(self, text: f32) -> Self {
        Self { text, ..self }
    }

    pub fn tooltip(self, text: impl Into<SharedString>) -> Self {
        Self { tip: Some(text.into()), ..self }
    }

    pub fn on_click(self, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self { click: Some(Box::new(click)), ..self }
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hovered = window.use_keyed_state(sub(&self.id, "hovered"), cx, |_, _| false);
        let lit = *hovered.read(cx) && self.enabled;
        let (rest, hover, ink, lit_ink) = self.tone.colors(self.active, self.enabled);
        let quiet = matches!(self.tone, Tone::Neutral | Tone::Ghost | Tone::Plain | Tone::Bare) && !self.active;
        let square = self.label.is_none();
        let nudge = text_nudge(window, self.text);
        let (id, tip_text) = (self.id.clone(), self.tip);
        let mark = if quiet { pal().muted } else { ink };
        let dim = !self.enabled && !self.tone.solid();
        let pad = if !self.tone.boxed() { 4. } else if self.height < 24. { 8. } else { 12. };
        let trail = self.trail.map(|(path, turned)| {
            icon(path, 11., mark).with_spring(sub(&id, "turn"), glide(turned), |svg, turn| {
                svg.with_transformation(Transformation::rotate(radians(std::f32::consts::PI * turn.0)))
            })
        });
        let body = div()
            .id(self.id)
            .h(px(self.height))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .rounded(px(if self.height < 24. { 4. } else { RADIUS }))
            .text_size(px(self.text))
            .text_color(ink)
            .whitespace_nowrap()
            .map(|d| match (self.width, square) {
                (Some(width), _) => d.w(px(width)).flex_none(),
                (None, true) => d.w(px(self.height)).flex_none(),
                (None, false) => d.px(px(pad)),
            })
            .when(self.grow, |d| d.flex_1().min_w_0())
            .when(dim, |d| d.opacity(0.45))
            .children(self.lead.map(|path| icon(path, if square { 15. } else { 13. }, mark)))
            .children(self.label.map(|label| div().min_w_0().overflow_hidden().relative().top(px(nudge)).child(label)))
            .children(trail)
            .on_hover(move |over, _, cx| {
                hovered.update(cx, |state, cx| {
                    *state = *over;
                    cx.notify();
                })
            })
            .when_some(tip_text, |d, text| d.tooltip(tip(text)))
            .when(self.enabled, |d| d.cursor_pointer().active(|s| s.opacity(0.8)))
            .when_some(self.click.filter(|_| self.enabled), |d, click| d.on_click(click));
        body.with_spring(sub(&id, "fade"), SpringAnimation::new(FADE).to(lit).with_epsilon(0.01), move |d, phase| {
            let phase = phase.clamp(0.0..=1.0).0;
            d.bg(mix(rest, hover, phase)).text_color(mix(ink, lit_ink, phase))
        })
    }
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, enabled: bool) -> Button {
    Button { enabled, ..Button::new(id, Some(label.into())) }
}

pub fn small_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    button(id, label, true).height(20.).text(SMALL)
}

pub fn icon_button(id: impl Into<ElementId>, path: &'static str) -> Button {
    Button::new(id, None).lead(path)
}

pub fn dropdown(id: impl Into<ElementId>, label: impl Into<SharedString>, open: bool) -> Button {
    Button { trail: Some((icons::CHEVRON, open)), ..button(id, label, true) }
}

pub fn segmented<F, L>(id: &'static str, labels: Vec<SharedString>, selected: Option<usize>, tints: Option<(Rgba, Rgba)>, height: f32, on_select: F) -> impl IntoElement
where
    F: Fn(usize) -> L,
    L: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let n = labels.len().max(1) as f32;
    let clicks: Vec<L> = (0..labels.len()).map(on_select).collect();
    let shown = selected.is_some();
    let half = if tints.is_some() { 3. } else { 0. };
    let cell = move |fill: Rgba| div().size_full().rounded(px(RADIUS)).bg(fill);
    div().h(px(height)).w_full().relative().child(div().absolute().top_0().bottom_0().left(px(-half)).right(px(-half)).with_spring(id, glide(selected.unwrap_or(0) as f32), move |d, at| {
        let (fill, ink) = match tints {
            Some((from, to)) => {
                let tint = mix(from, to, at.clamp(0., 1.));
                (tint.opacity(0.18), tint)
            }
            None => (wash(0.1), pal().text),
        };
        let pill = div().absolute().top_0().bottom_0().left(relative(at / n)).w(relative(1. / n)).px(px(half)).child(cell(fill)).when(!shown, |d| d.opacity(0.));
        d.when(tints.is_some(), |d| d.child(div().absolute().inset_0().flex().children(labels.iter().map(|_| div().flex_1().h_full().px(px(half)).child(cell(wash(0.05)))))))
            .child(pill)
            .child(div().absolute().inset_0().flex().children(labels.into_iter().zip(clicks).enumerate().map(|(i, (label, click))| {
                let near = if shown { (1. - (at - i as f32).abs()).clamp(0., 1.) } else { 0. };
                div()
                    .id((id, i))
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .text_color(mix(pal().muted, ink, near))
                    .when(near < 0.5, |d| d.hover(|s| s.text_color(pal().text)))
                    .on_click(click)
                    .child(label)
            })))
    }))
}

pub fn tabs<F, L>(id: &'static str, labels: &'static [&'static str], selected: usize, fill: bool, window: &Window, on_select: F) -> impl IntoElement
where
    F: Fn(usize) -> L,
    L: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let clicks: Vec<L> = (0..labels.len()).map(on_select).collect();
    let mut edge = 0.;
    let spans: Vec<(f32, f32)> = labels
        .iter()
        .map(|label| {
            let width = if fill { 1. / labels.len() as f32 } else { (text_width(window, label, TEXT) + 2. * TAB_PAD).ceil() };
            edge += width;
            (edge - width, width)
        })
        .collect();
    div().h(px(32.)).w_full().flex_none().border_b_1().border_color(pal().border).child(div().relative().size_full().with_spring(id, glide(selected as f32), move |d, at| {
        let at = at.clamp(0., (spans.len() - 1) as f32);
        let (from, to) = (spans[at.floor() as usize], spans[at.ceil() as usize]);
        let (left, width) = (from.0 + (to.0 - from.0) * at.fract(), from.1 + (to.1 - from.1) * at.fract());
        let bar = div().absolute().bottom(px(-1.)).h(px(2.)).bg(pal().accent);
        d.flex()
            .children(labels.iter().zip(clicks).enumerate().map(|(i, (label, click))| {
                let near = (1. - (at - i as f32).abs()).clamp(0., 1.);
                div()
                    .id((id, i))
                    .h_full()
                    .map(|d| if fill { d.flex_1() } else { d.w(px(spans[i].1)).flex_none() })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .text_color(mix(pal().muted, pal().text, near))
                    .hover(|s| s.text_color(pal().text))
                    .on_click(click)
                    .child(*label)
            }))
            .child(if fill { bar.left(relative(left)).w(relative(width)) } else { bar.left(px(left)).w(px(width)) })
    }))
}

pub fn switch(id: impl Into<ElementId>, label: &'static str, on: bool) -> Stateful<Div> {
    let id = id.into();
    let track = div().relative().w(px(26.)).h(px(15.)).flex_none().rounded_full().with_spring(sub(&id, "flip"), glide(on), move |d, phase| {
        let phase = phase.clamp(0.0..=1.0).0;
        d.bg(mix(wash(0.2), pal().accent, phase)).child(div().absolute().top(px(2.)).left(px(2. + 11. * phase)).size(px(11.)).rounded_full().bg(pal().bg))
    });
    div().id(id).flex().items_center().gap_2().cursor_pointer().whitespace_nowrap().text_color(if on { pal().text } else { pal().muted }).hover(|s| s.text_color(pal().text)).child(track).child(label)
}

pub fn slider(id: &'static str, fraction: f32, tint: Rgba, bounds: Rc<Cell<Bounds<Pixels>>>) -> Stateful<Div> {
    const TRACK: f32 = 10.;
    const HANDLE: f32 = 4.;
    const GAP: f32 = 3.;
    let fraction = fraction.clamp(0., 1.);
    div().id(id).w_full().h(px(20.)).cursor_pointer().child(
        canvas(
            move |b, _, _| bounds.set(b),
            move |b, _, window, _| {
                let at = b.left() + (b.size.width - px(HANDLE)) * fraction;
                let bar = |from: Pixels, to: Pixels, color: Rgba, corners: Corners<Pixels>| {
                    let track = Bounds::from_corners(point(from, b.center().y - px(TRACK / 2.)), point(to, b.center().y + px(TRACK / 2.)));
                    (to - from > px(1.)).then(|| fill(track, color).corner_radii(corners))
                };
                let (outer, inner) = (px(4.), px(1.5));
                let done = bar(b.left(), at - px(GAP), tint, Corners { top_left: outer, bottom_left: outer, top_right: inner, bottom_right: inner });
                let rest = bar(at + px(HANDLE + GAP), b.right(), wash(0.1), Corners { top_left: inner, bottom_left: inner, top_right: outer, bottom_right: outer });
                let handle = fill(Bounds::new(point(at, b.top()), size(px(HANDLE), b.size.height)), tint).corner_radii(px(HANDLE / 2.));
                for quad in [done, rest, Some(handle)].into_iter().flatten() {
                    window.paint_quad(quad);
                }
            },
        )
        .size_full(),
    )
}

pub fn snap_to_stop(fraction: f32) -> f32 {
    let stop = (fraction * 4.).round() / 4.;
    if (fraction - stop).abs() <= 0.03 { stop } else { fraction }
}

pub fn field(label: impl Into<SharedString>, input: &Entity<TextInput>, window: &Window, cx: &App) -> Stateful<Div> {
    let (focused, disabled) = (input.read(cx).is_focused(window), input.read(cx).disabled);
    let handle = input.focus_handle(cx);
    div()
        .id(("field", input.entity_id()))
        .h(px(FIELD))
        .w_full()
        .min_w_0()
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .px(px(10.))
        .rounded(px(RADIUS))
        .border_1()
        .border_color(if focused { pal().accent } else { wash(0.) })
        .bg(wash(0.05))
        .when(!disabled, |d| d.cursor(CursorStyle::IBeam).when(!focused, |d| d.hover(|s| s.bg(wash(0.08)))))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&handle, cx))
        .child(txt(label, pal().muted).flex_none())
        .child(div().flex_1().min_w_0().h_full().child(input.clone()))
}

pub fn tile(label: impl Into<SharedString>, input: &Entity<TextInput>, action: impl IntoElement, window: &Window, cx: &App) -> Stateful<Div> {
    let (focused, disabled) = (input.read(cx).is_focused(window), input.read(cx).disabled);
    let handle = input.focus_handle(cx);
    div()
        .id(("tile", input.entity_id()))
        .h(px(60.))
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .justify_between()
        .px(px(11.))
        .py(px(7.))
        .rounded(px(RADIUS))
        .border_1()
        .border_color(if focused { pal().accent } else { wash(0.) })
        .bg(wash(0.05))
        .when(!disabled, |d| d.cursor(CursorStyle::IBeam).when(!focused, |d| d.hover(|s| s.bg(wash(0.08)))))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&handle, cx))
        .child(div().h(px(18.)).flex().items_center().justify_between().text_size(px(SMALL)).child(txt(label, pal().muted)).child(div().mr(px(-4.)).child(action)))
        .child(div().h(px(24.)).text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).when(disabled, |d| d.opacity(0.6)).child(input.clone()))
}

pub fn suffix(id: impl Into<ElementId>, label: impl Into<SharedString>, open: bool) -> Button {
    dropdown(id, label, open).tone(Tone::Bare).height(20.)
}

pub fn flip(id: impl Into<ElementId>, shown: impl Into<SharedString>, other: &str, turned: bool) -> Button {
    Button { trail: Some((icons::SWAP, turned)), ..button(id, shown, true) }.tone(Tone::Bare).height(20.).tooltip(format!("Switch to {other}"))
}

pub fn trigger_unit(id: impl Into<ElementId>, pct: bool, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
    let (shown, other) = if pct { ("%", "price") } else { ("Price", "%") };
    div().w(px(56.)).flex_none().flex().justify_end().child(flip(id, shown, other, pct).on_click(click))
}

pub fn unfold(id: &'static str, height: f32, gap: f32, open: bool, child: impl IntoElement) -> impl IntoElement {
    let child = child.into_any_element();
    div().flex_none().overflow_hidden().with_spring(id, glide(open), move |d, phase| {
        let phase = phase.clamp(0.0..=1.0).0;
        d.h(px(height * phase)).mt(px(-gap * (1. - phase))).opacity(phase).when(phase > 0., |d| d.child(child))
    })
}

pub fn separator() -> Div {
    div().h(px(1.)).flex_none().my(px(5.)).bg(pal().border)
}

pub fn popup(child: impl IntoElement) -> Deferred {
    let card = div().occlude().mt(px(6.)).p(px(5.)).rounded(px(8.)).bg(pal().popover).border_1().border_color(pal().border).shadow_lg().child(child);
    deferred(anchored().snap_to_window_with_margin(px(8.)).child(card.with_animation("popup", Animation::new(Duration::from_millis(140)).with_easing(ease_out_quint()), |d, t| {
        d.opacity(t).relative().top(px(-6. * (1. - t)))
    })))
    .with_priority(2)
}

pub fn menu_item(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Stateful<Div> {
    menu_row(id).justify_between().text_color(if selected { pal().accent } else { pal().text }).child(label.into()).child(icon(icons::CHECK, 11., if selected { pal().accent } else { pal().accent.opacity(0.) }))
}

pub fn menu_row(id: impl Into<ElementId>) -> Stateful<Div> {
    div().id(id).min_h(px(28.)).px(px(8.)).flex().items_center().gap_3().rounded(px(5.)).cursor_pointer().whitespace_nowrap().hover(|s| s.bg(pal().selected))
}

pub fn status_dot(color: Rgba, live: bool) -> Div {
    const CORE: f32 = 6.;
    const RING: f32 = 16.;
    let ring = live.then(|| {
        let start = Transformation::scale(size(CORE / RING, CORE / RING)).with_alpha(0.4);
        let end = Transformation::default().with_alpha(0.);
        let inset = px((CORE - RING) / 2.);
        icons::icon(icons::RING, RING, color)
            .absolute()
            .top(inset)
            .left(inset)
            .with_timed_transformation(TimedTransformation::new(Duration::from_millis(3200)).from(start).to(end).with_easing(Easing::EaseOutQuint).with_max_fps(30.))
    });
    div().relative().size(px(CORE)).flex_none().children(ring).child(div().absolute().inset_0().rounded_full().bg(color))
}
