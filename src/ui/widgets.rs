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
    Danger,
    Buy,
    Sell,
}

impl Tone {
    fn colors(self, active: bool) -> (Rgba, Rgba, Rgba, Rgba) {
        let p = pal();
        let solid = |c: Rgba| (c, mix(c, p.text, 0.16), c.opacity(0.), p.on_fill);
        match self {
            Tone::Primary => solid(p.accent),
            Tone::Buy => solid(p.bid),
            Tone::Sell => solid(p.ask),
            Tone::Danger => (p.ask.opacity(0.12), p.ask.opacity(0.24), p.ask.opacity(0.35), p.ask),
            _ if active => (p.accent.opacity(0.14), p.accent.opacity(0.22), p.accent.opacity(0.35), p.accent),
            Tone::Neutral => (wash(0.05), wash(0.11), wash(0.1), p.text),
            Tone::Ghost => (wash(0.), wash(0.08), wash(0.), p.muted),
            Tone::Plain => (wash(0.), wash(0.08), wash(0.), p.text),
        }
    }
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    lead: Option<&'static str>,
    chevron: Option<bool>,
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
            chevron: None,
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
        let (rest, hover, border, ink) = self.tone.colors(self.active);
        let ghost = self.tone == Tone::Ghost && !self.active;
        let square = self.label.is_none();
        let nudge = text_nudge(window, self.text);
        let (id, tip_text) = (self.id.clone(), self.tip);
        let mark = if ghost || matches!(self.tone, Tone::Neutral | Tone::Plain) && !self.active { pal().muted } else { ink };
        let chevron = self.chevron.map(|open| {
            icon(icons::CHEVRON, 11., mark).with_spring(sub(&id, "turn"), glide(open), |svg, turn| {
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
            .border_1()
            .border_color(border)
            .text_size(px(self.text))
            .text_color(ink)
            .whitespace_nowrap()
            .map(|d| match (self.width, square) {
                (Some(width), _) => d.w(px(width)).flex_none(),
                (None, true) => d.w(px(self.height)).flex_none(),
                (None, false) => d.px(px(if self.height < 24. { 8. } else { 11. })),
            })
            .when(self.grow, |d| d.flex_1().min_w_0())
            .when(!self.enabled, |d| d.opacity(0.45))
            .children(self.lead.map(|path| icon(path, if square { 15. } else { 13. }, mark)))
            .children(self.label.map(|label| div().min_w_0().overflow_hidden().relative().top(px(nudge)).child(label)))
            .children(chevron)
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
            d.bg(mix(rest, hover, phase)).when(ghost, |d| d.text_color(mix(ink, pal().text, phase)))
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
    Button { chevron: Some(open), ..button(id, label, true) }
}

pub fn segmented<F, L>(id: &'static str, labels: Vec<SharedString>, selected: Option<usize>, fills: Option<(Rgba, Rgba)>, height: f32, on_select: F) -> impl IntoElement
where
    F: Fn(usize) -> L,
    L: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
{
    let n = labels.len().max(1) as f32;
    let clicks: Vec<L> = (0..labels.len()).map(on_select).collect();
    let shown = selected.is_some();
    let track = div().h(px(height)).w_full().p(px(2.)).rounded(px(RADIUS)).bg(wash(0.05));
    track.child(div().relative().size_full().with_spring(id, glide(selected.unwrap_or(0) as f32), move |d, at| {
        let (fill, ink) = match fills {
            Some((from, to)) => (mix(from, to, at.clamp(0., 1.)), pal().on_fill),
            None => (pal().lifted, pal().text),
        };
        d.child(div().absolute().top_0().bottom_0().left(relative(at / n)).w(relative(1. / n)).rounded(px(RADIUS - 1.)).bg(fill).when(!shown, |d| d.opacity(0.))).child(
            div().absolute().inset_0().flex().children(labels.into_iter().zip(clicks).enumerate().map(|(i, (label, click))| {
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
            })),
        )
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

pub fn checkbox(id: impl Into<ElementId>, label: &'static str, checked: bool) -> Stateful<Div> {
    let id = id.into();
    let tick = icon(icons::CHECK, 11., pal().on_fill);
    let mark = div().size(px(16.)).flex_none().rounded(px(4.)).border_1().flex().items_center().justify_center().with_spring(sub(&id, "tick"), glide(checked), move |d, phase| {
        let phase = phase.clamp(0.0..=1.0).0;
        d.bg(mix(pal().accent.opacity(0.), pal().accent, phase))
            .border_color(mix(pal().faint, pal().accent, phase))
            .child(tick.with_transformation(Transformation::scale(size(phase, phase)).with_alpha(phase)))
    });
    div().id(id).flex().items_center().gap_2().cursor_pointer().text_color(if checked { pal().text } else { pal().muted }).hover(|s| s.text_color(pal().text)).child(mark).child(label)
}

pub fn slider(id: &'static str, fraction: f32, bounds: Rc<Cell<Bounds<Pixels>>>) -> Stateful<Div> {
    const STOPS: usize = 4;
    let fraction = fraction.clamp(0., 1.);
    let stop = |i: usize| {
        let at = i as f32 / STOPS as f32;
        let passed = at <= fraction;
        div().absolute().left(relative(at)).ml(px(-3.)).top(px(7.)).size(px(6.)).rounded_full().bg(if passed { pal().accent } else { pal().faint })
    };
    div().id(id).group(id).flex_1().min_w_0().h(px(20.)).px(px(8.)).cursor_pointer().child(
        div()
            .relative()
            .size_full()
            .child(canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {}).absolute().size_full())
            .child(div().absolute().left_0().right_0().top(px(8.)).h(px(4.)).rounded_full().bg(pal().selected))
            .child(div().absolute().left_0().top(px(8.)).h(px(4.)).w(relative(fraction)).rounded_full().bg(pal().accent))
            .children((0..=STOPS).map(stop))
            .child(
                div()
                    .absolute()
                    .left(relative(fraction))
                    .ml(px(-8.))
                    .top(px(2.))
                    .size(px(16.))
                    .rounded_full()
                    .bg(pal().bg)
                    .border_3()
                    .border_color(pal().accent)
                    .group_hover(id, |s| s.shadow_md()),
            ),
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
        .border_color(if focused { pal().accent } else { wash(0.1) })
        .bg(wash(0.05))
        .when(!disabled, |d| d.cursor(CursorStyle::IBeam).when(!focused, |d| d.hover(|s| s.border_color(pal().faint))))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&handle, cx))
        .child(txt(label, pal().muted).flex_none())
        .child(div().flex_1().min_w_0().h_full().child(input.clone()))
}

pub fn suffix(id: impl Into<ElementId>, label: impl Into<SharedString>, open: bool) -> Button {
    dropdown(id, label, open).tone(Tone::Plain).height(26.)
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
