use super::icons;
use super::theme::*;
use super::widgets::*;
use super::{Drag, Parsec, Popup};
use crate::model::{FIRST_VENUE, INTERVALS};
use crate::num::{self, SCALE};
use crate::venue::now_ms;
use crate::venue::wire::Candle;
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

const MIN_SPACING: f32 = 1.;
const MAX_SPACING: f32 = 60.;
const DEFAULT_SPACING: f32 = 8.;
const DEFAULT_OFFSET: f64 = 6.;
const MIN_VISIBLE: f64 = 2.;
const ZOOM: f32 = 1.10;
const TOP_MARGIN: f64 = 0.10;
const LEGEND_H: f32 = 62.;
const BOTTOM_MARGIN_VOLUME: f64 = 0.25;
const BOTTOM_MARGIN: f64 = 0.08;
const VOLUME_FRAC: f32 = 0.20;
const LABEL: f32 = 12.5;
const LINE_H: f32 = LABEL * 1.3;
const LEVEL_LABEL: f32 = 11.;
const LEVEL_ROW: f32 = 14.;
const LEVEL_REACH: f32 = 5.;
const INTERVAL_LABELS: [&str; 12] = ["1s", "5s", "10s", "30s", "1m", "5m", "15m", "30m", "1h", "4h", "1D", "1W"];
const QUICK: [usize; 7] = [4, 5, 6, 8, 9, 10, 11];
const QUICK_W: f32 = 38.;
const TOOLBAR: f32 = 38.;
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const MINUTE_MS: u64 = 60_000;
const HOUR_MS: u64 = 60 * MINUTE_MS;
const DAY_MS: u64 = 24 * HOUR_MS;

#[derive(Clone, Copy, Default)]
struct Measure {
    armed: bool,
    dragging: bool,
    shown: bool,
    from_index: i64,
    to_index: i64,
    from_price: i64,
    to_price: i64,
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Grab {
    #[default]
    None,
    Plot,
    PriceAxis,
    TimeAxis,
}

#[derive(Clone, Copy, Default)]
struct Geom {
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
    gutter: f32,
    strip: f32,
    n: usize,
}

impl Geom {
    fn in_plot(&self, p: Point<Pixels>) -> bool {
        let (x, y) = (f32::from(p.x), f32::from(p.y));
        self.n > 0 && x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }

    fn in_price_axis(&self, p: Point<Pixels>) -> bool {
        let (x, y) = (f32::from(p.x), f32::from(p.y));
        self.n > 0 && x >= self.x1 && x < self.x1 + self.gutter && y >= self.y0 && y < self.y1
    }

    fn in_time_axis(&self, p: Point<Pixels>) -> bool {
        let (x, y) = (f32::from(p.x), f32::from(p.y));
        self.n > 0 && x >= self.x0 && x < self.x1 && y >= self.y1 && y < self.y1 + self.strip
    }
}

struct State {
    spacing: f32,
    right_offset: f64,
    auto_price: bool,
    log: bool,
    lo: f64,
    hi: f64,
    volume: bool,
    measure: Measure,
    framed: Option<(String, usize)>,
    last_open_ms: u64,
    last_bar_visible: bool,
    grab: Grab,
    grab_start: Point<Pixels>,
    last_pos: Point<Pixels>,
    max_drag_sq: f32,
    dragged: bool,
    drag_lo: f64,
    drag_hi: f64,
    drag_spacing: f32,
    hover: Option<Point<Pixels>>,
    geom: Geom,
    loading: Option<(String, usize, Instant)>,
}

pub struct Chart {
    s: Rc<RefCell<State>>,
}

impl Default for Chart {
    fn default() -> Self {
        Self {
            s: Rc::new(RefCell::new(State {
                spacing: DEFAULT_SPACING,
                right_offset: DEFAULT_OFFSET,
                auto_price: true,
                log: false,
                lo: 0.,
                hi: 1.,
                volume: true,
                measure: Measure::default(),
                framed: None,
                last_open_ms: 0,
                last_bar_visible: true,
                grab: Grab::None,
                grab_start: Point::default(),
                last_pos: Point::default(),
                max_drag_sq: 0.,
                dragged: false,
                drag_lo: 0.,
                drag_hi: 0.,
                drag_spacing: DEFAULT_SPACING,
                hover: None,
                geom: Geom::default(),
                loading: None,
            })),
        }
    }
}

fn price_frac(price: f64, lo: f64, hi: f64, log: bool) -> f64 {
    if log && lo > 0. && hi > lo {
        let (l0, l1) = (lo.log10(), hi.log10());
        return (price.max(1e-12).log10() - l0) / (l1 - l0);
    }
    if hi > lo { (price - lo) / (hi - lo) } else { 0.5 }
}

fn frac_price(frac: f64, lo: f64, hi: f64, log: bool) -> f64 {
    if log && lo > 0. && hi > lo {
        let (l0, l1) = (lo.log10(), hi.log10());
        return 10f64.powf(l0 + frac * (l1 - l0));
    }
    lo + frac * (hi - lo)
}

fn to_f(v: i64) -> f64 {
    v as f64 / SCALE as f64
}

fn to_i(v: f64) -> i64 {
    (v * SCALE as f64).round() as i64
}

fn clampf(x: f64, lo: f64, hi: f64) -> f64 {
    x.max(lo).min(hi)
}

impl State {
    fn bar_under(&self, x: f32) -> f64 {
        let g = &self.geom;
        let visible = (g.x1 - g.x0) as f64 / self.spacing as f64;
        let right = (g.n as f64 - 1.) + self.right_offset;
        right - visible + (x - g.x0) as f64 / self.spacing as f64
    }

    fn price_under(&self, y: f32) -> f64 {
        let g = &self.geom;
        frac_price((g.y1 - y) as f64 / (g.y1 - g.y0) as f64, self.lo, self.hi, self.log)
    }

    fn reset(&mut self) {
        self.spacing = DEFAULT_SPACING;
        self.right_offset = DEFAULT_OFFSET;
        self.auto_price = true;
    }

    fn zoom_time(&mut self, notches: f32) {
        self.spacing = (self.spacing * ZOOM.powf(notches)).clamp(MIN_SPACING, MAX_SPACING);
    }
}

impl Chart {
    pub fn scale(&self) -> (bool, bool) {
        let s = self.s.borrow();
        (s.auto_price, s.log)
    }

    pub fn toggle_auto(&self) {
        let mut s = self.s.borrow_mut();
        s.auto_price = !s.auto_price;
    }

    pub fn toggle_log(&self) {
        let mut s = self.s.borrow_mut();
        s.log = !s.log;
    }

    pub fn cancel_measure(&mut self) {
        let mut s = self.s.borrow_mut();
        s.measure.shown = false;
        s.measure.armed = false;
        s.measure.dragging = false;
    }

    fn on_down(&self, pos: Point<Pixels>, clicks: usize, shift: bool) -> bool {
        let mut s = self.s.borrow_mut();
        let g = s.geom;
        let (x, y) = (f32::from(pos.x), f32::from(pos.y));
        if g.in_plot(pos) {
            if clicks >= 2 {
                s.reset();
                return true;
            }
            s.grab = Grab::Plot;
            s.dragged = false;
            if s.measure.dragging {
                s.measure.dragging = false;
                s.measure.armed = false;
            } else if s.measure.armed || shift {
                let (index, price) = (s.bar_under(x).round() as i64, to_i(s.price_under(y)));
                s.measure = Measure { armed: s.measure.armed, dragging: true, shown: true, from_index: index, to_index: index, from_price: price, to_price: price };
            } else {
                s.measure.shown = false;
            }
        } else if g.in_price_axis(pos) {
            if clicks >= 2 {
                s.auto_price = true;
                return true;
            }
            s.grab = Grab::PriceAxis;
            (s.drag_lo, s.drag_hi) = (s.lo, s.hi);
        } else if g.in_time_axis(pos) {
            if clicks >= 2 {
                s.spacing = DEFAULT_SPACING;
                s.right_offset = DEFAULT_OFFSET;
                return true;
            }
            s.grab = Grab::TimeAxis;
            s.drag_spacing = s.spacing;
        } else {
            return false;
        }
        s.grab_start = pos;
        s.last_pos = pos;
        s.max_drag_sq = 0.;
        true
    }

    pub fn on_move(&mut self, pos: Point<Pixels>, _shift: bool) -> bool {
        let mut s = self.s.borrow_mut();
        let g = s.geom;
        let mut changed = false;
        let hover = g.in_plot(pos).then_some(pos);
        if hover != s.hover {
            s.hover = hover;
            changed = true;
        }
        let (x, y) = (f32::from(pos.x), f32::from(pos.y));
        if s.measure.dragging {
            s.measure.to_index = s.bar_under(x).round() as i64;
            s.measure.to_price = to_i(s.price_under(y));
            changed = true;
        }
        if s.grab != Grab::None {
            let d = pos - s.grab_start;
            s.max_drag_sq = s.max_drag_sq.max(f32::from(d.x).powi(2) + f32::from(d.y).powi(2));
        }
        let plot_h = (g.y1 - g.y0) as f64;
        match s.grab {
            Grab::Plot if !s.measure.dragging => {
                if !s.dragged && s.max_drag_sq >= 16. {
                    s.dragged = true;
                }
                if s.dragged {
                    let (dx, dy) = (f32::from(pos.x - s.last_pos.x), f32::from(pos.y - s.last_pos.y));
                    s.right_offset -= (dx / s.spacing) as f64;
                    if dy != 0. && !s.auto_price {
                        let d = dy as f64 / plot_h;
                        let (nlo, nhi) = (frac_price(d, s.lo, s.hi, s.log), frac_price(1. + d, s.lo, s.hi, s.log));
                        if nlo > 0. && nhi > nlo {
                            (s.lo, s.hi) = (nlo, nhi);
                        }
                    }
                    changed = true;
                }
            }
            Grab::PriceAxis => {
                s.auto_price = false;
                let start = ((g.y1 - f32::from(s.grab_start.y)) as f64).clamp(0., plot_h);
                let now = ((g.y1 - y) as f64).clamp(0., plot_h);
                let soften = (plot_h - 1.) * 0.2;
                let k = ((start + soften) / (now + soften)).max(0.1);
                let space = |v: f64| if s.log { v.max(1e-12).log10() } else { v };
                let (a, b) = (space(s.drag_lo), space(s.drag_hi));
                let (centre, half) = ((a + b) * 0.5, (b - a) * 0.5 * k);
                let back = |v: f64| if s.log { 10f64.powf(v) } else { v };
                let (nlo, nhi) = (back(centre - half), back(centre + half));
                if nhi > nlo && (!s.log || nlo > 0.) {
                    (s.lo, s.hi) = (nlo, nhi);
                }
                changed = true;
            }
            Grab::TimeAxis => {
                let plot_w = g.x1 - g.x0;
                let now = (g.x1 - x).clamp(0., plot_w);
                let start = (g.x1 - f32::from(s.grab_start.x)).clamp(0., plot_w);
                if now > 0. && start > 0. {
                    s.spacing = (s.drag_spacing * now / start).clamp(MIN_SPACING, MAX_SPACING);
                }
                changed = true;
            }
            _ => {}
        }
        s.last_pos = pos;
        changed
    }

    pub fn release(&mut self) {
        if self.s.borrow().grab != Grab::None {
            self.on_up();
        }
    }

    pub fn on_up(&mut self) {
        let mut s = self.s.borrow_mut();
        if s.measure.dragging && s.grab == Grab::Plot && s.max_drag_sq > 16. {
            s.measure.dragging = false;
            s.measure.armed = false;
        }
        s.grab = Grab::None;
        s.dragged = false;
    }

    fn on_wheel(&self, pos: Point<Pixels>, delta: ScrollDelta, shift: bool) -> bool {
        let mut s = self.s.borrow_mut();
        let g = s.geom;
        let (notches_x, notches_y, pan_px) = match delta {
            ScrollDelta::Lines(d) => (d.x, d.y, None),
            ScrollDelta::Pixels(d) => (f32::from(d.x) / 40., f32::from(d.y) / 40., Some((f32::from(d.x), f32::from(d.y)))),
        };
        let y = f32::from(pos.y);
        if g.in_plot(pos) {
            if notches_y != 0. && !shift {
                s.zoom_time(notches_y);
            }
            let pan = match (pan_px, shift) {
                (Some((dx, dy)), true) => (dx + dy) / s.spacing,
                (Some((dx, _)), false) => dx / s.spacing,
                (None, true) => (notches_x + notches_y) * 3.,
                (None, false) => notches_x * 3.,
            };
            s.right_offset -= pan as f64;
        } else if g.in_price_axis(pos) && notches_y != 0. {
            s.auto_price = false;
            let pivot = (((g.y1 - y) / (g.y1 - g.y0)) as f64).clamp(0., 1.);
            let factor = (1. / ZOOM as f64).powf(notches_y as f64);
            let space = |v: f64| if s.log { v.max(1e-12).log10() } else { v };
            let (a, b) = (space(s.lo), space(s.hi));
            let p = a + (b - a) * pivot;
            let span = (b - a) * factor;
            let back = |v: f64| if s.log { 10f64.powf(v) } else { v };
            let (lo, hi) = (back(p - span * pivot), back(p + span * (1. - pivot)));
            if hi > lo && (!s.log || lo > 0.) {
                (s.lo, s.hi) = (lo, hi);
            }
        } else if g.in_time_axis(pos) && notches_y != 0. {
            s.zoom_time(notches_y);
        } else {
            return false;
        }
        true
    }
}

#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Weight {
    Minor,
    Day,
    Week,
    Month,
    Year,
}

struct TimeTick {
    index: usize,
    weight: Weight,
    label: String,
}

fn civil_from_days(z: i64) -> (i64, usize, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe as i64 + era * 400 + i64::from(m <= 2), m as usize, d as u32)
}

fn boundary(prev_ms: u64, ms: u64) -> Weight {
    let (d0, d1) = ((prev_ms / DAY_MS) as i64, (ms / DAY_MS) as i64);
    if d0 == d1 {
        return Weight::Minor;
    }
    let (c0, c1) = (civil_from_days(d0), civil_from_days(d1));
    if c0.0 != c1.0 {
        Weight::Year
    } else if c0.1 != c1.1 {
        Weight::Month
    } else if (d0 + 3) / 7 != (d1 + 3) / 7 {
        Weight::Week
    } else {
        Weight::Day
    }
}

fn tick_label(weight: Weight, open_ms: u64, minor_step: u64) -> String {
    let (year, month, day) = civil_from_days((open_ms / DAY_MS) as i64);
    let day_ms = open_ms % DAY_MS;
    let (h, m, s) = (day_ms / HOUR_MS, day_ms % HOUR_MS / MINUTE_MS, day_ms % MINUTE_MS / 1000);
    match weight {
        Weight::Year => year.to_string(),
        Weight::Month => MONTHS[month - 1].to_string(),
        Weight::Week | Weight::Day => day.to_string(),
        Weight::Minor if minor_step < MINUTE_MS => format!("{h:02}:{m:02}:{s:02}"),
        Weight::Minor => format!("{h:02}:{m:02}"),
    }
}

fn time_ticks(candles: &[Candle], first: usize, last: usize, interval_ms: u64, spacing: f32, min_gap: f32) -> Vec<TimeTick> {
    const MAX: usize = 64;
    const LADDER: [u64; 18] = [
        1_000, 2_000, 5_000, 10_000, 15_000, 30_000, MINUTE_MS, 2 * MINUTE_MS, 5 * MINUTE_MS, 10 * MINUTE_MS, 15 * MINUTE_MS, 30 * MINUTE_MS, HOUR_MS,
        2 * HOUR_MS, 3 * HOUR_MS, 4 * HOUR_MS, 6 * HOUR_MS, 12 * HOUR_MS,
    ];
    let mut out: Vec<TimeTick> = Vec::new();
    if last < first || spacing <= 0. || interval_ms == 0 {
        return out;
    }
    let span = last - first + 1;
    let stride = ((min_gap / spacing).ceil() as usize).max(1).max(span.div_ceil(MAX));
    let too_close = |out: &[TimeTick], i: usize| out.iter().any(|t| t.index.abs_diff(i) < stride);
    for tier in [Weight::Year, Weight::Month, Weight::Week, Weight::Day] {
        for i in first..=last {
            if out.len() >= MAX {
                break;
            }
            let weight = if i == 0 { Weight::Day } else { boundary(candles[i - 1].open_ms, candles[i].open_ms) };
            if weight != tier || too_close(&out, i) {
                continue;
            }
            out.push(TimeTick { index: i, weight, label: tick_label(weight, candles[i].open_ms, 0) });
        }
    }
    let minor = LADDER.iter().copied().find(|step| *step >= interval_ms && (*step as f64 / interval_ms as f64) * spacing as f64 >= min_gap as f64);
    if let Some(step) = minor {
        for i in first.max(1)..=last {
            if out.len() >= MAX {
                break;
            }
            if candles[i].open_ms / step == candles[i - 1].open_ms / step || too_close(&out, i) {
                continue;
            }
            out.push(TimeTick { index: i, weight: Weight::Minor, label: tick_label(Weight::Minor, candles[i].open_ms, step) });
        }
    }
    out.sort_by_key(|t| t.index);
    out
}

fn decimals_for(value: i64) -> usize {
    if value == 0 {
        return 0;
    }
    let (mut magnitude, mut trailing) = (value.abs(), 0);
    while trailing < 8 && magnitude % 10 == 0 {
        magnitude /= 10;
        trailing += 1;
    }
    8 - trailing
}

fn price_ticks(lo: f64, hi: f64, height: f32, min_gap: f32, log: bool, max_dp: usize) -> (Vec<i64>, usize) {
    const MAX: usize = 40;
    let mut values = Vec::new();
    if !(hi > lo) || height <= 0. || min_gap <= 0. || !lo.is_finite() || !hi.is_finite() || hi > 9e9 || lo < -9e9 {
        return (values, 0);
    }
    let max_dp = max_dp.min(8);
    let decimals = |values: &[i64]| values.iter().map(|v| decimals_for(*v)).max().unwrap_or(0).min(max_dp);
    let push = |values: &mut Vec<i64>, v: i64| {
        if values.len() < MAX {
            values.push(v);
        }
    };
    if log && lo > 0. && hi / lo >= 10. {
        let mut last_y = -1e30;
        for e in lo.log10().floor() as i32..=hi.log10().floor() as i32 {
            let decade = 10f64.powi(e);
            for m in 1..=9 {
                let value = m as f64 * decade;
                if value < lo {
                    continue;
                }
                if value > hi {
                    break;
                }
                let y = price_frac(value, lo, hi, true) * height as f64;
                if !values.is_empty() && y - last_y < min_gap as f64 {
                    continue;
                }
                last_y = y;
                push(&mut values, to_i(value));
            }
        }
        let d = decimals(&values);
        return (values, d);
    }
    let min_step = 10i64.pow(8 - max_dp as u32);
    let max_ticks = ((height / min_gap) as i64).max(1);
    let raw = ((hi - lo) * SCALE as f64 / max_ticks as f64).min(9e17) as i64;
    let raw = raw.max(min_step);
    let mut p10 = min_step;
    while p10 <= raw / 10 {
        p10 *= 10;
    }
    let step = if raw <= p10 {
        p10
    } else if raw <= 2 * p10 {
        2 * p10
    } else if p10 >= 10 * min_step && raw <= 5 * p10 / 2 {
        5 * p10 / 2
    } else if raw <= 5 * p10 {
        5 * p10
    } else {
        10 * p10
    };
    let (lo_i, hi_i) = ((lo * SCALE as f64).floor() as i64, (hi * SCALE as f64).ceil() as i64);
    let first = if lo_i >= 0 { (lo_i + step - 1) / step } else { lo_i / step } * step;
    let mut v = first;
    while v <= hi_i && values.len() < MAX {
        push(&mut values, v);
        v += step;
    }
    if log && values.len() > 2 {
        let mut thinned = Vec::new();
        let mut last_y = -1e30;
        for v in values {
            let y = price_frac(to_f(v), lo, hi, true) * height as f64;
            if !thinned.is_empty() && y - last_y < min_gap as f64 {
                continue;
            }
            last_y = y;
            push(&mut thinned, v);
        }
        let d = decimals(&thinned);
        return (thinned, d);
    }
    let d = decimals(&values);
    (values, d)
}

fn bar_time(open_ms: u64, interval_ms: u64) -> String {
    let (year, month, day) = civil_from_days((open_ms / DAY_MS) as i64);
    let day_ms = open_ms % DAY_MS;
    let (h, m, s) = (day_ms / HOUR_MS, day_ms % HOUR_MS / MINUTE_MS, day_ms % MINUTE_MS / 1000);
    let month = MONTHS[month - 1];
    if interval_ms >= DAY_MS {
        format!("{day} {month} {year}")
    } else if interval_ms >= MINUTE_MS {
        format!("{day} {month} {h:02}:{m:02}")
    } else {
        format!("{day} {month} {h:02}:{m:02}:{s:02}")
    }
}

fn compact(v: f64) -> String {
    let a = v.abs();
    if a >= 1e9 {
        format!("{:.2}B", v / 1e9)
    } else if a >= 1e6 {
        format!("{:.2}M", v / 1e6)
    } else if a >= 1e3 {
        format!("{:.2}K", v / 1e3)
    } else {
        let digits = if a >= 100. { 1 } else if a >= 10. { 2 } else { 3 };
        format!("{v:.digits$}")
    }
}

fn body_width(spacing: f32) -> f32 {
    if (2.5..=4.).contains(&spacing) {
        return 3.;
    }
    let coeff = 1. - 0.2 * (spacing.max(4.) - 4.).atan() / (std::f32::consts::PI * 0.5);
    let mut w = (spacing * coeff).floor().min(spacing.floor());
    if w >= 2. && w % 2. != 1. {
        w -= 1.;
    }
    w.max(1.)
}

fn hsla(c: Rgba, alpha: f32) -> Hsla {
    let mut h: Hsla = c.into();
    h.a *= alpha;
    h
}

fn contrast(bg: Rgba) -> Hsla {
    let luma = 0.199 * bg.r + 0.687 * bg.g + 0.114 * bg.b;
    if luma > 0.5 { rgb(0x18191C).into() } else { rgb(0xECEEF1).into() }
}

fn rect(window: &mut Window, x0: f32, y0: f32, x1: f32, y1: f32, color: Hsla) {
    if x1 > x0 && y1 > y0 {
        window.paint_quad(fill(Bounds::from_corners(point(px(x0), px(y0)), point(px(x1), px(y1))), color));
    }
}

fn round_rect(window: &mut Window, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32, color: Hsla) {
    let bounds = Bounds::from_corners(point(px(x0), px(y0)), point(px(x1), px(y1)));
    window.paint_quad(quad(bounds, px(radius), color, px(0.), transparent_black(), BorderStyle::Solid));
}

fn dashed_h(window: &mut Window, x0: f32, x1: f32, y: f32, color: Hsla, thickness: f32, dash: f32, gap: f32) {
    let y = y.floor();
    let mut x = x0.floor();
    while x < x1 {
        rect(window, x, y, (x + dash).min(x1), y + thickness, color);
        x += dash + gap;
    }
}

fn dashed_v(window: &mut Window, y0: f32, y1: f32, x: f32, color: Hsla, dash: f32, gap: f32) {
    let x = x.floor();
    let mut y = y0.floor();
    while y < y1 {
        rect(window, x, y, x + 1., (y + dash).min(y1), color);
        y += dash + gap;
    }
}

fn polygon(window: &mut Window, points: &[(f32, f32)], color: Hsla) {
    let mut path = PathBuilder::fill();
    for (i, (x, y)) in points.iter().enumerate() {
        if i == 0 { path.move_to(point(px(*x), px(*y))) } else { path.line_to(point(px(*x), px(*y))) }
    }
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn polyline(window: &mut Window, points: &[(f32, f32)], width: f32, color: Hsla) {
    if points.len() < 2 {
        return;
    }
    let mut path = PathBuilder::stroke(px(width));
    path.move_to(point(px(points[0].0), px(points[0].1)));
    for (x, y) in &points[1..] {
        path.line_to(point(px(*x), px(*y)));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn shape(window: &mut Window, text: &str, color: Hsla) -> ShapedLine {
    shape_sized(window, text, LABEL, color)
}

fn shape_sized(window: &mut Window, text: &str, size: f32, color: Hsla) -> ShapedLine {
    let run = TextRun { len: text.len(), font: ui_font(), color, background_color: None, underline: None, strikethrough: None };
    window.text_system().shape_line(text.to_string().into(), px(size), &[run], None)
}

fn width_of(window: &mut Window, text: &str) -> f32 {
    f32::from(shape(window, text, pal().text.into()).width)
}

fn draw(window: &mut Window, cx: &mut App, text: &str, x: f32, y: f32, color: Hsla) -> f32 {
    let line = shape(window, text, color);
    let _ = line.paint(point(px(x), px(y)), px(LINE_H), TextAlign::Left, None, window, cx);
    f32::from(line.width)
}

fn gutter_tag(window: &mut Window, cx: &mut App, gx0: f32, gx1: f32, y: f32, text: &str, bg: Hsla, fg: Hsla, arrow: i8) {
    let half = LINE_H * 0.5 + 3.;
    let (top, bottom) = ((y - half).round(), (y + half).round());
    round_rect(window, gx0 + 3., top, gx1, bottom, 2., bg);
    draw(window, cx, text, gx0 + 8., (y - LINE_H * 0.5).round(), fg);
    if arrow != 0 {
        let edge = if arrow < 0 { top } else { bottom };
        let tip = if arrow < 0 { top - 4. } else { bottom + 4. };
        polygon(window, &[(gx0 + 3., edge), (gx1, edge), ((gx0 + gx1) * 0.5, tip)], bg);
    }
}

fn arrow_line(window: &mut Window, from: (f32, f32), to: (f32, f32), color: Hsla) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1. {
        return;
    }
    let (ux, uy) = (dx / len, dy / len);
    let head = (len * 0.5).min(9.);
    let base = (to.0 - ux * head, to.1 - uy * head);
    polyline(window, &[from, base], 1.5, color);
    polygon(window, &[to, (base.0 - uy * head * 0.45, base.1 + ux * head * 0.45), (base.0 + uy * head * 0.45, base.1 - ux * head * 0.45)], color);
}

fn free(taken: &[(f32, f32)], y: f32, half: f32) -> bool {
    taken.iter().all(|(ty, th)| (ty - y).abs() >= th + half + 1.)
}

fn level_row(window: &mut Window, cx: &mut App, text: &str, right: f32, y: f32, color: Hsla) {
    let line = shape_sized(window, text, LEVEL_LABEL, color);
    let left = (right - f32::from(line.width)).round();
    let top = (y - LEVEL_ROW * 0.5).round();
    rect(window, left - 4., top, right + 4., top + LEVEL_ROW, pal().bg.into());
    let _ = line.paint(point(px(left), px(top)), px(LEVEL_ROW), TextAlign::Left, None, window, cx);
}

fn spread(ys: &[f32], gap: f32, top: f32, bottom: f32) -> Vec<f32> {
    let mut blocks: Vec<(f32, usize)> = Vec::new();
    for (i, y) in ys.iter().enumerate() {
        blocks.push((y - i as f32 * gap, 1));
        while let [.., (a, na), (b, nb)] = blocks[..] {
            if a <= b {
                break;
            }
            blocks.truncate(blocks.len() - 2);
            blocks.push(((a * na as f32 + b * nb as f32) / (na + nb) as f32, na + nb));
        }
    }
    let last = (bottom - ys.len().saturating_sub(1) as f32 * gap).max(top);
    let starts = blocks.iter().flat_map(|(start, count)| std::iter::repeat_n(start.clamp(top, last), *count));
    starts.enumerate().map(|(i, start)| start + i as f32 * gap).collect()
}

fn stack_levels(levels: &[(&str, f32)], gap: f32, top: f32, bottom: f32) -> Vec<(Range<usize>, f32)> {
    let mut groups: Vec<Range<usize>> = (0..levels.len()).map(|i| i..i + 1).collect();
    loop {
        let ys: Vec<f32> = groups.iter().map(|g| levels[g.clone()].iter().map(|l| l.1).sum::<f32>() / g.len() as f32).collect();
        let placed = spread(&ys, gap, top, bottom);
        let fits = groups.len().saturating_sub(1) as f32 * gap <= bottom - top;
        let crowded = ys.iter().zip(&placed).any(|(y, at)| (y - at).abs() > gap * 1.25);
        let same = |k: usize| levels[groups[k].start..groups[k + 1].end].iter().all(|l| l.0 == levels[groups[k].start].0);
        let closest = |wanted: &dyn Fn(usize) -> bool| {
            (0..groups.len().saturating_sub(1)).filter(|k| wanted(*k)).min_by(|a, b| (ys[a + 1] - ys[*a]).total_cmp(&(ys[b + 1] - ys[*b])))
        };
        let near = |k: usize| same(k) && ys[k + 1] - ys[k] < gap;
        let merge = if !fits {
            closest(&same).or_else(|| closest(&|_| true))
        } else if crowded {
            closest(&near)
        } else {
            closest(&|k| near(k) && (groups[k].len() > 1 || groups[k + 1].len() > 1))
        };
        let Some(k) = merge else {
            return groups.into_iter().zip(placed).collect();
        };
        groups[k].end = groups[k + 1].end;
        groups.remove(k + 1);
    }
}

fn axis_rows(ys: &[f32], taken: &[(f32, f32)], half: f32, top: f32, bottom: f32) -> Vec<Option<f32>> {
    let mut blocks = taken.to_vec();
    blocks.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut spans = Vec::new();
    let mut from = top;
    for (y, block) in blocks {
        spans.push((from, y - block - half - 1.));
        from = from.max(y + block + half + 1.);
    }
    spans.push((from, bottom));
    spans.retain(|(a, b)| a <= b);
    let away = |y: f32, (a, b): (f32, f32)| (y - y.clamp(a, b)).abs();
    let homes: Vec<Option<usize>> = ys.iter().map(|y| (0..spans.len()).min_by(|a, b| away(*y, spans[*a]).total_cmp(&away(*y, spans[*b]))).filter(|k| away(*y, spans[*k]) <= half)).collect();
    let mut rows = vec![None; ys.len()];
    for (k, (a, b)) in spans.into_iter().enumerate() {
        let members: Vec<usize> = (0..ys.len()).filter(|i| homes[*i] == Some(k)).collect();
        let wanted: Vec<f32> = members.iter().map(|i| ys[*i]).collect();
        for (i, y) in members.into_iter().zip(spread(&wanted, half * 2., a, b)) {
            rows[i] = (y <= b + 0.01 && (y - ys[i]).abs() <= half * 1.25).then_some(y);
        }
    }
    rows
}

pub struct ChartLevel {
    price: i64,
    name: &'static str,
    size: String,
    color: Rgba,
    alpha: f32,
}

struct Frame {
    candles: Vec<Candle>,
    coin: String,
    interval: usize,
    interval_ms: u64,
    szd: u8,
    levels: Vec<ChartLevel>,
}

struct Layout {
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
    gutter: f32,
    strip: f32,
    hitboxes: Option<[Hitbox; 3]>,
}

fn layout(bounds: Bounds<Pixels>, f: &Frame, window: &mut Window) -> Layout {
    let (ox, oy, w, h) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y), f32::from(bounds.size.width), f32::from(bounds.size.height));
    let n = f.candles.len();
    let probe = f.candles.last().map(|c| num::px(c.c, f.szd)).unwrap_or_default();
    let gutter = (width_of(window, &probe) + 24.).max(46.);
    let strip = LINE_H + 9.;
    let (x0, x1, y0, y1) = (ox, ox + w - gutter, oy, oy + h - strip);
    let mut out = Layout { x0, x1, y0, y1, gutter, strip, hitboxes: None };
    if w < 120. || h < 80. || n == 0 || x1 - x0 < 60. || y1 - y0 < 60. {
        return out;
    }
    let corners = |a: (f32, f32), b: (f32, f32)| Bounds::from_corners(point(px(a.0), px(a.1)), point(px(b.0), px(b.1)));
    out.hitboxes = Some([
        window.insert_hitbox(corners((x0, y0), (x1, y1)), HitboxBehavior::Normal),
        window.insert_hitbox(corners((x1, y0), (x1 + gutter, y1)), HitboxBehavior::Normal),
        window.insert_hitbox(corners((x0, y1), (x1, y1 + strip)), HitboxBehavior::Normal),
    ]);
    out
}

#[allow(clippy::too_many_lines)]
fn paint(f: Frame, l: Layout, s: &mut State, window: &mut Window, cx: &mut App) {
    s.geom = Geom::default();
    let Some(hitboxes) = l.hitboxes else { return };
    let candles = &f.candles;
    let n = candles.len();
    let newest = candles[n - 1];
    let (x0, x1, y0, y1, gutter, strip) = (l.x0, l.x1, l.y0, l.y1, l.gutter, l.strip);
    let (plot_w, plot_h) = (x1 - x0, y1 - y0);

    let key = (f.coin.clone(), f.interval);
    if s.framed.as_ref() != Some(&key) {
        s.framed = Some(key);
        s.reset();
        s.last_open_ms = 0;
        s.last_bar_visible = true;
        s.measure = Measure::default();
    }
    if s.last_open_ms != 0 && newest.open_ms > s.last_open_ms {
        let at = candles.partition_point(|c| c.open_ms < s.last_open_ms);
        if at < n && candles[at].open_ms == s.last_open_ms && !s.last_bar_visible {
            s.right_offset -= (n - 1 - at) as f64;
        }
    }
    s.last_open_ms = newest.open_ms;

    let last_bar = (n - 1) as f64;
    let bars_visible = plot_w as f64 / s.spacing as f64;
    let keep = MIN_VISIBLE.min(n as f64);
    s.right_offset = clampf(s.right_offset, -last_bar - 1. + keep, bars_visible - keep);
    let right_bar = last_bar + s.right_offset;
    s.last_bar_visible = s.right_offset >= 0. && s.right_offset <= bars_visible;
    let left_bar = right_bar - bars_visible;
    let i0 = ((left_bar.floor() as i64 - 1).clamp(0, n as i64 - 1)) as usize;
    let i1 = ((right_bar.ceil() as i64 + 1).clamp(0, n as i64 - 1)) as usize;

    if s.auto_price {
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for c in &candles[i0..=i1] {
            lo = lo.min(to_f(c.l));
            hi = hi.max(to_f(c.h));
        }
        if !(hi > lo) {
            let mid = if hi > f64::MIN { hi } else { to_f(newest.c) };
            (lo, hi) = (mid * 0.999, mid * 1.001);
        }
        let bottom = if s.volume { BOTTOM_MARGIN_VOLUME } else { BOTTOM_MARGIN };
        let space = |v: f64| if s.log { v.max(1e-12).log10() } else { v };
        let (a, b) = (space(lo), space(hi));
        let span = (b - a).max(1e-9);
        let top = TOP_MARGIN.max((LEGEND_H / plot_h) as f64).min(0.35);
        let usable = 1. - top - bottom;
        let (na, nb) = (a - span / usable * bottom, b + span / usable * top);
        let back = |v: f64| if s.log { 10f64.powf(v) } else { v };
        (s.lo, s.hi) = (back(na), back(nb));
    }
    s.lo = s.lo.clamp(1e-9, 1e9);
    s.hi = s.hi.clamp(1e-9, 1e9);
    if !(s.hi > s.lo) {
        let mid = to_f(newest.c).clamp(1e-9, 1e9);
        (s.lo, s.hi) = (mid * 0.99, mid * 1.01);
    }
    let (lo, hi, log, spacing) = (s.lo, s.hi, s.log, s.spacing);
    let x_of = |bar: f64| x0 + ((bar - left_bar) * spacing as f64) as f32;
    let y_of = |price: f64| y1 - price_frac(price, lo, hi, log) as f32 * plot_h;
    s.geom = Geom { x0, x1, y0, y1, gutter, strip, n };

    let dragging_plot = s.grab == Grab::Plot && s.dragged;
    window.set_cursor_style(if dragging_plot { CursorStyle::ClosedHand } else { CursorStyle::Crosshair }, &hitboxes[0]);
    window.set_cursor_style(CursorStyle::ResizeUpDown, &hitboxes[1]);
    window.set_cursor_style(CursorStyle::ResizeLeftRight, &hitboxes[2]);

    let hover = s.hover.filter(|p| s.geom.in_plot(*p) && !matches!(s.grab, Grab::PriceAxis | Grab::TimeAxis));
    let hover_index = hover.and_then(|p| {
        let b = (left_bar + (f32::from(p.x) - x0) as f64 / spacing as f64).round() as i64;
        (0..n as i64).contains(&b).then_some(b as usize)
    });

    let max_dp = 6 - f.szd.min(6) as usize;
    let (pticks, pdecimals) = price_ticks(lo, hi, plot_h, LINE_H * 2.5, log, max_dp);
    let tticks = time_ticks(candles, i0, i1, f.interval_ms, spacing, (LINE_H + 4.) * 5.);
    let major = tticks.iter().map(|t| t.weight).fold(Weight::Minor, |a, b| if b > a { b } else { a });

    let plot = Bounds::from_corners(point(px(x0), px(y0)), point(px(x1), px(y1)));
    let grid: Hsla = pal().grid.into();
    let (bull, bear): (Hsla, Hsla) = (pal().bid.into(), pal().ask.into());
    let body_w = body_width(spacing);
    let half_w = body_w * 0.5;
    let volume = s.volume;
    window.with_content_mask(Some(ContentMask { bounds: plot }), |window| {
        for v in &pticks {
            let y = y_of(to_f(*v)).floor();
            rect(window, x0, y, x1, y + 1., grid);
        }
        for t in &tticks {
            let x = x_of(t.index as f64).floor();
            rect(window, x, y0, x + 1., y1, grid);
        }
        if volume {
            let max_vol = candles[i0..=i1].iter().map(|c| to_f(c.v)).fold(0., f64::max);
            if max_vol > 0. {
                let band = plot_h * VOLUME_FRAC;
                for (i, c) in candles.iter().enumerate().take(i1 + 1).skip(i0) {
                    let h = (band * (to_f(c.v) / max_vol) as f32).max(1.);
                    let left = (x_of(i as f64) - half_w).round();
                    rect(window, left, y1 - h, left + body_w, y1, hsla(if c.c >= c.o { pal().bid } else { pal().ask }, 0.42));
                }
            }
        }
        for (i, k) in candles.iter().enumerate().take(i1 + 1).skip(i0) {
            let c = if k.c >= k.o { bull } else { bear };
            let cx_ = x_of(i as f64);
            let wick = cx_.floor();
            let (y_hi, y_lo) = (y_of(to_f(k.h)), y_of(to_f(k.l)));
            let (y_o, y_c) = (y_of(to_f(k.o)).round(), y_of(to_f(k.c)).round());
            let left = (cx_ - half_w).round();
            rect(window, wick, y_hi, wick + 1., y_lo.max(y_hi + 1.), c);
            let (top, bottom) = (y_o.min(y_c), y_o.max(y_c));
            rect(window, left, top, left + body_w, bottom.max(top + 1.), c);
        }
    });

    let tag_half = LINE_H * 0.5 + 3.;
    let mut taken: Vec<(f32, f32)> = Vec::new();
    if let Some(p) = hover {
        taken.push((f32::from(p.y), tag_half));
    }
    let mut levels: Vec<(&ChartLevel, f32)> = f.levels.iter().filter(|l| l.price > 0).map(|l| (l, y_of(to_f(l.price)))).filter(|(_, y)| *y >= y0 && *y <= y1).collect();
    levels.sort_by(|a, b| a.1.total_cmp(&b.1));
    let named: Vec<(&str, f32)> = levels.iter().map(|(l, y)| (l.name, *y)).collect();
    let row_half = LEVEL_ROW * 0.5;
    let groups = stack_levels(&named, LEVEL_ROW, y0 + row_half + 1., y1 - row_half - 1.);
    let level_right = x1 - 8.;
    let texts: Vec<String> = groups
        .iter()
        .map(|(g, _)| {
            let name = levels[g.start].0.name;
            match g.len() {
                1 => name.to_string(),
                count if levels[g.clone()].iter().all(|(l, _)| l.name == name) => format!("{name} \u{d7}{count}"),
                count => format!("{name} +{}", count - 1),
            }
        })
        .collect();
    let hot = hover.and_then(|p| {
        let (mx, my) = (f32::from(p.x), f32::from(p.y));
        let on_label = groups.iter().zip(&texts).position(|((_, y), text)| {
            (my - y).abs() <= row_half && mx >= level_right - f32::from(shape_sized(window, text, LEVEL_LABEL, grid).width) - 4.
        });
        on_label.or_else(|| {
            let (i, (_, y)) = levels.iter().enumerate().min_by(|(_, a), (_, b)| (a.1 - my).abs().total_cmp(&(b.1 - my).abs()))?;
            ((y - my).abs() <= LEVEL_REACH).then(|| groups.iter().position(|(g, _)| g.contains(&i)))?
        })
    });
    window.with_content_mask(Some(ContentMask { bounds: plot }), |window| {
        for (k, (g, _)) in groups.iter().enumerate() {
            for (level, y) in &levels[g.clone()] {
                let alpha = if hot == Some(k) { 1. } else { level.alpha };
                dashed_h(window, x0, x1, *y, hsla(level.color, alpha), 1., 4., 5.);
            }
        }
    });

    rect(window, x1.floor(), y0, x1.floor() + 1., y1 + strip, grid);
    rect(window, x0, y1.floor(), x1 + gutter, y1.floor() + 1., grid);
    for t in &tticks {
        let w = width_of(window, &t.label);
        let left = x_of(t.index as f64) - w * 0.5;
        if left < x0 || left + w > x1 {
            continue;
        }
        let color = if t.weight >= major && major != Weight::Minor { pal().axis } else { pal().muted };
        draw(window, cx, &t.label, left.round(), y1 + 4., color.into());
    }

    if newest.c > 0 {
        let y = y_of(to_f(newest.c));
        let tint = if newest.c >= newest.o { pal().bid } else { pal().ask };
        if y >= y0 && y <= y1 {
            window.with_content_mask(Some(ContentMask { bounds: plot }), |window| dashed_h(window, x0, x1, y, hsla(tint, 0.8), 1., 2., 2.));
        }
        let tag_y = y.clamp(y0 + tag_half + 1., y1 - tag_half - 1.);
        if free(&taken, tag_y, tag_half) {
            taken.push((tag_y, tag_half));
            gutter_tag(window, cx, x1, x1 + gutter, tag_y, &num::px(newest.c, f.szd), tint.into(), contrast(tint), if y < y0 { -1 } else if y > y1 { 1 } else { 0 });
            let close_ms = newest.open_ms + f.interval_ms;
            let now = now_ms();
            if close_ms > now {
                let left = (close_ms - now).div_ceil(1000);
                let countdown = match left {
                    86_400.. => format!("{}d {}h", left / 86_400, left % 86_400 / 3600),
                    3600.. => format!("{}:{:02}:{:02}", left / 3600, left % 3600 / 60, left % 60),
                    _ => format!("{}:{:02}", left / 60, left % 60),
                };
                let cy = tag_y + tag_half * 2. + 2.;
                if cy + tag_half < y1 {
                    gutter_tag(window, cx, x1, x1 + gutter, cy, &countdown, pal().chip.into(), tint.into(), 0);
                    taken.push((cy, tag_half));
                }
            }
        }
    }

    if let Some(p) = hover {
        let (mx, my) = (f32::from(p.x), f32::from(p.y));
        let cx_ = hover_index.map_or(mx, |i| x_of(i as f64));
        let cross = hsla(pal().crosshair, 0.86);
        window.with_content_mask(Some(ContentMask { bounds: plot }), |window| {
            dashed_v(window, y0, y1, cx_, cross, 6., 6.);
            dashed_h(window, x0, x1, my, cross, 1., 6., 6.);
        });
        let price = to_i(frac_price((y1 - my) as f64 / plot_h as f64, lo, hi, log));
        gutter_tag(window, cx, x1, x1 + gutter, my, &num::px(price, f.szd), pal().chip.into(), pal().text.into(), 0);
        if let Some(i) = hover_index {
            let stamp = bar_time(candles[i].open_ms, f.interval_ms);
            let w = width_of(window, &stamp);
            let bx = (cx_ - w * 0.5 - 6.).max(x0).min(x1 - w - 12.);
            round_rect(window, bx, y1 + 1., bx + w + 12., y1 + strip, 2., pal().chip.into());
            draw(window, cx, &stamp, bx + 6., y1 + 4., pal().text.into());
        }
    }

    let detail = |l: &ChartLevel| {
        let size = if l.size.is_empty() { String::new() } else { format!(" {}", l.size) };
        format!("{}{size} @ {}", l.name, num::px(l.price, f.szd))
    };
    let opened = hot.map(|k| {
        let (g, y) = &groups[k];
        let tail = (g.len() - 1) as f32 * LEVEL_ROW;
        let first = (y - tail * 0.5).min(y1 - row_half - 1. - tail).max(y0 + row_half + 1.);
        (&levels[g.clone()], first, first + tail)
    });
    let label_ys: Vec<f32> = groups.iter().map(|(_, y)| *y).collect();
    let axis = axis_rows(&label_ys, &taken, row_half, y0 + row_half + 1., y1 - row_half - 1.);
    for (k, (g, y)) in groups.iter().enumerate() {
        let level = levels[g.start].0;
        let covered = opened.as_ref().is_some_and(|(_, first, last)| *y > first - LEVEL_ROW + 0.5 && *y < last + LEVEL_ROW - 0.5);
        if !covered {
            window.with_content_mask(Some(ContentMask { bounds: plot }), |window| level_row(window, cx, &texts[k], level_right, *y, level.color.into()));
        }
        if let Some(at) = axis[k].filter(|_| g.len() == 1) {
            taken.push((at, row_half - 1.));
            let line = shape_sized(window, &num::px(level.price, f.szd), LEVEL_LABEL, level.color.into());
            let _ = line.paint(point(px(x1 + 8.), px((at - row_half).round())), px(LEVEL_ROW), TextAlign::Left, None, window, cx);
        }
    }
    if let Some((rows, first, _)) = opened {
        window.with_content_mask(Some(ContentMask { bounds: plot }), |window| {
            for (i, (level, _)) in rows.iter().enumerate() {
                level_row(window, cx, &detail(level), level_right, first + i as f32 * LEVEL_ROW, level.color.into());
            }
        });
    }

    let m = s.measure;
    if m.shown && m.from_price > 0 && m.to_price > 0 {
        let (ax, bx) = (x_of(m.from_index as f64), x_of(m.to_index as f64));
        let (ay, by) = (y_of(to_f(m.from_price)), y_of(to_f(m.to_price)));
        let (lx, rx, ty, bottom) = (ax.min(bx), ax.max(bx), ay.min(by), ay.max(by));
        if rx - lx >= 2. || bottom - ty >= 2. {
            let line: Hsla = pal().measure.into();
            let tick = SCALE / 10i64.pow(max_dp as u32);
            let delta = m.to_price - m.from_price;
            let bars = m.to_index - m.from_index;
            let (from, to) = (m.from_index.min(m.to_index).max(0), m.from_index.max(m.to_index).min(n as i64 - 1));
            let volume: f64 = if from <= to { candles[from as usize..=to as usize].iter().map(|c| to_f(c.v)).sum() } else { 0. };
            let lines = [
                format!("{} ({}) {}", num::px(delta, f.szd), num::pct(num::mul_div(delta, SCALE, m.from_price), 2), num::count(if tick > 0 { delta / tick } else { 0 })),
                format!("{bars} bars, {}{}", if bars < 0 { "-" } else { "" }, num::duration(bars.unsigned_abs() * f.interval_ms)),
                format!("Vol {}", compact(volume)),
            ];
            let widths: Vec<f32> = lines.iter().map(|t| width_of(window, t)).collect();
            let text_w = widths.iter().copied().fold(0., f32::max);
            let (box_w, box_h) = (text_w + 24., LINE_H * 3. + 8. + 14.);
            let box_x = ((lx + rx) * 0.5 - box_w * 0.5).max(x0 + 4.).min((x1 - box_w - 4.).max(x0 + 4.));
            let mut box_y = ty - box_h - 8.;
            if box_y < y0 + 2. {
                box_y = (bottom + 8.).min(y1 - box_h - 2.);
            }
            box_y = box_y.max(y0 + 2.).min((y1 - box_h - 2.).max(y0 + 2.));
            window.with_content_mask(Some(ContentMask { bounds: plot }), |window| {
                rect(window, lx, ty, rx, bottom, hsla(pal().accent, 0.13));
                window.paint_quad(outline(Bounds::from_corners(point(px(lx), px(ty)), point(px(rx), px(bottom))), hsla(pal().accent, 0.47), BorderStyle::Solid));
                arrow_line(window, ((lx + rx) * 0.5, ay), ((lx + rx) * 0.5, by), line);
                arrow_line(window, (ax, (ty + bottom) * 0.5), (bx, (ty + bottom) * 0.5), line);
                round_rect(window, box_x, box_y, box_x + box_w, box_y + box_h, 5., line);
                for (i, text) in lines.iter().enumerate() {
                    draw(window, cx, text, (box_x + (box_w - widths[i]) * 0.5).round(), (box_y + 7. + (LINE_H + 4.) * i as f32).round(), rgb(0xECEEF1).into());
                }
            });
        }
    }

    let li = hover_index.unwrap_or(n - 1);
    let k = candles[li];
    let tint: Hsla = if k.c >= k.o { bull } else { bear };
    let ly2 = y0 + 36.;
    let values = [k.o, k.h, k.l, k.c].map(|v| num::px(v, f.szd));
    let widest = num::px(to_i(s.hi), f.szd);
    let mut value_w = width_of(window, &widest);
    for v in &values {
        value_w = value_w.max(width_of(window, v));
    }
    let mut lx = x0 + 10.;
    for (key, value) in ["O", "H", "L", "C"].iter().zip(&values) {
        if lx + value_w + 20. > x1 {
            break;
        }
        lx += draw(window, cx, key, lx, ly2, pal().muted.into()) + 4.;
        draw(window, cx, value, lx, ly2, tint);
        lx += value_w + 10.;
    }
    let prev_close = if li > 0 { candles[li - 1].c } else { k.o };
    if prev_close > 0 {
        let change = num::pct(num::mul_div(k.c - prev_close, SCALE, prev_close), 2);
        let text = format!("{}{change}", if k.c >= prev_close { "+" } else { "" });
        if lx < x1 - 80. {
            draw(window, cx, &text, lx, ly2, if k.c >= prev_close { bull } else { bear });
        }
        lx += width_of(window, "+00.00%").max(width_of(window, &text)) + 12.;
    }
    if lx < x1 - 90. {
        let w = draw(window, cx, "V", lx, ly2, pal().muted.into());
        draw(window, cx, &compact(to_f(k.v)), lx + w + 4., ly2, tint);
    }

    for v in &pticks {
        let y = y_of(to_f(*v));
        if y < y0 + 2. || y > y1 - 2. || !free(&taken, y, tag_half) {
            continue;
        }
        draw(window, cx, &num::fixed(*v, pdecimals, false), x1 + 8., (y - LINE_H * 0.5).round(), pal().muted.into());
    }
}

pub const MAX_PANES: usize = 4;

pub struct Pane {
    pub coin: Option<String>,
    pub interval: usize,
    pub chart: Chart,
}

impl Pane {
    pub fn new(coin: Option<String>, interval: usize) -> Self {
        Self { coin, interval, chart: Chart::default() }
    }

    pub fn restored(coin: Option<String>, interval: usize, log: bool, volume: bool) -> Self {
        let pane = Self::new(coin, interval);
        {
            let mut s = pane.chart.s.borrow_mut();
            (s.log, s.volume) = (log, volume);
        }
        pane
    }

    pub fn view(&self) -> (bool, bool) {
        let s = self.chart.s.borrow();
        (s.log, s.volume)
    }
}

impl Parsec {
    pub fn pane_coin(&self, k: usize) -> String {
        self.panes[k].coin.clone().unwrap_or_else(|| self.m.coin.clone())
    }

    pub fn sync_charts(&mut self) {
        let charts: Vec<(String, usize)> =
            (0..self.panes.len()).map(|k| (self.pane_coin(k), self.panes[k].interval)).filter(|(coin, _)| self.m.asset(coin).is_some()).collect();
        self.m.set_charts(&charts);
    }

    pub fn pick_pane_coin(&mut self, k: usize, coin: &str) {
        if k == 0 {
            self.m.select(coin);
        } else if let Some(pane) = self.panes.get_mut(k) {
            pane.coin = Some(coin.to_string());
        }
    }

    fn active(&self) -> usize {
        self.active_pane.min(self.panes.len() - 1)
    }

    fn active_chart(&self) -> std::cell::RefMut<'_, State> {
        self.panes[self.active()].chart.s.borrow_mut()
    }

    fn add_pane(&mut self) {
        if self.panes.len() >= MAX_PANES {
            return;
        }
        let shown: Vec<String> = (0..self.panes.len()).map(|k| self.pane_coin(k)).collect();
        let Some(coin) = self.m.universe.iter().find(|a| !a.is_delisted && !shown.contains(&a.name)).map(|a| a.name.clone()) else {
            return;
        };
        let interval = self.panes[self.active()].interval;
        self.panes.push(Pane::new(Some(coin), interval));
        self.active_pane = self.panes.len() - 1;
    }

    fn close_pane(&mut self, k: usize) {
        if k == 0 || k >= self.panes.len() {
            return;
        }
        self.panes.remove(k);
        if self.active_pane >= k {
            self.active_pane -= 1;
        }
        if matches!(self.open, Some(Popup::PaneCoin(_))) {
            self.open = None;
        }
    }

    fn chart_levels(&self, coin: &str, szd: u8) -> Vec<ChartLevel> {
        let mut levels = Vec::new();
        if let Some(p) = self.m.position(coin) {
            levels.push(ChartLevel { price: p.entry_px, name: if p.szi < 0 { "SHORT" } else { "LONG" }, size: num::qty(p.szi.abs(), szd), color: pal().text, alpha: 0.4 });
            let (liq, estimate) = self.m.liquidation(p);
            levels.push(ChartLevel { price: liq, name: if estimate { "LIQ EST" } else { "LIQ" }, size: String::new(), color: pal().ask, alpha: 0.7 });
        }
        for o in self.m.open_orders.iter().filter(|o| o.coin == coin) {
            let (name, color) = match (o.is_trigger, o.is_tp(), o.is_buy()) {
                (true, true, _) => ("TP", pal().bid),
                (true, false, _) => ("SL", pal().warn),
                (false, _, true) => ("BUY", pal().bid),
                (false, _, false) => ("SELL", pal().ask),
            };
            let size = if o.sz > 0 { num::qty(o.sz, szd) } else { String::new() };
            levels.push(ChartLevel { price: if o.is_trigger { o.trigger_px } else { o.limit_px }, name, size, color, alpha: 0.4 });
        }
        levels.truncate(24);
        levels
    }

    pub fn chart_panel(&mut self, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let active = self.active();
        let interval = self.panes[active].interval;
        let (volume, armed) = {
            let s = self.panes[active].chart.s.borrow();
            (s.volume, s.measure.armed)
        };
        let can_add = self.panes.len() < MAX_PANES && !self.m.universe.is_empty();
        let quick = QUICK.iter().position(|i| *i == interval);
        let roomy = width >= QUICK.len() as f32 * QUICK_W + 210.;
        let listed = !roomy || quick.is_none();
        let open = self.open == Some(Popup::Interval);
        let more = div()
            .child(
                dropdown("interval-more", if listed { INTERVAL_LABELS[interval] } else { "More" }, open)
                    .tone(if listed { Tone::Neutral } else { Tone::Plain })
                    .width(74.)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle(Popup::Interval, window, cx))),
            )
            .when(open, |d| d.child(self.interval_menu(interval, cx)));
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(TOOLBAR))
            .px(px(8.))
            .border_b_1()
            .border_color(pal().border)
            .when(roomy, |d| {
                let labels = QUICK.iter().map(|i| INTERVAL_LABELS[*i].into()).collect();
                d.child(div().w(px(QUICK.len() as f32 * QUICK_W)).flex_none().text_size(px(SMALL)).child(segmented("intervals", labels, quick, None, CONTROL, |i| {
                    cx.listener(move |this, _, _, cx| this.pick_interval(QUICK[i], cx))
                })))
            })
            .child(more)
            .child(div().flex_1())
            .child(icon_button("volume", icons::BARS).active(volume).tooltip(if volume { "Hide volume" } else { "Show volume" }).on_click(cx.listener(|this, _, _, cx| {
                let mut s = this.active_chart();
                s.volume = !s.volume;
                cx.notify();
            })))
            .child(icon_button("measure", icons::RULER).active(armed).tooltip("Measure: drag across the chart to read the change in price, time and volume").on_click(cx.listener(|this, _, _, cx| {
                let mut s = this.active_chart();
                s.measure.armed = !s.measure.armed;
                cx.notify();
            })))
            .child(icon_button("add-pane", icons::PLUS).enabled(can_add).tooltip(if can_add { "Add a chart for another coin (up to 4)" } else { "Four charts at most" }).on_click(cx.listener(|this, _, _, cx| {
                this.add_pane();
                cx.notify();
            })));
        let grid = self.chart_grid(cx);
        div().size_full().flex().flex_col().child(toolbar).child(div().flex_1().min_h_0().flex().flex_col().child(grid))
    }

    fn pick_interval(&mut self, interval: usize, cx: &mut Context<Self>) {
        self.open = None;
        let k = self.active();
        self.panes[k].interval = interval;
        self.sync_charts();
        cx.notify();
    }

    fn interval_menu(&self, current: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        const GROUPS: [(&str, Range<usize>); 4] = [("Seconds", 0..4), ("Minutes", 4..8), ("Hours", 8..10), ("Days", 10..12)];
        popup(div().p(px(5.)).flex().flex_col().gap(px(8.)).on_mouse_down_out(Self::dismiss(cx)).children(GROUPS.map(|(name, group)| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(txt(name, pal().muted).w(px(62.)).text_size(px(SMALL)))
                .children(group.map(|i| {
                    button(("interval", i), INTERVAL_LABELS[i], true)
                        .tone(Tone::Plain)
                        .active(i == current)
                        .width(44.)
                        .height(26.)
                        .text(SMALL)
                        .on_click(cx.listener(move |this, _, _, cx| this.pick_interval(i, cx)))
                }))
        })))
    }

    fn chart_grid(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let n = self.panes.len();
        let mut cells: Vec<AnyElement> = (0..n).map(|k| self.pane_view(k, cx)).collect();
        if n == 1 {
            return cells.remove(0);
        }
        let (cols, rows) = (self.sizes.cols, self.sizes.rows);
        let second = cells.split_off(2);
        let two_rows = !second.is_empty();
        let row = |mut cells: Vec<AnyElement>| {
            let rest = cells.split_off(1);
            let first = cells.remove(0);
            let first = if rest.is_empty() { first } else { div().flex().flex_none().w(relative(cols)).min_w_0().child(first).into_any_element() };
            div().flex().min_h_0().gap(px(1.)).child(first).children(rest)
        };
        let top = row(cells);
        let probe = self.grid_bounds.clone();
        let split_cols = self.splitter("split-cols", Drag::PaneCols, cx).top_0().left(relative(cols)).ml(px(-3.5));
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .gap(px(1.))
            .bg(pal().canvas)
            .child(canvas(move |bounds, _, _| probe.set(bounds), |_, _, _, _| {}).absolute().size_full())
            .child(if two_rows { top.flex_none().h(relative(rows)) } else { top.flex_1() })
            .when(two_rows, |d| d.child(row(second).flex_1()))
            .child(if two_rows && n == 3 { split_cols.h(relative(rows)) } else { split_cols.bottom_0() })
            .when(two_rows, |d| d.child(self.splitter("split-rows", Drag::PaneRows, cx).left_0().right_0().top(relative(rows)).mt(px(-3.5))))
            .into_any_element()
    }

    fn pane_view(&mut self, k: usize, cx: &mut Context<Self>) -> AnyElement {
        let n = self.panes.len();
        let coin = self.pane_coin(k);
        let interval = self.panes[k].interval;
        let body = self.chart_body(k, cx);
        let picker = div()
            .child(
                dropdown(("pane-coin", k), if coin.is_empty() { "--".to_string() } else { coin }, self.open == Some(Popup::PaneCoin(k)))
                    .tone(Tone::Bare)
                    .height(24.)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active_pane = k;
                        this.toggle(Popup::PaneCoin(k), window, cx);
                    }))
                    .tooltip(if k == 0 { "The coin you trade: the book and ticket follow this chart." } else { "The coin for this chart only." }),
            )
            .when(self.open == Some(Popup::PaneCoin(k)), |d| d.child(self.coin_popup(Some(k), cx)));
        let close = (k > 0).then(|| {
            icon_button(("pane-close", k), icons::CLOSE).tone(Tone::Ghost).height(24.).tooltip("Close this chart").on_click(cx.listener(move |this, _, _, cx| {
                this.close_pane(k);
                cx.notify();
            }))
        });
        let (auto, log) = self.panes[k].chart.scale();
        let corner = |id: &'static str, label: &'static str, on: bool, tooltip: &'static str| {
            button((id, k), label, true).tone(Tone::Ghost).active(on).width(20.).height(20.).text(11.).tooltip(tooltip)
        };
        let scale = div()
            .absolute()
            .right(px(5.))
            .bottom(px(3.))
            .flex()
            .gap(px(3.))
            .occlude()
            .child(corner("auto", "A", auto, "Auto scale: fit prices to the candles on screen").on_click(cx.listener(move |this, _, _, cx| {
                this.active_pane = k;
                this.panes[k].chart.toggle_auto();
                cx.notify();
            })))
            .child(corner("log", "L", log, "Log scale").on_click(cx.listener(move |this, _, _, cx| {
                this.active_pane = k;
                this.panes[k].chart.toggle_log();
                cx.notify();
            })));
        let header = div()
            .absolute()
            .top(px(6.))
            .left(px(8.))
            .flex()
            .items_center()
            .gap_2()
            .occlude()
            .child(picker)
            .child(div().w(px(28.)).child(txt(INTERVAL_LABELS[interval], pal().muted)))
            .children(close);
        div()
            .id(("pane", k))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .relative()
            .bg(pal().bg)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if this.active_pane != k {
                        this.active_pane = k;
                        cx.notify();
                    }
                }),
            )
            .child(body)
            .child(header)
            .child(scale)
            .when(n > 1 && k == self.active(), |d| d.child(div().absolute().inset_0().border_1().border_color(hsla(pal().accent, 0.8))))
            .into_any_element()
    }

    fn chart_body(&mut self, k: usize, cx: &mut Context<Self>) -> AnyElement {
        let message = |text: String| div().pt(px(40.)).px_3().child(txt(text, pal().muted)).into_any_element();
        let coin = self.pane_coin(k);
        let interval = self.panes[k].interval;
        let Some(market) = self.m.markets.get(&coin).filter(|_| !coin.is_empty()) else {
            let listed = self.m.universe.is_empty() || self.m.asset(&coin).is_some();
            return message(if listed { "waiting for market data...".into() } else { format!("{coin} is not listed") });
        };
        let candles = market.candles[interval].clone();
        let label = INTERVAL_LABELS[interval];
        let venue_interval = interval >= FIRST_VENUE;
        let state = self.panes[k].chart.s.clone();
        let since = {
            let mut s = state.borrow_mut();
            if s.loading.as_ref().is_none_or(|(c, i, _)| *c != coin || *i != interval) {
                s.loading = Some((coin.clone(), interval, Instant::now()));
            }
            s.loading.as_ref().map_or(Duration::ZERO, |(_, _, at)| at.elapsed())
        };
        if venue_interval && candles.len() < 120 && since < Duration::from_secs(4) {
            return message(format!("loading {label} candles..."));
        }
        if candles.is_empty() {
            return message(if venue_interval {
                "no candles yet for this timeframe".into()
            } else {
                format!("{label} candles are built from live trades (the venue serves none below 1m) -- waiting for the first print.")
            });
        }
        let szd = self.m.sz_decimals(&coin);
        let levels = self.chart_levels(&coin, szd);
        let frame = Frame { candles, coin, interval, interval_ms: INTERVALS[interval].1, szd, levels };
        let paint_state = state.clone();
        div()
            .id(("chart-plot", k))
            .size_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    if this.panes.get(k).is_some_and(|p| p.chart.on_down(e.position, e.click_count, e.modifiers.shift)) {
                        cx.notify();
                    }
                }),
            )
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                if this.panes.get(k).is_some_and(|p| p.chart.on_wheel(e.position, e.delta, e.modifiers.shift)) {
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    move |bounds, window, _| {
                        let l = layout(bounds, &frame, window);
                        (frame, l)
                    },
                    move |_, (frame, l), window, cx| paint(frame, l, &mut paint_state.borrow_mut(), window, cx),
                )
                .size_full(),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{LEVEL_ROW, axis_rows, stack_levels};
    use std::ops::Range;

    fn assert_spaced(placed: &[(Range<usize>, f32)], top: f32, bottom: f32) {
        assert!(placed.windows(2).all(|w| w[1].1 - w[0].1 >= LEVEL_ROW - 0.01), "{placed:?}");
        assert!(placed.iter().all(|(_, y)| *y >= top - 0.01 && *y <= bottom + 0.01), "{placed:?}");
    }

    #[test]
    fn separate_levels_keep_their_true_height() {
        let placed = stack_levels(&[("TP", 50.), ("LONG", 120.), ("SL", 200.)], LEVEL_ROW, 8., 300.);
        assert_eq!(placed, vec![(0..1, 50.), (1..2, 120.), (2..3, 200.)]);
        assert!(stack_levels(&[], LEVEL_ROW, 8., 300.).is_empty());
    }

    #[test]
    fn close_levels_are_nudged_apart_evenly() {
        let placed = stack_levels(&[("LONG", 100.), ("SL", 104.)], LEVEL_ROW, 8., 300.);
        assert_eq!(placed, vec![(0..1, 95.), (1..2, 109.)]);
        let edge = stack_levels(&[("LONG", 298.), ("SL", 299.)], LEVEL_ROW, 8., 300.);
        assert_eq!(edge, vec![(0..1, 286.), (1..2, 300.)]);
    }

    #[test]
    fn a_crowd_of_one_kind_merges_and_leaves_the_rest_alone() {
        let mut levels = vec![("TP", 40.)];
        levels.extend((0..6).map(|i| ("BUY", 150. + i as f32)));
        levels.push(("LIQ", 260.));
        let placed = stack_levels(&levels, LEVEL_ROW, 8., 300.);
        assert_spaced(&placed, 8., 300.);
        assert_eq!(placed.len(), 3);
        assert_eq!(placed.first(), Some(&(0..1, 40.)));
        assert_eq!(placed.last(), Some(&(7..8, 260.)));
    }

    #[test]
    fn axis_prices_slide_clear_of_the_live_tag_or_hide() {
        let rows = axis_rows(&[50., 124., 138.], &[(100., 18.)], 7., 8., 300.);
        assert_eq!(rows, vec![Some(50.), Some(126.), Some(140.)]);
        assert_eq!(axis_rows(&[100.], &[(100., 18.)], 7., 8., 300.), vec![None]);
    }

    #[test]
    fn labels_always_fit_a_short_chart() {
        let names = ["SELL", "TP", "LONG", "SL"];
        let levels: Vec<(&str, f32)> = (0..24).map(|i| (names[i % 4], 8. + i as f32 * 2.)).collect();
        let placed = stack_levels(&levels, LEVEL_ROW, 8., 56.);
        assert_spaced(&placed, 8., 56.);
        assert_eq!(placed.iter().map(|(g, _)| g.len()).sum::<usize>(), 24);
    }
}
