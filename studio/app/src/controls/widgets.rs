//! Controls the panes share, laid out the same way everywhere.
//!
//! - A **field** is one row: a quiet label on the left, its control on the
//!   right. A slider's and a **reading**'s label is in the same column.
//! - A **menu** shows the choice in force and opens to the others. It
//!   replaces a row of one button per choice.
//! - A **segmented control** is for two or three choices that are always
//!   in view.
//! - A **button row** fills its column, so its ends line up with the
//!   controls above and beneath it. One holds choices, of which the one in
//!   force is blue, or **actions**, which do something and have a bright
//!   edge.
//! - A **group** is the controls that belong together, on a ground of
//!   its own. A [`Panel`] is made of groups: a row's inspector, or the
//!   cards of a [page](super::page).
//! - A **section** folds, so a pane shows the controls in use and the
//!   titles of the rest.
//! - **Help** is hidden until a person turns it on in the top bar. A label
//!   is a word or two; the sentence that explains it is help.

use super::panes::{CONTROL, GROUP, QUIET, SELECTED, TEXT, WARNING};
use super::Studio;
use gpui::{div, prelude::*, px, relative, rgb, AnyElement, Context, ParentElement, SharedString};
use std::sync::atomic::{AtomicBool, Ordering};

/// The width of the column of labels: a field's, a slider's and a
/// reading's. The longest is a slider's, such as Core compression.
pub(super) const LABEL: f32 = 104.0;

/// The edge of an action's button.
const ACTION_EDGE: u32 = 0x5b9be0;
/// Such a button under the pointer.
const ACTION_HOVER: u32 = 0x343c47;
/// The ground of the button a person came for.
const MAIN_ACTION: u32 = 0x27425f;
/// The trash can.
const REMOVES: u32 = 0xe07a6e;
/// The ground of the button that removes something.
const REMOVE: u32 = 0xa33a30;

/// Whether help text is shown.
static HELP: AtomicBool = AtomicBool::new(false);

/// One choice of a menu.
pub(super) struct Pick {
    label: SharedString,
    on: bool,
    element: gpui::Stateful<gpui::Div>,
}

/// A panel's column of rows, with room between them.
pub(super) fn column() -> gpui::Div {
    div().flex().flex_col().gap(px(6.0))
}

/// A group of related controls: a column on a ground of its own.
pub(super) fn group() -> gpui::Div {
    column().p_2().rounded_md().bg(rgb(GROUP))
}

/// A row's inspector: its head, such as the row's name, then its controls
/// in groups. Each child goes into the group begun last, and a group with
/// nothing in it is not drawn.
pub(super) struct Panel {
    head: Vec<AnyElement>,
    groups: Vec<Group>,
    cards: bool,
}

/// One group of a [`Panel`]: its name, when it has one, and its controls.
#[derive(Default)]
struct Group {
    name: Option<SharedString>,
    /// What is at the end of its name's line.
    end: Option<AnyElement>,
    /// The color of its edge, when it has one.
    edge: Option<u32>,
    rows: Vec<AnyElement>,
}

impl Panel {
    pub(super) fn new() -> Self {
        Self {
            head: Vec::new(),
            groups: Vec::new(),
            cards: false,
        }
    }

    /// A panel whose groups are a page's cards: with more room, and larger
    /// names.
    pub(super) fn of_cards() -> Self {
        Self {
            cards: true,
            ..Self::new()
        }
    }

    /// Begins a group whose first control shows what it is of.
    pub(super) fn group(mut self) -> Self {
        self.groups.push(Group::default());
        self
    }

    /// Begins a group with a name.
    pub(super) fn named(mut self, name: impl Into<SharedString>) -> Self {
        self.groups.push(Group {
            name: Some(name.into()),
            ..Group::default()
        });
        self
    }

    /// Puts `element` at the end of the line of the last group's name.
    pub(super) fn end(mut self, element: impl IntoElement) -> Self {
        if let Some(group) = self.groups.last_mut() {
            group.end = Some(element.into_any_element());
        }
        self
    }

    /// Gives the last group an edge, so it is seen first.
    pub(super) fn edge(mut self, color: u32) -> Self {
        if let Some(group) = self.groups.last_mut() {
            group.edge = Some(color);
        }
        self
    }

    /// Adds the groups of `other`.
    pub(super) fn with(mut self, other: Panel) -> Self {
        self.head.extend(other.head);
        self.groups.extend(other.groups);
        self
    }
}

impl ParentElement for Panel {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.groups
            .last_mut()
            .map_or(&mut self.head, |group| &mut group.rows)
            .extend(elements);
    }
}

impl IntoElement for Panel {
    type Element = <gpui::Div as IntoElement>::Element;

    fn into_element(self) -> Self::Element {
        let cards = self.cards;
        let groups = self
            .groups
            .into_iter()
            .filter(|group| !group.rows.is_empty())
            .map(
                |Group {
                     name,
                     end,
                     edge,
                     rows,
                 }| {
                    let name = name.map(|name| {
                        if cards {
                            Studio::card_name(name)
                        } else {
                            Studio::group_name(name)
                        }
                    });
                    let head = match end {
                        Some(end) => Some(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(div().flex_1().min_w_0().children(name))
                                .child(end),
                        ),
                        None => name,
                    };
                    group()
                        .when(cards, |card| card.p_4().gap_2())
                        .when_some(edge, |card, edge| card.border_1().border_color(rgb(edge)))
                        .children(head)
                        .children(rows)
                },
            );
        column()
            .gap(px(if cards { 12.0 } else { 8.0 }))
            .children(self.head)
            .children(groups)
            .into_element()
    }
}

/// How a [`ButtonRow`] fills its column.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fill {
    /// One row, its buttons as wide as each other where their words fit.
    Row,
    /// As many rows as it takes.
    Flow,
    /// As many rows as it takes, of buttons that do something.
    Actions,
    /// Such buttons as wide as their words, in a column wider than they
    /// need.
    Line,
}

/// A row of buttons as wide as the column it is in, so its ends line up
/// with the menus, sliders and rows above and beneath it.
pub(super) struct ButtonRow {
    fill: Fill,
    buttons: Vec<gpui::Stateful<gpui::Div>>,
}

impl ButtonRow {
    fn new(fill: Fill) -> Self {
        Self {
            fill,
            buttons: Vec::new(),
        }
    }

    pub(super) fn child(mut self, button: gpui::Stateful<gpui::Div>) -> Self {
        self.buttons.push(button);
        self
    }

    pub(super) fn children(
        mut self,
        buttons: impl IntoIterator<Item = gpui::Stateful<gpui::Div>>,
    ) -> Self {
        self.buttons.extend(buttons);
        self
    }
}

impl IntoElement for ButtonRow {
    type Element = <gpui::Div as IntoElement>::Element;

    fn into_element(self) -> Self::Element {
        let fill = self.fill;
        div()
            .flex()
            .gap(px(if fill == Fill::Line { 8.0 } else { 2.0 }))
            .when(fill != Fill::Row, |row| row.flex_wrap())
            .children(self.buttons.into_iter().map(|button| {
                let button = button.text_center().whitespace_nowrap();
                match fill {
                    Fill::Row => button.flex_1().px_1(),
                    Fill::Flow => button.flex_grow(1.0),
                    Fill::Actions => Studio::action(button).flex_grow(1.0),
                    Fill::Line => Studio::action(button).px_3(),
                }
            }))
            .into_element()
    }
}

impl Studio {
    pub(super) fn help_shown() -> bool {
        HELP.load(Ordering::Relaxed)
    }

    pub(super) fn toggle_help() {
        HELP.fetch_xor(true, Ordering::Relaxed);
    }

    /// A sentence that explains a control. Hidden until help is turned on.
    pub(super) fn help(text: impl Into<SharedString>) -> Option<gpui::Div> {
        Self::help_shown().then(|| Self::note(text))
    }

    /// A menu's choice. `on` marks the choice in force.
    pub(super) fn pick(
        label: impl Into<SharedString>,
        id: impl Into<gpui::ElementId>,
        on: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self) + 'static,
    ) -> Pick {
        let label = label.into();
        Pick {
            label: label.clone(),
            on,
            element: Self::act(label, id, on, cx, action),
        }
    }

    /// A heading over the choices of a menu that follow it. `id` tells it
    /// from the menu's other rows.
    pub(super) fn pick_heading(
        label: impl Into<SharedString>,
        id: impl Into<gpui::ElementId>,
    ) -> Pick {
        let label = label.into();
        Pick {
            label: label.clone(),
            on: false,
            element: div()
                .id(id)
                .pt_1()
                .text_xs()
                .text_color(rgb(QUIET))
                .child(label),
        }
    }

    /// A menu's choice that opens a panel of the system, such as the one
    /// that asks for a file: its action is given the context a panel needs.
    pub(super) fn pick_that_asks(
        label: impl Into<SharedString>,
        id: impl Into<gpui::ElementId>,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Pick {
        let label = label.into();
        Pick {
            label: label.clone(),
            on: false,
            element: Self::button(label, id, false).on_click(cx.listener(move |this, _, _, cx| {
                this.open_menu = None;
                action(this, cx);
                cx.stop_propagation();
                cx.notify();
            })),
        }
    }

    /// A menu: the choice in force, or `placeholder` when there is none,
    /// and the other choices while it is open. One menu is open at a time,
    /// and choosing closes it.
    pub(super) fn menu(
        &self,
        key: impl Into<String>,
        placeholder: &str,
        picks: Vec<Pick>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let key = key.into();
        let open = self.open_menu.as_deref() == Some(key.as_str());
        let current = picks
            .iter()
            .find(|pick| pick.on)
            .map(|pick| pick.label.clone())
            .unwrap_or_else(|| placeholder.to_string().into());
        let toggled = key.clone();
        let head = div()
            .id(SharedString::from(format!("menu-{key}")))
            .flex()
            .justify_between()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_sm()
            .cursor_pointer()
            .bg(rgb(CONTROL))
            // A choice too long for the pane ends in an ellipsis; the open
            // menu shows it whole.
            .child(div().min_w_0().flex_1().truncate().child(current))
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(QUIET))
                    .child(if open { "▴" } else { "▾" }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_menu = if this.open_menu.as_deref() == Some(toggled.as_str()) {
                    None
                } else {
                    Some(toggled.clone())
                };
                cx.stop_propagation();
                cx.notify();
            }));
        let mut menu = div()
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .gap_px()
            .child(head);
        if open {
            menu = menu.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_px()
                    .pl_2()
                    .border_l_2()
                    .border_color(rgb(CONTROL))
                    .children(picks.into_iter().map(|pick| pick.element)),
            );
        }
        menu
    }

    /// A small button that opens the menu `key`, whose choices
    /// [`Self::menu_picks`] lists elsewhere: several fit in one row, where a
    /// [`Self::menu`] takes a row of its own. `what` is its tooltip, and
    /// `arrow` whether it carries a menu's arrow: a row of heads after one
    /// label, such as the layers list's Add row, leaves it out for room.
    pub(super) fn menu_head(
        &self,
        key: &str,
        label: &'static str,
        name: &'static str,
        what: &'static str,
        arrow: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let open = self.open_menu.as_deref() == Some(key);
        let toggled = key.to_string();
        div()
            .id(SharedString::from(format!("menu-{key}")))
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py(px(2.0))
            .rounded_sm()
            .text_xs()
            .whitespace_nowrap()
            .cursor_pointer()
            .role(gpui::Role::Button)
            .aria_label(name)
            .bg(rgb(if open { SELECTED } else { CONTROL }))
            .child(label)
            .when(arrow, |head| {
                head.child(
                    div()
                        .text_color(rgb(QUIET))
                        .child(if open { "▴" } else { "▾" }),
                )
            })
            .tooltip(super::top_bar::tip(name, what))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_menu = if this.open_menu.as_deref() == Some(toggled.as_str()) {
                    None
                } else {
                    Some(toggled.clone())
                };
                cx.stop_propagation();
                cx.notify();
            }))
    }

    /// The choices of the menu `key` while its [`Self::menu_head`] has it
    /// open; `None` while it is closed.
    pub(super) fn menu_picks(&self, key: &str, picks: Vec<Pick>) -> Option<gpui::Div> {
        (self.open_menu.as_deref() == Some(key)).then(|| {
            div()
                .flex()
                .flex_col()
                .gap_px()
                .pl_2()
                .border_l_2()
                .border_color(rgb(CONTROL))
                .children(picks.into_iter().map(|pick| pick.element))
        })
    }

    /// One row: a label on the left, its control on the right.
    pub(super) fn field(label: impl Into<SharedString>, control: impl IntoElement) -> gpui::Div {
        div()
            .flex()
            .items_start()
            .gap_2()
            .child(
                div()
                    .flex_none()
                    .w(px(LABEL))
                    .pt_1()
                    .text_xs()
                    .text_color(rgb(QUIET))
                    .child(label.into()),
            )
            .child(div().min_w_0().flex_1().flex().flex_col().child(control))
    }

    /// One measurement: a label, as a field's, with its value in small text.
    pub(super) fn reading(label: impl Into<SharedString>, value: String) -> gpui::Div {
        div()
            .flex()
            .gap_2()
            .text_xs()
            .child(
                div()
                    .flex_none()
                    .w(px(LABEL))
                    .text_color(rgb(QUIET))
                    .child(label.into()),
            )
            .child(div().min_w_0().flex_1().child(value))
    }

    /// The frame of two or three choices that are always in view.
    pub(super) fn segmented() -> gpui::Div {
        div().flex().gap_px().rounded_sm().overflow_hidden()
    }

    /// The name of a [`group`], its first line.
    pub(super) fn group_name(name: impl Into<SharedString>) -> gpui::Div {
        div().text_xs().text_color(rgb(TEXT)).child(name.into())
    }

    /// The name of a page's card.
    pub(super) fn card_name(name: impl Into<SharedString>) -> gpui::Div {
        div()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(name.into())
    }

    /// Choices that are always in view, in `columns` columns of one width.
    pub(super) fn choices(
        columns: u16,
        buttons: impl IntoIterator<Item = gpui::Stateful<gpui::Div>>,
    ) -> gpui::Div {
        // Nothing hides what overflows it: a part that does has no least
        // height, and a panel taller than the window would squash it
        // instead of scrolling.
        div().grid().grid_cols(columns).gap(px(2.0)).children(
            buttons
                .into_iter()
                .map(|button| button.min_w_0().px_1().text_center().whitespace_nowrap()),
        )
    }

    /// Two or three choices that are always in view, in a row that fills
    /// its column: as wide as each other where their words fit.
    pub(super) fn choice_row() -> ButtonRow {
        ButtonRow::new(Fill::Row)
    }

    /// Choices in rows that fill the column, as many to a row as fit: for
    /// choices whose number or words vary.
    pub(super) fn choice_flow() -> ButtonRow {
        ButtonRow::new(Fill::Flow)
    }

    /// Buttons that do something, in rows that fill the column.
    pub(super) fn actions() -> ButtonRow {
        ButtonRow::new(Fill::Actions)
    }

    /// Buttons that do something, as wide as their words: for a page, whose
    /// column is wider than they need.
    pub(super) fn action_line() -> ButtonRow {
        ButtonRow::new(Fill::Line)
    }

    /// Fills the button a person came for among several in a row of
    /// actions, such as Stack and open.
    pub(super) fn main_action(button: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
        button.bg(rgb(MAIN_ACTION))
    }

    /// A setting that is on or off: one button, blue while it is on.
    /// `change` is given what a click changes the setting to.
    pub(super) fn on_off(
        id: impl Into<gpui::ElementId>,
        on: bool,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Self, bool) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        Self::act(if on { "On" } else { "Off" }, id, on, cx, move |this| {
            change(this, !on)
        })
    }

    /// Words a person should not miss, on a ground of their own.
    pub(super) fn warning(words: impl IntoElement) -> gpui::Div {
        div()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(WARNING))
            .text_xs()
            .child(words)
    }

    /// A question before something is changed, with the button that goes
    /// ahead and **Cancel**. `go` is that button's label and id, and
    /// `removes` whether it takes something away.
    pub(super) fn question(
        words: impl IntoElement,
        go: (&'static str, SharedString),
        removes: bool,
        cx: &mut Context<Self>,
        yes: impl Fn(&mut Self) + 'static,
        no: impl Fn(&mut Self) + 'static,
    ) -> gpui::Div {
        let (label, id) = go;
        let cancel = SharedString::from(format!("{id}-cancel"));
        let half = |button: gpui::Stateful<gpui::Div>| button.flex_1().text_center();
        let yes = Self::act(label, id, false, cx, yes);
        column().child(Self::warning(words)).child(
            div()
                .flex()
                .gap_1()
                .child(half(if removes {
                    yes.bg(rgb(REMOVE))
                } else {
                    Self::action(Self::main_action(yes))
                }))
                .child(half(Self::act("Cancel", cancel, false, cx, no))),
        )
    }

    /// A trash can: it removes `name` from a list, or asks first.
    pub(super) fn trash(
        id: impl Into<gpui::ElementId>,
        name: impl Into<SharedString>,
        what: &'static str,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        super::top_bar::tinted_icon_button(id, super::icons::TRASH, REMOVES, name, what).on_click(
            cx.listener(move |this, _, _, cx| {
                this.open_menu = None;
                action(this);
                this.refresh_canvas();
                cx.stop_propagation();
                cx.notify();
            }),
        )
    }

    /// A bar `width` wide, filled to `share`. Without a share it fills and
    /// empties each second.
    pub(super) fn progress_bar(
        width: f32,
        share: Option<f32>,
        elapsed: std::time::Duration,
    ) -> gpui::Div {
        let share = share.unwrap_or((elapsed.as_millis() % 1000) as f32 / 1000.0);
        div()
            .flex_none()
            .w(px(width))
            .h(px(6.0))
            .rounded_sm()
            .bg(rgb(CONTROL))
            .child(
                div()
                    .h_full()
                    .rounded_sm()
                    .bg(rgb(SELECTED))
                    .w(relative(share.clamp(0.0, 1.0))),
            )
    }

    /// The line that folds what is beneath it: an arrow, then `title`.
    pub(super) fn fold(
        id: impl Into<gpui::ElementId>,
        title: impl Into<SharedString>,
        open: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex()
            .gap_1()
            .text_xs()
            .text_color(rgb(QUIET))
            .cursor_pointer()
            .child(if open { "▾" } else { "▸" })
            .child(title.into())
            .on_click(cx.listener(move |this, _, _, cx| {
                action(this);
                cx.stop_propagation();
                cx.notify();
            }))
    }

    /// A button that does something, such as Export or Open, marked by a
    /// bright edge. A choice has none, and a blue fill while in force.
    pub(super) fn action(button: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
        button
            .border_1()
            .border_color(rgb(ACTION_EDGE))
            .hover(|button| button.bg(rgb(ACTION_HOVER)))
    }

    /// A titled block that folds. `open` is whether it starts open.
    pub(super) fn section(
        &self,
        key: &'static str,
        title: impl Into<SharedString>,
        open: bool,
        cx: &mut Context<Self>,
        body: impl FnOnce(&Self, &mut Context<Self>) -> gpui::Div,
    ) -> gpui::Div {
        let open = open != self.toggled.contains(key);
        let id = ("section", key.as_ptr() as usize);
        let head = Self::fold(id, title, open, cx, move |this| {
            if !this.toggled.remove(key) {
                this.toggled.insert(key);
            }
        });
        let block = div().flex().flex_col().gap_1().child(head);
        if open {
            block.child(body(self, cx))
        } else {
            block
        }
    }
}
