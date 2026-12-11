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
const NARROW: f32 = 1300.0;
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
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(QUIET))
                    .child(self.what.clone()),
            )
    }
}

/// The key that goes with a letter in a shortcut, as a tooltip writes it:
/// `Command-` on a Mac and `Ctrl+` elsewhere.
pub(super) const COMMAND: &str = if cfg!(target_os = "macos") {
    "Command-"
} else {
    "Ctrl+"
};

/// A tooltip with a control's name and what it does.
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
        .child(
            icon(drawing, if disabled { QUIET } else { TEXT })
                .when(disabled, |icon| icon.opacity(0.45)),
        )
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
        Split::WithPicture => (
            split.name(),
            "Two panes. Left: the picture after the selected row. Right: the final picture. Press D.",
        ),
        Split::BeforeAndAfter => (
            split.name(),
            "Three panes. Left: the picture before the selected row. Middle: the picture after it. Right: the final picture. Press Y; press it again to go back.",
        ),
        Split::Wipe => (
            split.name(),
            "One pane with a divider to drag. Left: the picture before the selected row. Right: the picture after it. Press \\; press it again to go back.",
        ),
        Split::One => (
            split.name(),
            "One pane: the picture after the selected row. Press E.",
        ),
        Split::Final => (
            split.name(),
            "One pane: the final picture. It does not change with the selected row. Press P.",
        ),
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

    /// What the tool does, in a sentence or two.
    pub(super) fn what(self) -> &'static str {
        match self {
            Tool::Pan => "Drag to move the view. Every pane moves together.",
            Tool::Brush => {
                "Drag to paint the selected row's mask, which limits where the row applies. Size, Feather and Opacity are in the bar above the canvas; Blur is in the inspector."
            }
            Tool::Heal => {
                "Drag over a blemish to replace it with a copy of the picture nearby. Each stroke becomes a Heal step. Source and Copy are in the bar above the canvas."
            }
            Tool::Crop => {
                "Shows the whole picture with a frame over it. Drag a handle to resize the frame, inside it to move it, and outside it to rotate the picture. Studio crops the picture when you commit: press Return or click Commit crop. Escape cancels."
            }
            Tool::Gradient => {
                "Drag to add a gradient to the selected row's mask, which limits where the row applies. For a linear gradient, press where the row starts to apply and drag to where it applies in full. For a radial gradient, press at the centre and drag out to set its width and height. Shape and Gradient are in the bar above the canvas."
            }
            Tool::Highlight => {
                "Press at the centre of the part to point at and drag out to set its width and height. An assistant connected to Studio reads your highlights. A highlight changes nothing in the picture and is not saved. Press G."
            }
            Tool::Protect => {
                "Press at a region's centre and drag out to set its width and height. The selected Background extraction step leaves the region out when it measures the sky."
            }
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
            Tool::Brush if !self.can_mask() => Some(
                "Not available for the selected row, which has no mask to paint. Select a layer, a layer's adjustment, a Finish step or a shared mask.",
            ),
            Tool::Gradient if self.gradient_target().is_none() => Some(
                "Not available for the selected row, which cannot have a gradient. Select a layer, a layer's adjustment or a Finish step.",
            ),
            Tool::Protect if self.selected_background_step().is_none() => Some(
                "Not available until a Background extraction step is selected: the regions you draw are the ones that step leaves out when it measures the sky.",
            ),
            _ => None,
        }
    }

    /// An icon button that changes the document or the view, then redraws,
    /// as [`Self::act`] does for a button with a word.
    #[allow(clippy::too_many_arguments)]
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
            "Shows a sentence under each control that says what it does. Press ? or F1.",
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
            format!("Shows the catalogs and models Studio reads for color calibration, plate solving, the Seiza noise model and the Seiza sharpen model: where each is, and how to install one that is missing. A second click shows the picture again. {COMMAND}comma."),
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
                        "This picture was saved on the server after this computer opened it. Open the newer version to continue from it; PSF Studio discards the edits made here since. If you keep editing, the next save here is refused and Studio offers Save as a copy.",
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
                format!("Shows the start page: the pictures Studio keeps, a new picture from stack files, and a target from a PSF Guard server. A second click shows the picture again. {COMMAND}O."),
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
                format!("Shows the PSF Guard servers Studio is connected to, with their targets and the pictures saved on them. Shift-{COMMAND}O."),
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
        bar.push(separator().into_any_element());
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
                format!("Reverses the last edit ({undo_keys}). The History list in the tree shows every edit."),
                false,
                Self::undo as fn(&mut Self),
            ),
            (
                "redo",
                icons::REDO,
                "Redo",
                format!("Applies again the last edit you undid ({redo_keys})."),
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
            bar.push(if look == Look::Disabled {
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

        // The view: how the canvas is divided, and the view's own stretch.
        bar.push(separator().into_any_element());
        bar.push(
            mode_set()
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
                .into_any_element(),
        );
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
                    format!("Shows the whole picture in its pane. {COMMAND}0. Press Z to switch between this and the zoom you chose last."),
                    cx,
                    |this| this.zoom_fit(),
                ))
                .child(Self::icon_act(
                    "zoom-fill",
                    icons::ZOOM_FILL,
                    Look::Mode(fill),
                    "Fill",
                    format!("Fills the pane with the picture: its longer side runs past the pane's edges. Shift-{COMMAND}0. Press Z to switch between this and the zoom you chose last."),
                    cx,
                    |this| this.zoom_fill(),
                ))
                .child(Self::icon_act(
                    "zoom-100",
                    icons::ZOOM_ACTUAL,
                    Look::Mode(hundred),
                    "100%",
                    format!("Draws one pixel of the picture on one pixel of the screen. {COMMAND}1. {COMMAND}= zooms in and {COMMAND}minus zooms out."),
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
                    "Turns the picture a quarter turn counter-clockwise without cropping it. Exports show the turned picture. Undo turns it back. Click twice for 180°.",
                    cx,
                    |this| this.turn_picture(-1),
                ))
                .child(Self::icon_act(
                    "turn-right",
                    icons::TURN_RIGHT,
                    Look::Action,
                    "Turn 90° right",
                    "Turns the picture a quarter turn clockwise without cropping it. Exports show the turned picture. Undo turns it back. Click twice for 180°.",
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
                "Opens another window with the picture and nothing else, to put on a second display. A bar in that window chooses what it shows: the row selected here, the final picture, or what it shows now, pinned. A second click closes it. Press F11.",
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
                "Opens a panel under this button with the stretch the panes use to draw a row that is not stretched yet. It changes how such rows are shown and is not saved with the picture. Press S.",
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
                "Opens a panel under this button that shows the picture in the colors an export has, and chooses how colors an export or the screen cannot show are brought inside its range. Press Shift-S to turn Proof on or off.",
                cx,
                |this| this.toggle_proof_panel(),
            )
            .relative()
            .child(self.proof_anchor())
            .into_any_element(),
        );

        // HDR belongs to the whole picture, so its switch and headroom sit
        // in the bar, wherever the work is.
        bar.push(separator().into_any_element());
        bar.push(
            Self::icon_act(
                "toolbar-hdr",
                icons::HDR,
                Look::Toggle(self.document.headroom.is_some()),
                "HDR",
                "Makes the picture HDR: its brightest parts go above white on a display that can show them, by the number of stops beside this button. Off, the picture ends at white. Press H.",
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
        if let Some(warning) = self.hdr_warning() {
            bar.push(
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
                    .tooltip(tip("Shown in SDR", warning))
                    .into_any_element(),
            );
        }
        if let Some(headroom) = self.document.headroom {
            bar.push(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(Self::word_act(
                        "headroom-less",
                        "−",
                        "Less headroom",
                        "Lowers how far above white the picture reaches, by half a stop. Press comma.",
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
                        "Raises how far above white the picture reaches, by half a stop. Press period.",
                        cx,
                        |this| this.step_headroom(0.5),
                    ))
                    .into_any_element(),
            );
        }

        // Inspection: what shows over the picture to check it.
        bar.push(separator().into_any_element());
        bar.push(
            Self::icon_act(
                "show-clipping",
                icons::CLIPPING,
                Look::Toggle(self.canvas.read(|shared| shared.canvas.show_clipping)),
                "Clipping",
                "Draws the picture gray, with pixels clipped to white in red and pixels clipped to black in blue. Press J.",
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
            bar.push(
                Self::icon_act(
                    "show-hdr-range",
                    icons::HDR_RANGE,
                    Look::Toggle(self.canvas.read(|shared| shared.canvas.show_hdr_range)),
                    "In HDR range",
                    "Draws the picture gray, with pixels brighter than SDR white in color: amber just above white, through to magenta at the brightest value the headroom allows. Press Shift-J.",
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
        let screen = super::color_picker::space_name(self.screen_space());
        bar.push(
            Self::icon_act(
                "show-gamut",
                icons::GAMUT,
                Look::Toggle(
                    self.canvas
                        .read(|shared| shared.canvas.show_gamut.is_some()),
                ),
                "Gamut",
                format!("Green: out of {output}. Yellow: out of screen ({screen}). Shift-G."),
                cx,
                |this| this.toggle_gamut(),
            )
            .into_any_element(),
        );
        bar.push(
            Self::icon_act(
                "loupe",
                icons::LOUPE,
                Look::Toggle(self.loupe_on),
                "Loupe",
                "Shows the picture's own pixels around the pointer, enlarged, with the red, green and blue of the pixel under it. Press L.",
                cx,
                |this| this.set_loupe(!this.loupe_on),
            )
            .into_any_element(),
        );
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
                            match unavailable {
                                // Why it cannot be used comes first.
                                Some(why) => format!("{why} What it does: {}", tool.what()),
                                None => tool.what().to_string(),
                            },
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

    #[test]
    fn every_layout_and_tool_has_a_name_and_says_what_it_shows_or_does() {
        for split in Split::ALL {
            let (name, what) = layout_words(split);
            assert!(!name.is_empty() && what.ends_with('.'), "{name}: {what}");
            assert!(what.contains("selected row"), "{what}");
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
            assert!(tool.what().ends_with('.'));
            assert!(tool.icon().starts_with("<svg "));
        }
    }
}
