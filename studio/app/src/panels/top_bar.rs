//! The top bar's controls and the tool strip beside the canvas.
//!
//! The bar's controls sit in groups, left to right: the picture (its name,
//! **Open** and **PSF Guard**), history (Undo and Redo), the view (how the
//! canvas is divided, and View stretch), the picture's own switch (HDR and
//! its stops), and inspection (Clipping and the Loupe). What follows them,
//! the run's progress, **Run tools** and Help, is laid out in `panes.rs`.
//!
//! A control's look says what kind it is:
//!
//! - **A mode** is one of a joined set on a dark ground, of which exactly
//!   one is lit: the pane layouts, and the tools.
//! - **A toggle** is a button of its own that is lit while it is on: View
//!   stretch, HDR, Clipping, the Loupe, Help, and the two panels' buttons.
//! - **An action** is a button with no ground until the pointer is over
//!   it: Undo, Redo, and the stops of the headroom.
//!
//! A control a person learns once is an icon, with a tooltip that names it
//! and says what it does. A control whose icon would not be understood
//! keeps its word.
//!
//! The tools are a strip down the canvas's left edge, as layer editors
//! have them: a tool acts on the canvas, so it is chosen beside it. The
//! settings of the tool in hand are in the bar above the canvas
//! (`tool_options.rs`), and the inspector is left for the selected row.

use super::panes::{brand_mark, BACKGROUND, CONTROL, PANE, QUIET, SELECTED, TEXT};
use super::{icons, Studio, Tool};
use crate::studio_model::Split;
use gpui::{
    div, img, prelude::*, px, rgb, svg, AnyElement, AnyView, App, Context, Role, SharedString,
    Window,
};

/// The side of an icon button, and of the icon in it.
const BUTTON: f32 = 28.0;
const ICON: f32 = 18.0;
/// The window width, in points, below which the bar leaves out the
/// program's name.
const NARROW: f32 = 1440.0;
/// The width of the tool strip.
pub(super) const STRIP: f32 = 40.0;

/// What a tooltip shows: a control's name, and what it does.
struct Tip {
    name: SharedString,
    what: SharedString,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(280.0))
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(CONTROL))
            .border_1()
            .border_color(rgb(BACKGROUND))
            .shadow_md()
            .text_color(rgb(TEXT))
            .text_sm()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(self.name.clone()),
            )
            .when(!self.what.is_empty(), |tip| {
                tip.child(
                    div()
                        .text_xs()
                        .text_color(rgb(QUIET))
                        .child(self.what.clone()),
                )
            })
    }
}

/// The key that goes with a letter in a shortcut, as a tooltip writes it:
/// `Command-` on a Mac and `Ctrl+` elsewhere.
pub(super) const COMMAND: &str = if cfg!(target_os = "macos") {
    "Command-"
} else {
    "Ctrl+"
};

/// A tooltip with a control's name and what it does, in a few words: one
/// phrase with no full stop, and the shortcut in parentheses. Longer
/// explanations belong in the guide, `studio/README.md`.
pub(super) fn tip(
    name: impl Into<SharedString>,
    what: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let (name, what) = (name.into(), what.into());
    move |_, cx| {
        let (name, what) = (name.clone(), what.clone());
        cx.new(|_| Tip { name, what }).into()
    }
}

/// How a control looks, which says what kind it is.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Look {
    /// Does something once.
    Action,
    /// Is on or off.
    Toggle(bool),
    /// One of a set, of which one is on.
    Mode(bool),
    /// Cannot be used now; its tooltip says why.
    Disabled,
}

impl Look {
    /// The ground behind the control, if it has one.
    fn ground(self) -> Option<u32> {
        match self {
            Look::Toggle(true) | Look::Mode(true) => Some(SELECTED),
            Look::Toggle(false) => Some(CONTROL),
            Look::Action | Look::Mode(false) | Look::Disabled => None,
        }
    }
}

/// An icon as GPUI draws it, in `color`.
pub(super) fn icon(drawing: &'static str, color: u32) -> gpui::Svg {
    svg()
        .data(drawing.as_bytes())
        .size(px(ICON))
        .flex_none()
        .text_color(rgb(color))
}

/// An icon button with a tooltip. A person who uses a screen reader hears
/// `name`.
pub(super) fn icon_button(
    id: impl Into<gpui::ElementId>,
    drawing: &'static str,
    look: Look,
    name: impl Into<SharedString>,
    what: impl Into<SharedString>,
) -> gpui::Stateful<gpui::Div> {
    let disabled = look == Look::Disabled;
    let color = if disabled { QUIET } else { TEXT };
    icon_button_of(id, icon(drawing, color), look, name, what)
}

/// An icon button whose icon is drawn in `color`.
pub(super) fn tinted_icon_button(
    id: impl Into<gpui::ElementId>,
    drawing: &'static str,
    color: u32,
    name: impl Into<SharedString>,
    what: impl Into<SharedString>,
) -> gpui::Stateful<gpui::Div> {
    icon_button_of(id, icon(drawing, color), Look::Action, name, what)
}

fn icon_button_of(
    id: impl Into<gpui::ElementId>,
    icon: gpui::Svg,
    look: Look,
    name: impl Into<SharedString>,
    what: impl Into<SharedString>,
) -> gpui::Stateful<gpui::Div> {
    let name = name.into();
    let disabled = look == Look::Disabled;
    div()
        .id(id)
        .flex_none()
        .w(px(BUTTON))
        .h(px(BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .role(Role::Button)
        .aria_label(name.clone())
        .when_some(look.ground(), |button, ground| button.bg(rgb(ground)))
        .when(!disabled, |button| {
            button
                .cursor_pointer()
                .when(look.ground() != Some(SELECTED), |button| {
                    button.hover(|button| button.bg(rgb(CONTROL)))
                })
        })
        .child(icon.when(disabled, |icon| icon.opacity(0.45)))
        .tooltip(tip(name, what))
}

/// The ground a set of modes sits on.
fn mode_set() -> gpui::Div {
    div()
        .flex_none()
        .flex()
        .gap_px()
        .p(px(2.0))
        .rounded_md()
        .bg(rgb(BACKGROUND))
}

/// Keep the divider and related controls together across line breaks.
fn bar_group(controls: Vec<AnyElement>) -> AnyElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_2()
        .child(separator())
        .children(controls)
        .into_any_element()
}

/// A line between two groups of the bar.
fn separator() -> gpui::Div {
    div()
        .flex_none()
        .mx_1()
        .w(px(1.0))
        .h(px(20.0))
        .bg(rgb(CONTROL))
}

/// The name of a pane layout and what its panes show, for its tooltip.
pub(super) fn layout_words(split: Split) -> (&'static str, &'static str) {
    match split {
        Split::WithPicture => (split.name(), "Two panes (D)"),
        Split::BeforeAndAfter => (split.name(), "Three panes (Y)"),
        Split::Wipe => (split.name(), "Drag the divider (\\)"),
        Split::One => (split.name(), "One pane (E)"),
        Split::Final => (split.name(), "One pane (P)"),
    }
}

/// A pane layout's icon.
fn layout_icon(split: Split) -> &'static str {
    match split {
        Split::WithPicture => icons::PANES_WITH_FINAL,
        Split::BeforeAndAfter => icons::PANES_BEFORE_AFTER,
        Split::Wipe => icons::PANES_WIPE,
        Split::One => icons::PANES_ONE,
        Split::Final => icons::PANES_FINAL,
    }
}

/// Every tool, in the strip's order.
const TOOLS: [Tool; 7] = [
    Tool::Pan,
    Tool::Brush,
    Tool::Gradient,
    Tool::Heal,
    Tool::Crop,
    Tool::Protect,
    Tool::Highlight,
];

impl Tool {
    /// The tool's name, as the strip's tooltip and the inspector give it.
    pub(super) fn name(self) -> &'static str {
        match self {
            Tool::Pan => "Pan",
            Tool::Brush => "Mask brush",
            Tool::Heal => "Heal",
            Tool::Crop => "Crop",
            Tool::Protect => "Protect",
            Tool::Gradient => "Mask gradient",
            Tool::Highlight => "Highlight",
        }
    }

    pub(super) fn icon(self) -> &'static str {
        match self {
            Tool::Pan => icons::TOOL_PAN,
            Tool::Brush => icons::TOOL_BRUSH,
            Tool::Heal => icons::TOOL_HEAL,
            Tool::Crop => icons::TOOL_CROP,
            Tool::Protect => icons::TOOL_PROTECT,
            Tool::Gradient => icons::TOOL_GRADIENT,
            Tool::Highlight => icons::TOOL_HIGHLIGHT,
        }
    }

    /// What the tool does, in a few words.
    pub(super) fn what(self) -> &'static str {
        match self {
            Tool::Pan => "Drag to move the view",
            Tool::Brush => "Paint the selected row's mask",
            Tool::Heal => "Paint over blemishes",
            Tool::Crop => "Crop and rotate the picture",
            Tool::Gradient => "Drag a gradient onto the selected row's mask",
            Tool::Highlight => "Point an assistant at an area (G)",
            Tool::Protect => "Drag out regions the sky measurement skips",
        }
    }
}

impl Studio {
    /// Takes `tool` in hand.
    pub(super) fn pick_tool(&mut self, tool: Tool) {
        self.tool = tool;
        // A person who picks the mask brush wants to see the mask.
        if matches!(tool, Tool::Brush | Tool::Gradient) {
            self.mask_shown = true;
        }
    }

    /// Why `tool` cannot be taken in hand now, if it cannot.
    pub(super) fn tool_unavailable(&self, tool: Tool) -> Option<&'static str> {
        match tool {
            Tool::Brush if !self.can_mask() => {
                Some("Select a layer, adjustment, Finish step or mask first")
            }
            Tool::Gradient if self.gradient_target().is_none() => {
                Some("Select a layer, adjustment or Finish step first")
            }
            Tool::Protect if self.selected_background_step().is_none() => {
                Some("Select a Background extraction step first")
            }
            _ => None,
        }
    }

    /// An icon button that changes the document or the view, then redraws,
    /// as [`Self::act`] does for a button with a word.
    fn icon_act(
        id: impl Into<gpui::ElementId>,
        drawing: &'static str,
        look: Look,
        name: impl Into<SharedString>,
        what: impl Into<SharedString>,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let button = icon_button(id, drawing, look, name, what);
        if look == Look::Disabled {
            return button;
        }
        button.on_click(cx.listener(move |this, _, _, cx| {
            this.open_menu = None;
            action(this);
            this.refresh_canvas();
            cx.stop_propagation();
            cx.notify();
        }))
    }

    /// An action whose sign is a character, such as the plus and minus of
    /// the headroom: it looks as an icon action does.
    fn word_act(
        id: impl Into<gpui::ElementId>,
        sign: &'static str,
        name: &'static str,
        what: &'static str,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex_none()
            .w(px(BUTTON - 6.0))
            .h(px(BUTTON - 6.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(name)
            .hover(|button| button.bg(rgb(CONTROL)))
            .child(sign)
            .tooltip(tip(name, what))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_menu = None;
                action(this);
                this.refresh_canvas();
                cx.stop_propagation();
                cx.notify();
            }))
    }

    /// The Help toggle at the bar's right end.
    pub(super) fn help_button(cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        Self::icon_act(
            "help",
            icons::HELP,
            Look::Toggle(Self::help_shown()),
            "Help",
            "Explain each control (? or F1)",
            cx,
            |_| Self::toggle_help(),
        )
    }

    /// The Settings toggle at the bar's right end, before Help.
    pub(super) fn settings_button(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let shown = self.settings_shown();
        Self::icon_act(
            "settings",
            icons::SETTINGS,
            Look::Toggle(shown),
            "Settings",
            format!("Catalogs, models and preferences ({COMMAND}comma)"),
            cx,
            move |this| this.show_settings(!shown),
        )
    }

    /// The bar's groups, left to right, up to the run's progress.
    pub(super) fn bar_controls(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let has_picture = self.has_picture();
        // In a narrow window the program's name gives its room to the
        // run's progress, at the bar's other end.
        let narrow = has_picture && window.viewport_size().width < px(NARROW);
        let mut bar: Vec<AnyElement> = Vec::new();
        bar.push(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .pr_1()
                .child(img(brand_mark()).size(px(22.0)))
                .when(!narrow, |brand| {
                    brand.child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .child("PSF Studio"),
                    )
                })
                .into_any_element(),
        );
        bar.push(separator().into_any_element());

        // The picture: its name, and where pictures come from.
        if has_picture {
            bar.push(self.name_field(window, cx));
        }
        // The save mark and the activity mark each keep one place, so the
        // controls after them stay where they are.
        if has_picture {
            bar.extend(self.save_mark(cx));
            bar.push(self.activity_mark());
        }
        if self.server_save.conflict() {
            bar.push(
                Self::act("Save as a copy", "server-copy", false, cx, |this| {
                    this.save_as_copy()
                })
                .into_any_element(),
            );
            bar.push(
                Self::act(
                    "Open the newer version",
                    "server-newer",
                    false,
                    cx,
                    |this| this.open_newer_version(),
                )
                .into_any_element(),
            );
        }
        // The server has a newer revision of this picture, saved in PSF
        // Guard or on another computer: said before the person edits
        // further, with the way to it. The open picture stays until then.
        if let Some(line) = self.newer_revision_line() {
            bar.push(
                div()
                    .id("server-newer-line")
                    .flex_none()
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(rgb(super::panes::WARNING))
                    .text_xs()
                    .child(line)
                    .tooltip(tip(
                        "A newer version is on the server",
                        "Opening it discards the edits made here",
                    ))
                    .into_any_element(),
            );
            bar.push(
                Self::act(
                    "Open the newer version",
                    "server-newer-open",
                    false,
                    cx,
                    |this| this.open_newer_version(),
                )
                .into_any_element(),
            );
        }
        bar.push(
            // Settings covers the start page, so Open is lit only while the
            // start page is the one in front.
            icon_button(
                "open-files",
                icons::OPEN,
                Look::Toggle(self.start_shown() && !self.settings_shown()),
                "Open",
                format!("Pictures, files and server targets ({COMMAND}O)"),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                // From Settings, Open goes to the start page.
                let shown = this.start_shown() && !this.settings_shown();
                this.show_start(!shown);
                cx.notify();
            }))
            .into_any_element(),
        );
        bar.push(
            icon_button(
                "open-server",
                icons::SERVER,
                Look::Toggle(self.servers.open),
                "PSF Guard",
                format!("Server targets and pictures (Shift-{COMMAND}O)"),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_server_panel(window, cx);
                cx.notify();
            }))
            .into_any_element(),
        );
        // Undo, the view and the picture's own switches are for a picture:
        // with none open, the start page is all there is.
        if !has_picture {
            return bar;
        }

        // History.
        let mut history = Vec::new();
        let (undo_keys, redo_keys) = if cfg!(target_os = "macos") {
            ("Command-Z", "Shift-Command-Z")
        } else {
            ("Ctrl+Z", "Ctrl+Y")
        };
        for (id, drawing, name, what, redo, action) in [
            (
                "undo",
                icons::UNDO,
                "Undo",
                format!("Reverse the last edit ({undo_keys})"),
                false,
                Self::undo as fn(&mut Self),
            ),
            (
                "redo",
                icons::REDO,
                "Redo",
                format!("Restore the undone edit ({redo_keys})"),
                true,
                Self::redo as fn(&mut Self),
            ),
        ] {
            let look = if self.history_can(redo) {
                Look::Action
            } else {
                Look::Disabled
            };
            let button = icon_button(id, drawing, look, name, what);
            history.push(if look == Look::Disabled {
                button.into_any_element()
            } else {
                button
                    .on_click(cx.listener(move |this, _, _, cx| {
                        action(this);
                        cx.notify();
                    }))
                    .into_any_element()
            });
        }
        bar.push(bar_group(history));

        // The view: how the canvas is divided, and the view's own stretch.
        bar.push(bar_group(vec![mode_set()
            .children(Split::ALL.into_iter().enumerate().map(|(index, split)| {
                let (name, what) = layout_words(split);
                Self::icon_act(
                    ("split", index),
                    layout_icon(split),
                    Look::Mode(self.split == split),
                    name,
                    what,
                    cx,
                    move |this| this.set_split(split),
                )
            }))
            .into_any_element()]));
        // The zoom, as Lightroom's Navigator has it.
        let [fit, fill, hundred] = self.zoom_in_force();
        bar.push(
            Self::segmented()
                .flex_none()
                .child(Self::icon_act(
                    "zoom-fit",
                    icons::ZOOM_FIT,
                    Look::Mode(fit),
                    "Fit",
                    format!("Show the whole picture ({COMMAND}0)"),
                    cx,
                    |this| this.zoom_fit(),
                ))
                .child(Self::icon_act(
                    "zoom-fill",
                    icons::ZOOM_FILL,
                    Look::Mode(fill),
                    "Fill",
                    format!("Fill the pane (Shift-{COMMAND}0)"),
                    cx,
                    |this| this.zoom_fill(),
                ))
                .child(Self::icon_act(
                    "zoom-100",
                    icons::ZOOM_ACTUAL,
                    Look::Mode(hundred),
                    "100%",
                    format!("One picture pixel per screen pixel ({COMMAND}1)"),
                    cx,
                    |this| this.zoom_to(1.0),
                ))
                .into_any_element(),
        );
        // The picture turned by quarter turns: an edit of the document,
        // beside the zoom because a picture that opened on its side is
        // put right while looking at it.
        bar.push(
            Self::segmented()
                .flex_none()
                .child(Self::icon_act(
                    "turn-left",
                    icons::TURN_LEFT,
                    Look::Action,
                    "Turn 90° left",
                    "Rotate counter-clockwise",
                    cx,
                    |this| this.turn_picture(-1),
                ))
                .child(Self::icon_act(
                    "turn-right",
                    icons::TURN_RIGHT,
                    Look::Action,
                    "Turn 90° right",
                    "Rotate clockwise",
                    cx,
                    |this| this.turn_picture(1),
                ))
                .into_any_element(),
        );
        // A second canvas of the picture, for a second display.
        bar.push(
            icon_button(
                "second-window",
                icons::SECOND_WINDOW,
                Look::Toggle(self.second.open()),
                "Second window",
                "The picture on a second display (F11)",
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if this.second.open() {
                    this.close_second_window(cx);
                } else {
                    this.open_second_window(cx);
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .into_any_element(),
        );
        bar.push(
            Self::icon_act(
                "view-stretch",
                icons::STRETCH,
                Look::Toggle(self.view_stretch_open),
                "View stretch",
                "Stretch for viewing only (S)",
                cx,
                |this| this.toggle_view_stretch(),
            )
            .relative()
            .child(self.view_stretch_anchor())
            .into_any_element(),
        );
        // The colors the canvas shows: an export's, and the screen's.
        bar.push(
            Self::icon_act(
                "proof",
                icons::PROOF,
                Look::Toggle(self.proof || self.proof_open),
                "Proof",
                "Show an export's colors (Shift-S)",
                cx,
                |this| this.toggle_proof_panel(),
            )
            .relative()
            .child(self.proof_anchor())
            .into_any_element(),
        );

        // HDR belongs to the whole picture, so its switch and headroom sit
        // in the bar, wherever the work is.
        let mut hdr = Vec::new();
        hdr.push(
            Self::icon_act(
                "toolbar-hdr",
                icons::HDR,
                Look::Toggle(self.document.headroom.is_some()),
                "HDR",
                "Show highlights above white (H)",
                cx,
                |this| {
                    let on = this.document.headroom.is_none();
                    this.set_hdr(on);
                },
            )
            .into_any_element(),
        );
        // An HDR picture on a canvas that cannot show it brighter than
        // white: say so beside the switch.
        if let Some(why) = self.hdr_not_shown() {
            hdr.push(
                div()
                    .id("hdr-not-shown")
                    .flex_none()
                    .px_2()
                    .py(px(2.0))
                    .rounded_sm()
                    .bg(rgb(super::panes::WARNING))
                    .text_xs()
                    .whitespace_nowrap()
                    .child("Shown in SDR")
                    .tooltip(tip("Shown in SDR", why.trim_end_matches('.')))
                    .into_any_element(),
            );
        }
        if let Some(headroom) = self.document.headroom {
            hdr.push(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(Self::word_act(
                        "headroom-less",
                        "−",
                        "Less headroom",
                        "Half a stop less (comma)",
                        cx,
                        |this| this.step_headroom(-0.5),
                    ))
                    .child(
                        div()
                            .whitespace_nowrap()
                            .child(Self::note(format!("{headroom:.1} stops"))),
                    )
                    .child(Self::word_act(
                        "headroom-more",
                        "+",
                        "More headroom",
                        "Half a stop more (period)",
                        cx,
                        |this| this.step_headroom(0.5),
                    ))
                    .into_any_element(),
            );
        }
        bar.push(bar_group(hdr));

        // Inspection: what shows over the picture to check it.
        let mut inspection = Vec::new();
        inspection.push(
            Self::icon_act(
                "show-clipping",
                icons::CLIPPING,
                Look::Toggle(self.canvas.read(|shared| shared.canvas.show_clipping)),
                "Clipping",
                "Clipped white in red, black in blue (J)",
                cx,
                |this| {
                    this.canvas.edit(|canvas| {
                        canvas.show_clipping = !canvas.show_clipping;
                        canvas.show_hdr_range = false;
                        canvas.show_gamut = None;
                    })
                },
            )
            .into_any_element(),
        );
        // What of an HDR picture is brighter than white, beside Clipping.
        if self.document.headroom.is_some() {
            inspection.push(
                Self::icon_act(
                    "show-hdr-range",
                    icons::HDR_RANGE,
                    Look::Toggle(self.canvas.read(|shared| shared.canvas.show_hdr_range)),
                    "In HDR range",
                    "Color what is above SDR white (Shift-J)",
                    cx,
                    |this| {
                        this.canvas.edit(|canvas| {
                            canvas.show_hdr_range = !canvas.show_hdr_range;
                            canvas.show_clipping = false;
                            canvas.show_gamut = None;
                        })
                    },
                )
                .into_any_element(),
            );
        }
        // What the picture's color space or the screen lacks.
        let output = super::color_picker::space_name(self.document.output_space());
        inspection.push(
            Self::icon_act(
                "show-gamut",
                icons::GAMUT,
                Look::Toggle(
                    self.canvas
                        .read(|shared| shared.canvas.show_gamut.is_some()),
                ),
                "Gamut",
                format!("Green outside {output}, yellow outside the screen (Shift-G)"),
                cx,
                |this| this.toggle_gamut(),
            )
            .into_any_element(),
        );
        inspection.push(
            Self::icon_act(
                "signal-map",
                icons::SIGNAL_MAP,
                Look::Toggle(self.signal.on),
                "Signal to noise",
                "Color the picture by signal to noise (Shift-N)",
                cx,
                |this| this.show_signal_map(!this.signal.on),
            )
            .into_any_element(),
        );
        inspection.push(
            Self::icon_act(
                "loupe",
                icons::LOUPE,
                Look::Toggle(self.loupe_on),
                "Loupe",
                "Enlarge the pixels under the pointer (L)",
                cx,
                |this| this.set_loupe(!this.loupe_on),
            )
            .into_any_element(),
        );
        // The stacks' numbers, beside the loupe that shows them.
        if self.loupe_on {
            inspection.push(
                Self::icon_act(
                    "loupe-numbers",
                    icons::LOUPE_NUMBERS,
                    Look::Toggle(self.loupe_numbers),
                    "Loupe numbers",
                    "Show each stack's signal to noise (Shift-L)",
                    cx,
                    |this| this.show_loupe_numbers(!this.loupe_numbers),
                )
                .into_any_element(),
            );
        }
        bar.push(bar_group(inspection));

        // The video mode covers the canvas and the panels beside it.
        if has_picture {
            let open = self.video.open;
            bar.push(bar_group(vec![Self::icon_act(
                "video-mode",
                icons::VIDEO,
                Look::Toggle(open),
                "Video",
                "Make a fly-through video",
                cx,
                move |this| {
                    if open {
                        this.close_video();
                    } else {
                        this.open_video();
                    }
                },
            )
            .into_any_element()]));
        }
        bar
    }

    /// The tools, down the canvas's left edge: one is in hand at a time. A
    /// tool that cannot be used now is dimmed, and its tooltip says why.
    pub(super) fn tool_strip(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex_none()
            .w(px(STRIP))
            .h_full()
            .pt_2()
            .flex()
            .flex_col()
            .items_center()
            .bg(rgb(PANE))
            .child(
                mode_set()
                    .flex_col()
                    .children(TOOLS.into_iter().enumerate().map(|(index, tool)| {
                        let unavailable = self.tool_unavailable(tool);
                        let look = match unavailable {
                            Some(_) => Look::Disabled,
                            None => Look::Mode(self.tool == tool),
                        };
                        Self::icon_act(
                            ("tool", index),
                            tool.icon(),
                            look,
                            tool.name(),
                            unavailable.unwrap_or(tool.what()),
                            cx,
                            move |this| this.pick_tool(tool),
                        )
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_control_s_ground_says_what_kind_it_is() {
        // Lit while on, whatever the kind.
        assert_eq!(Look::Toggle(true).ground(), Some(SELECTED));
        assert_eq!(Look::Mode(true).ground(), Some(SELECTED));
        // A toggle that is off still has a ground of its own; a mode that
        // is off shows the ground its set shares; an action has none.
        assert_eq!(Look::Toggle(false).ground(), Some(CONTROL));
        assert_eq!(Look::Mode(false).ground(), None);
        assert_eq!(Look::Action.ground(), None);
        assert_eq!(Look::Disabled.ground(), None);
    }

    /// Whether a description is one short phrase.
    fn a_few_words(what: &str) -> bool {
        !what.is_empty() && !what.contains('.') && what.split_whitespace().count() <= 10
    }

    #[test]
    fn every_layout_and_tool_has_a_name_and_says_what_it_shows_or_does() {
        for split in Split::ALL {
            let (name, what) = layout_words(split);
            assert!(!name.is_empty(), "{what}");
            assert!(a_few_words(what), "{name}: {what}");
            assert!(layout_icon(split).starts_with("<svg "));
        }
        let names: Vec<&str> = TOOLS.iter().map(|tool| tool.name()).collect();
        assert_eq!(
            names,
            [
                "Pan",
                "Mask brush",
                "Mask gradient",
                "Heal",
                "Crop",
                "Protect",
                "Highlight"
            ]
        );
        for tool in TOOLS {
            assert!(a_few_words(tool.what()), "{}", tool.what());
            assert!(tool.icon().starts_with("<svg "));
        }
    }
}
