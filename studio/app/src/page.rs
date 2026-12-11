//! The parts of a page: what covers the canvas or the whole window, such
//! as Settings, the start page, a stacking run and Picture setup.
//!
//! - A [`Page`] is a title, its buttons, and **cards**. A card is a
//!   [`Panel`]'s group with more room, so a page and the inspector look
//!   alike, and a block of controls is written the same way for both.
//! - A [`SettingRow`] is one row of a card: a label, its control, and what
//!   the choice in force does. Every control is as wide, so both its ends
//!   line up with the others'.
//! - A [`Table`] lines up the columns of a list, numbers to the right.
//! - A [`ListRow`] row is a file, a folder or another thing a person added,
//!   with what can be done with it at its end.

use super::panes::{CONTROL, PANE, QUIET, TEXT};
use super::top_bar::tip;
use super::widgets::{column, Panel};
use gpui::{div, prelude::*, px, rgb, AnyElement, ParentElement, SharedString, Stateful};

/// The width of the column of a page's labels.
const LABEL: f32 = 150.0;
/// The width of a [`SettingRow`]'s control.
const SETTING: f32 = 460.0;

/// The button at the end of a page's title or of a line of text.
type Button = Stateful<gpui::Div>;

/// A page over the canvas or the window. What is added to it goes into
/// the card begun last, or before the first card when none is begun.
pub(super) struct Page {
    id: &'static str,
    title: SharedString,
    end: Vec<AnyElement>,
    width: Option<f32>,
    cards: Panel,
}

impl Page {
    /// A page as wide as what it covers.
    pub(super) fn new(id: &'static str, title: impl Into<SharedString>) -> Self {
        Self {
            id,
            title: title.into(),
            end: Vec::new(),
            width: None,
            cards: Panel::of_cards(),
        }
    }

    /// Keeps the page's column `width` wide, in the middle.
    pub(super) fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// Adds to the end of the title's line, such as the button that leaves
    /// the page.
    pub(super) fn end(mut self, element: impl IntoElement) -> Self {
        self.end.push(element.into_any_element());
        self
    }

    /// Begins a card.
    pub(super) fn card(mut self, name: impl Into<SharedString>) -> Self {
        self.cards = self.cards.named(name);
        self
    }

    /// Puts `element` at the end of the line of the last card's name.
    pub(super) fn card_end(mut self, element: impl IntoElement) -> Self {
        self.cards = self.cards.end(element);
        self
    }

    /// Adds the cards of `other`.
    pub(super) fn with(mut self, other: Panel) -> Self {
        self.cards = self.cards.with(other);
        self
    }

    /// Adds the cards of each of `others`.
    pub(super) fn with_all(self, others: impl IntoIterator<Item = Panel>) -> Self {
        others.into_iter().fold(self, Self::with)
    }
}

impl ParentElement for Page {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.cards.extend(elements);
    }
}

impl IntoElement for Page {
    type Element = <Stateful<gpui::Div> as IntoElement>::Element;

    fn into_element(self) -> Self::Element {
        let page = div()
            .id(self.id)
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(PANE))
            // The mouse goes no further than the page.
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex()
            .justify_center()
            // The column keeps its own height, so a page taller than the
            // window scrolls; stretched to the window, it would not.
            .items_start();
        page.child(
            div()
                .map(|column| match self.width {
                    Some(width) => column.w(px(width)).max_w_full().py_6(),
                    None => column.w_full().py_4(),
                })
                .flex_none()
                .px_4()
                .flex()
                .flex_col()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xl()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(self.title),
                        )
                        .children(
                            self.end
                                .into_iter()
                                .map(|element| div().flex_none().child(element)),
                        ),
                )
                .child(self.cards),
        )
        .into_element()
    }
}

/// One row of a card: a label, its control, and notes beneath the control.
pub(super) struct SettingRow {
    label: SharedString,
    help: Option<(SharedString, SharedString)>,
    control: AnyElement,
    notes: Vec<SharedString>,
}

impl SettingRow {
    pub(super) fn new(label: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self {
            label: label.into(),
            help: None,
            control: control.into_any_element(),
            notes: Vec::new(),
        }
    }

    /// A row for a setting that is on or off, whose one button is no wider
    /// than it needs to be.
    pub(super) fn switch(label: impl Into<SharedString>, button: Button) -> Self {
        Self::new(
            label,
            div().flex().child(button.min_w(px(84.0)).text_center()),
        )
    }

    /// What the label shows while the pointer rests on it. `id` tells the
    /// label from the page's others.
    pub(super) fn help(
        mut self,
        id: impl Into<SharedString>,
        text: Option<impl Into<SharedString>>,
    ) -> Self {
        self.help = text.map(|text| (id.into(), text.into()));
        self
    }

    /// A line beneath the control, such as what the choice in force does.
    pub(super) fn note(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        if !text.is_empty() {
            self.notes.push(text);
        }
        self
    }
}

impl IntoElement for SettingRow {
    type Element = <gpui::Div as IntoElement>::Element;

    fn into_element(self) -> Self::Element {
        let label = div()
            .flex_none()
            .w(px(LABEL))
            .pt(px(5.0))
            .text_xs()
            .text_color(rgb(QUIET));
        let name = self.label.clone();
        let label = match self.help {
            Some((id, text)) => label
                .id(id)
                .tooltip(tip(name, text))
                .child(self.label)
                .into_any_element(),
            None => label.child(self.label).into_any_element(),
        };
        div()
            .flex()
            .items_start()
            .gap_2()
            .child(label)
            .child(
                column()
                    .w(px(SETTING))
                    .min_w_0()
                    .text_sm()
                    .child(self.control)
                    .children(self.notes.into_iter().map(super::Studio::note)),
            )
            .into_element()
    }
}

/// A column of a [`Table`].
pub(super) struct TableColumn {
    name: &'static str,
    /// `None` for what is left of the line.
    width: Option<f32>,
    number: bool,
}

impl TableColumn {
    pub(super) const fn text(name: &'static str, width: f32) -> Self {
        Self {
            name,
            width: Some(width),
            number: false,
        }
    }

    /// A column of numbers, which line up at their right.
    pub(super) const fn number(name: &'static str, width: f32) -> Self {
        Self {
            name,
            width: Some(width),
            number: true,
        }
    }

    /// A column that has what is left of the line.
    pub(super) const fn rest(name: &'static str) -> Self {
        Self {
            name,
            width: None,
            number: false,
        }
    }

    fn cell(&self, text: impl Into<SharedString>) -> gpui::Div {
        match self.width {
            Some(width) => div().flex_none().w(px(width)),
            None => div().flex_1().min_w_0(),
        }
        .when(self.number, |cell| cell.text_right())
        .child(text.into())
    }
}

/// How a row of a [`Table`] looks.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum RowLook {
    #[default]
    Plain,
    /// Out of use, or not yet its turn.
    Quiet,
    /// What is being worked on.
    Current,
}

/// A row of a [`Table`].
pub(super) struct TableRow {
    cells: Vec<SharedString>,
    look: RowLook,
    end: Option<AnyElement>,
    details: Vec<(SharedString, SharedString)>,
}

impl TableRow {
    pub(super) fn new(cells: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        Self {
            cells: cells.into_iter().map(Into::into).collect(),
            look: RowLook::Plain,
            end: None,
            details: Vec::new(),
        }
    }

    pub(super) fn look(mut self, look: RowLook) -> Self {
        self.look = look;
        self
    }

    /// A control at the row's right end.
    pub(super) fn end(mut self, control: impl IntoElement) -> Self {
        self.end = Some(control.into_any_element());
        self
    }

    /// A line beneath the row: what it is about, under the first column,
    /// then the rest.
    pub(super) fn detail(
        mut self,
        about: impl Into<SharedString>,
        text: impl Into<SharedString>,
    ) -> Self {
        self.details.push((about.into(), text.into()));
        self
    }
}

/// A list whose columns line up.
pub(super) struct Table {
    columns: Vec<TableColumn>,
    rows: Vec<TableRow>,
}

impl Table {
    pub(super) fn new(columns: impl IntoIterator<Item = TableColumn>) -> Self {
        Self {
            columns: columns.into_iter().collect(),
            rows: Vec::new(),
        }
    }

    pub(super) fn rows(mut self, rows: impl IntoIterator<Item = TableRow>) -> Self {
        self.rows.extend(rows);
        self
    }
}

impl IntoElement for Table {
    type Element = <gpui::Div as IntoElement>::Element;

    fn into_element(self) -> Self::Element {
        let columns = self.columns;
        let line = || div().flex().items_center().gap_5();
        // A row reaches past its words, so a marked row's ground does too.
        let ruled = || {
            div()
                .mx(px(-4.0))
                .px_1()
                .border_b_1()
                .border_color(rgb(CONTROL))
        };
        let rows = self.rows.into_iter().map(|row| {
            let cells = row
                .cells
                .into_iter()
                .zip(&columns)
                .map(|(text, column)| column.cell(text));
            // The first column's width, where a detail says what it is
            // about.
            let first = columns
                .first()
                .and_then(|column| column.width)
                .unwrap_or(LABEL);
            ruled()
                .py_1()
                .flex()
                .flex_col()
                .gap_1()
                .map(|line| match row.look {
                    RowLook::Plain => line,
                    RowLook::Quiet => line.text_color(rgb(QUIET)),
                    RowLook::Current => line
                        .bg(rgb(CONTROL))
                        .font_weight(gpui::FontWeight::SEMIBOLD),
                })
                .child(line().children(cells).children(row.end.map(|control| {
                    // The control keeps its own color in a quiet row.
                    div()
                        .flex_1()
                        .flex()
                        .justify_end()
                        .text_xs()
                        .text_color(rgb(TEXT))
                        .child(control)
                })))
                .children(row.details.into_iter().map(|(about, text)| {
                    line()
                        .items_start()
                        .text_xs()
                        .text_color(rgb(QUIET))
                        .child(div().flex_none().w(px(first)).child(about))
                        .child(div().flex_1().min_w_0().child(text))
                }))
        });
        div()
            .flex()
            .flex_col()
            .text_sm()
            .child(
                ruled()
                    .pb_1()
                    .text_xs()
                    .text_color(rgb(QUIET))
                    .child(line().children(columns.iter().map(|column| column.cell(column.name)))),
            )
            .children(rows)
            .into_element()
    }
}

/// A row for a file, a folder or another thing in a list: its name, what
/// is known about it, and what can be done with it at its end.
pub(super) struct ListRow {
    name: SharedString,
    strong: bool,
    notes: Vec<SharedString>,
    end: Vec<AnyElement>,
    under: Vec<AnyElement>,
}

impl ListRow {
    pub(super) fn new(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            strong: false,
            notes: Vec::new(),
            end: Vec::new(),
            under: Vec::new(),
        }
    }

    /// Sets the name apart from what is beneath it.
    pub(super) fn strong(mut self) -> Self {
        self.strong = true;
        self
    }

    pub(super) fn note(mut self, text: impl Into<SharedString>) -> Self {
        self.notes.push(text.into());
        self
    }

    pub(super) fn end(mut self, element: impl IntoElement) -> Self {
        self.end.push(element.into_any_element());
        self
    }
}

impl ParentElement for ListRow {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.under.extend(elements);
    }
}

impl IntoElement for ListRow {
    type Element = <gpui::Div as IntoElement>::Element;

    fn into_element(self) -> Self::Element {
        column()
            .py_1()
            .border_b_1()
            .border_color(rgb(CONTROL))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_sm()
                                    .when(self.strong, |name| {
                                        name.font_weight(gpui::FontWeight::SEMIBOLD)
                                    })
                                    .child(self.name),
                            )
                            .children(self.notes.into_iter().map(super::Studio::note)),
                    )
                    .children(
                        self.end
                            .into_iter()
                            // In line with the name.
                            .map(|element| {
                                div()
                                    .flex_none()
                                    .h(px(20.0))
                                    .flex()
                                    .items_center()
                                    .child(element)
                            }),
                    ),
            )
            .children(self.under)
            .into_element()
    }
}

/// A button that is not available: it keeps its place and does nothing.
pub(super) fn unavailable(button: Button) -> Button {
    button.cursor_default().opacity(0.45)
}
