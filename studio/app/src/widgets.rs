//! Controls the panes share, laid out the same way everywhere.
//!
//! - A **field** is one row: a quiet label on the left, its control on the
//!   right.
//! - A **menu** shows the choice in force and opens to the others. It
//!   replaces a row of one button per choice.
//! - A **segmented control** is for two or three choices that are always
//!   in view.
//! - **Choices** are more than three, or have longer words: buttons of one
//!   width in columns, so those of every field line up.
//! - A **section** folds, so a pane shows the controls in use and the
//!   titles of the rest.
//! - **Help** is hidden until a person turns it on in the top bar. A label
//!   is a word or two; the sentence that explains it is help.

use super::panes::{BACKGROUND, CONTROL, QUIET, SELECTED, TEXT};
use super::Studio;
use gpui::{div, prelude::*, px, rgb, Context, SharedString};
use std::sync::atomic::{AtomicBool, Ordering};

/// The width of a field's label: two short words, such as Color space.
const LABEL: f32 = 72.0;

/// A main action's button under the pointer.
const MAIN_HOVER: u32 = 0xffffff;

/// Whether help text is shown.
static HELP: AtomicBool = AtomicBool::new(false);

/// One choice of a menu.
pub(super) struct Pick {
    label: SharedString,
    on: bool,
    element: gpui::Stateful<gpui::Div>,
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
    pub(super) fn reading(label: &'static str, value: String) -> gpui::Div {
        div()
            .flex()
            .gap_2()
            .text_xs()
            .child(
                div()
                    .flex_none()
                    .w(px(LABEL))
                    .text_color(rgb(QUIET))
                    .child(label),
            )
            .child(div().min_w_0().flex_1().child(value))
    }

    /// The frame of two or three choices that are always in view.
    pub(super) fn segmented() -> gpui::Div {
        div().flex().gap_px().rounded_sm().overflow_hidden()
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

    /// The button for what a block's controls lead to, such as Export. It is
    /// light, since blue marks a choice in force.
    pub(super) fn main_action(
        label: impl Into<SharedString>,
        id: impl Into<gpui::ElementId>,
    ) -> gpui::Stateful<gpui::Div> {
        Self::button(label, id, false)
            .bg(rgb(TEXT))
            .text_color(rgb(BACKGROUND))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .hover(|button| button.bg(rgb(MAIN_HOVER)))
    }

    /// A button as wide as the block it is in.
    pub(super) fn wide(button: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
        button.w_full().text_center().whitespace_nowrap()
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
        let head = div()
            .id(("section", key.as_ptr() as usize))
            .flex()
            .gap_1()
            .pt_2()
            .text_xs()
            .text_color(rgb(QUIET))
            .cursor_pointer()
            .child(if open { "▾" } else { "▸" })
            .child(title.into())
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.toggled.remove(key) {
                    this.toggled.insert(key);
                }
                cx.stop_propagation();
                cx.notify();
            }));
        let block = div().flex().flex_col().gap_1().child(head);
        if open {
            block.child(body(self, cx))
        } else {
            block
        }
    }
}
