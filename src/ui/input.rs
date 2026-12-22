use super::theme::*;
use gpui::*;
use std::ops::Range;
use zeroize::Zeroize;

actions!(text_input, [Backspace, Delete, Left, Right, SelectAll, Home, End, Paste, Copy, Cut, Submit]);

pub fn bind_keys(cx: &mut App) {
    let context = Some("TextInput");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("cmd-a", SelectAll, context),
        KeyBinding::new("cmd-v", Paste, context),
        KeyBinding::new("cmd-c", Copy, context),
        KeyBinding::new("cmd-x", Cut, context),
        KeyBinding::new("enter", Submit, context),
    ]);
}

pub enum InputEvent {
    Edited,
    Submitted,
}

/// A one-line field. Secret fields render as dots, refuse copy, and zero every buffer they drop.
pub struct TextInput {
    focus: FocusHandle,
    text: String,
    placeholder: SharedString,
    selection: Range<usize>,
    marked: Option<Range<usize>>,
    secret: bool,
    bare: bool,
    trailing: bool,
    pub disabled: bool,
    layout: Option<(ShapedLine, Bounds<Pixels>)>,
}

impl EventEmitter<InputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextInput {
    pub fn new(cx: &mut Context<Self>, placeholder: &str, secret: bool) -> Self {
        Self {
            focus: cx.focus_handle(),
            text: String::new(),
            placeholder: placeholder.to_string().into(),
            selection: 0..0,
            marked: None,
            secret,
            bare: false,
            trailing: false,
            disabled: false,
            layout: None,
        }
    }

    pub fn bare(cx: &mut Context<Self>, placeholder: &str) -> Self {
        let mut input = Self::new(cx, placeholder, false);
        input.bare = true;
        input
    }

    pub fn trailing(cx: &mut Context<Self>, placeholder: &str) -> Self {
        let mut input = Self::bare(cx, placeholder);
        input.trailing = true;
        input
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    pub fn set(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.text != text {
            self.replace_all(text.to_string());
            self.selection = self.text.len()..self.text.len();
            cx.notify();
        }
    }

    pub fn take(&mut self, cx: &mut Context<Self>) -> zeroize::Zeroizing<String> {
        let taken = zeroize::Zeroizing::new(std::mem::take(&mut self.text));
        self.selection = 0..0;
        self.marked = None;
        self.layout = None;
        cx.notify();
        taken
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        drop(self.take(cx));
    }

    fn replace_all(&mut self, text: String) {
        let mut old = std::mem::replace(&mut self.text, text);
        old.zeroize();
    }

    fn snap(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    fn edit(&mut self, range: Range<usize>, insert: &str, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let end = self.snap(range.end);
        let range = self.snap(range.start.min(end))..end;
        let mut next = String::with_capacity(self.text.len() + insert.len());
        next.push_str(&self.text[..range.start]);
        next.push_str(insert);
        next.push_str(&self.text[range.end..]);
        self.replace_all(next);
        let cursor = range.start + insert.len();
        self.selection = cursor..cursor;
        self.marked = None;
        cx.emit(InputEvent::Edited);
        cx.notify();
    }

    fn boundary(&self, offset: usize, forward: bool) -> usize {
        if forward {
            self.text[offset..].chars().next().map_or(offset, |c| offset + c.len_utf8())
        } else {
            self.text[..offset].chars().next_back().map_or(offset, |c| offset - c.len_utf8())
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = self.snap(offset);
        self.selection = offset..offset;
        cx.notify();
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        let mut range = self.selection.clone();
        if range.is_empty() {
            range.start = self.boundary(range.start, false);
        }
        self.edit(range, "", cx);
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        let mut range = self.selection.clone();
        if range.is_empty() {
            range.end = self.boundary(range.end, true);
        }
        self.edit(range, "", cx);
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selection.is_empty() { self.boundary(self.selection.start, false) } else { self.selection.start };
        self.move_to(to, cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selection.is_empty() { self.boundary(self.selection.end, true) } else { self.selection.end };
        self.move_to(to, cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.text.len(), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.selection = 0..self.text.len();
        cx.notify();
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.edit(self.selection.clone(), text.trim(), cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.secret && !self.selection.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.selection.clone()].to_string()));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.secret && !self.selection.is_empty() {
            self.copy(&Copy, window, cx);
            self.edit(self.selection.clone(), "", cx);
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(InputEvent::Submitted);
    }

    fn utf16_to_offset(&self, utf16: usize) -> usize {
        let mut count = 0;
        for (offset, c) in self.text.char_indices() {
            if count >= utf16 {
                return offset;
            }
            count += c.len_utf16();
        }
        self.text.len()
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        self.text[..offset].chars().map(char::len_utf16).sum()
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.utf16_to_offset(range.start)..self.utf16_to_offset(range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn shown(&self) -> String {
        if self.secret { "•".repeat(self.text.chars().count()) } else { self.text.clone() }
    }

    fn x_for(&self, offset: usize) -> Pixels {
        let Some((line, _)) = &self.layout else { return px(0.) };
        let index = if self.secret { self.text[..offset].chars().count() * '•'.len_utf8() } else { offset };
        line.x_for_index(index)
    }
}

impl Drop for TextInput {
    fn drop(&mut self) {
        self.text.zeroize();
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(&mut self, range: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let range = self.range_from_utf16(&range);
        actual.replace(self.range_to_utf16(&range));
        Some(if self.secret { String::new() } else { self.text[range].to_string() })
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selection), reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        let range = range.map(|r| self.range_from_utf16(&r)).or(self.marked.clone()).unwrap_or(self.selection.clone());
        self.edit(range, text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let start = range.as_ref().map(|r| self.utf16_to_offset(r.start)).or(self.marked.as_ref().map(|r| r.start)).unwrap_or(self.selection.start);
        self.replace_text_in_range(range, text, window, cx);
        self.marked = (!text.is_empty()).then(|| start..start + text.len());
    }

    fn bounds_for_range(&mut self, range: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range);
        let bounds = self.layout.as_ref().map_or(bounds, |(_, at)| *at);
        Some(Bounds::from_corners(
            point(bounds.left() + self.x_for(range.start), bounds.top()),
            point(bounds.left() + self.x_for(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(&mut self, point: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let (line, bounds) = self.layout.as_ref()?;
        let local = bounds.localize(&point)?;
        if self.text.is_empty() {
            return Some(0);
        }
        let index = line.closest_index_for_x(local.x);
        Some(self.offset_to_utf16(self.snap(if self.secret { self.utf16_to_offset(index / '•'.len_utf8()) } else { index })))
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let focused = self.focus.is_focused(window);
        let (shown, color) = if self.text.is_empty() { (self.placeholder.to_string(), pal().muted) } else { (self.shown(), pal().text) };
        let selection = self.selection.clone();
        let trailing = self.trailing;
        let frame = if self.bare {
            div().size_full()
        } else {
            div().w_full().h(px(super::widgets::FIELD)).px(px(10.)).rounded(px(6.)).bg(wash(if self.disabled { 0. } else { 0.05 })).border_1().border_color(if focused { pal().accent } else { wash(0.) })
        };
        frame
            .key_context("TextInput")
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::submit))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    let offset = match &this.layout {
                        Some((line, bounds)) if !this.secret && !this.text.is_empty() => line.closest_index_for_x(event.position.x - bounds.left()),
                        _ => this.text.len(),
                    };
                    this.move_to(offset, cx);
                }),
            )
            .flex()
            .items_center()
            .overflow_hidden()
            .child(
                canvas(
                    move |_, window, _| {
                        let style = window.text_style();
                        let run = TextRun { len: shown.len(), font: style.font(), color: color.into(), background_color: None, underline: None, strikethrough: None };
                        let size = style.font_size.to_pixels(window.rem_size());
                        (window.text_system().shape_line(shown.into(), size, &[run], None), size)
                    },
                    move |bounds, (line, font), window, cx| {
                        let focus = entity.read(cx).focus.clone();
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                        let slack = bounds.size.width - line.width - px(1.);
                        let (start, end, empty, at) = entity.update(cx, |input, _| {
                            input.layout = Some((line.clone(), bounds));
                            let (start, end) = (input.x_for(selection.start), input.x_for(selection.end));
                            let shift = if slack >= px(0.) { if trailing { slack } else { px(0.) } } else { slack.max(-end) };
                            let at = bounds + point(shift, px(0.));
                            input.layout = Some((line.clone(), at));
                            (start, end, input.text.is_empty(), at)
                        });
                        let middle = bounds.center().y;
                        let caret = |x: Pixels, width: Pixels| Bounds::new(point(at.left() + x, middle - font * 0.62), size(width, font * 1.24));
                        if focused && !empty && start != end {
                            window.paint_quad(fill(caret(start, end - start), pal().accent.opacity(0.3)));
                        }
                        let _ = line.paint(at.origin, bounds.size.height, TextAlign::Left, None, window, cx);
                        if focused {
                            let x = if !empty { end } else if trailing { line.width } else { px(0.) };
                            window.paint_quad(fill(caret(x, px(1.)), pal().text));
                        }
                    },
                )
                .size_full(),
            )
    }
}
