//! The icons of the top bar and the tool strip: line drawings on a 20 by
//! 20 grid, one stroke weight, drawn for PSF Studio and built into the
//! program. GPUI draws each as a mask in the color of the text around it,
//! so the color in the drawings does not matter.

/// Wraps an icon's shapes in the SVG every icon shares.
macro_rules! icon {
    ($shapes:literal) => {
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" fill="none" stroke="black" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">"#,
            $shapes,
            "</svg>"
        )
    };
}

/// An arrow that turns back to the left.
pub(super) const UNDO: &str =
    icon!(r#"<path d="M7 4.5 3.5 8 7 11.5"/><path d="M3.5 8h8a4.25 4.25 0 0 1 0 8.5H8.5"/>"#);

/// An arrow that turns back to the right.
pub(super) const REDO: &str =
    icon!(r#"<path d="M13 4.5 16.5 8 13 11.5"/><path d="M16.5 8h-8a4.25 4.25 0 0 0 0 8.5h3"/>"#);

/// A screen with a play mark: the video mode.
pub(super) const VIDEO: &str = icon!(
    r#"<rect x="2.5" y="4.5" width="15" height="11" rx="1.5"/><path d="M8.5 7.6v4.8l4-2.4z"/>"#
);

/// One pane.
pub(super) const PANES_ONE: &str =
    icon!(r#"<rect x="2.5" y="4" width="15" height="12" rx="1.5"/>"#);

/// One pane, filled: the final picture.
pub(super) const PANES_FINAL: &str = icon!(
    r#"<rect x="2.5" y="4" width="15" height="12" rx="1.5" fill="black" fill-opacity="0.45"/>"#
);

/// Two panes, the right one filled: the final picture.
pub(super) const PANES_WITH_FINAL: &str = icon!(
    r#"<rect x="10" y="4" width="7.5" height="12" fill="black" fill-opacity="0.45" stroke="none"/><rect x="2.5" y="4" width="15" height="12" rx="1.5"/><path d="M10 4v12"/>"#
);

/// Three panes, the right one filled: the final picture.
pub(super) const PANES_BEFORE_AFTER: &str = icon!(
    r#"<rect x="12.5" y="4" width="5" height="12" fill="black" fill-opacity="0.45" stroke="none"/><rect x="2.5" y="4" width="15" height="12" rx="1.5"/><path d="M7.5 4v12M12.5 4v12"/>"#
);

/// One pane with a divider that reaches past it, and an arrow to each
/// side of the divider.
pub(super) const PANES_WIPE: &str = icon!(
    r#"<rect x="2.5" y="4" width="15" height="12" rx="1.5"/><path d="M10 2v16"/><path d="M7.5 8.5 6 10l1.5 1.5M12.5 8.5 14 10l-1.5 1.5"/>"#
);

/// Two sheets, one over the other: what a picture is made of.
pub(super) const PICTURE_SETUP: &str =
    icon!(r#"<path d="M10 3.5 3 7.5l7 4 7-4z"/><path d="M3 12.5l7 4 7-4"/>"#);

/// A level line with a filled bar that rises above it: what is brighter
/// than white.
pub(super) const HDR_RANGE: &str = icon!(
    r#"<path d="M2.5 9.5h15"/><path d="M4 16.5v-4h3.5v4"/><rect x="10" y="3.5" width="5" height="6" fill="black"/><path d="M10 16.5v-13h5v13"/>"#
);

/// A histogram whose last bar is filled and reaches the top.
pub(super) const CLIPPING: &str = icon!(
    r#"<path d="M3 16.5v-5h3.5v5M8.25 16.5V8h3.5v8.5"/><rect x="13.5" y="3.5" width="3.5" height="13" fill="black"/><path d="M12 3.5h6.5"/>"#
);

/// A triangle of colors with a smaller one filled inside it: a gamut
/// within the working space's.
pub(super) const GAMUT: &str = icon!(
    r#"<path d="M10 2.5 17.5 16.5h-15z"/><path d="M10 7.5l3.75 6.5h-7.5z" fill="black" fill-opacity="0.45"/>"#
);

/// A sheet with a filled triangle of colors on it: a file's colors.
pub(super) const PROOF: &str = icon!(
    r#"<path d="M4.5 2.5h7.5l3.5 3.5v11.5h-11z"/><path d="M12 2.5V6h3.5"/><path d="M10 8.5l3 5.5H7z" fill="black"/>"#
);

/// A magnifying glass.
pub(super) const LOUPE: &str =
    icon!(r#"<circle cx="8.5" cy="8.5" r="5"/><path d="M12.2 12.2 17 17"/>"#);

/// A signal's peak above the rough line of its noise.
pub(super) const SIGNAL_MAP: &str = icon!(
    r#"<path d="M2.5 14l1.5-1.5L5.5 14 7 12.5l3-9.5 3 9.5 1.5 1.5 1.5-1.5 1.5 1.5"/><path d="M2.5 17h15"/>"#
);

/// A magnifying glass over two lines of text.
pub(super) const LOUPE_NUMBERS: &str = icon!(
    r#"<circle cx="7.5" cy="7.5" r="4.5"/><path d="M10.8 10.8l3 3"/><path d="M14 4.5h3.5M14 8h3.5M3 16.5h8"/>"#
);

/// A question mark in a circle.
pub(super) const HELP: &str = icon!(
    r#"<circle cx="10" cy="10" r="7.5"/><path d="M7.9 8a2.2 2.2 0 1 1 3.3 1.9c-.8.5-1.2.9-1.2 1.8"/><path d="M10 14.3h0"/>"#
);

/// Three sliders, each with its knob at a different place: Settings.
pub(super) const SETTINGS: &str = icon!(
    r#"<path d="M3 5.5h7M14 5.5h3M3 10h2M9 10h8M3 14.5h8.5M15.5 14.5H17"/><circle cx="12" cy="5.5" r="2"/><circle cx="7" cy="10" r="2"/><circle cx="13.5" cy="14.5" r="2"/>"#
);

/// A hand: the tool that moves the view.
pub(super) const TOOL_PAN: &str = icon!(
    r#"<path d="M6.6 10.5V5.3a1.1 1.1 0 0 1 2.2 0v4.2M8.8 9.5V3.9a1.1 1.1 0 0 1 2.2 0v5.6M11 9.5V4.8a1.1 1.1 0 0 1 2.2 0V10M13.2 10V6.8a1.1 1.1 0 0 1 2.2 0v5.4c0 3.2-2.1 5.3-5 5.3-2.3 0-3.5-1-4.7-3l-2.1-3.2a1.1 1.1 0 0 1 1.9-1.1l1.1 1.800"/>"#
);

/// A paint brush: the tool that paints a mask.
pub(super) const TOOL_BRUSH: &str = icon!(
    r#"<path d="M17 3 9.8 10.2M11.6 12 17 3M9.8 10.2l1.8 1.8"/><path d="M9.3 10.9c-2.7-.3-3.9 1.3-4.2 3-.2 1-1 1.700-2.1 1.900 2.900 1.500 7.200 1 7.900-2.800"/>"#
);

/// An adhesive bandage: the tool that heals a blemish.
pub(super) const TOOL_HEAL: &str = icon!(
    r#"<g transform="rotate(-45 10 10)"><rect x="2.5" y="6.75" width="15" height="6.5" rx="3.25"/><path d="M7.5 6.75v6.5M12.5 6.75v6.5"/><path d="M10 10h0"/></g>"#
);

/// Two crossed corners: the tool that crops the picture.
pub(super) const TOOL_CROP: &str = icon!(r#"<path d="M6 2.5V14h11.5M2.5 6H14v11.5"/>"#);

/// A dashed ellipse with a dot in it: the tool that draws a region the
/// background extraction keeps out.
pub(super) const TOOL_PROTECT: &str = icon!(
    r#"<ellipse cx="10" cy="10" rx="7.25" ry="5.25" stroke-dasharray="2.6 2.4"/><path d="M10 10h0" stroke-width="2.6"/>"#
);

/// An ellipse with a pointer's tip inside it: the tool that highlights part
/// of the picture.
pub(super) const TOOL_HIGHLIGHT: &str = icon!(
    r#"<ellipse cx="10" cy="10" rx="7.25" ry="5.75"/><path d="M8.2 7.6l4.4 2.2-2 .6-.7 2z"/>"#
);

/// A square shaded by lines that thin out to one side: the tool that
/// draws a gradient of a mask.
pub(super) const TOOL_GRADIENT: &str = icon!(
    r#"<rect x="3.25" y="4.25" width="13.5" height="11.5" rx="1.5"/><path d="M6 4.5v11M8.5 4.5v11" stroke-width="1.6"/><path d="M11 4.5v11"/><path d="M13.5 4.5v11" stroke-width="0.6"/>"#
);

/// A cloud with a tick: the picture is saved to its server.
pub(super) const CLOUD_SAVED: &str = icon!(
    r#"<path d="M6 15.5h8.5a3.5 3.5 0 0 0 .6-6.95A5 5 0 0 0 5.4 9.6 3 3 0 0 0 6 15.5z"/><path d="M7.8 11.6l1.7 1.7 3-3.3"/>"#
);

/// A cloud with an arrow up: the picture is being saved to its server.
pub(super) const CLOUD_SAVING: &str = icon!(
    r#"<path d="M6 15.5h8.5a3.5 3.5 0 0 0 .6-6.95A5 5 0 0 0 5.4 9.6 3 3 0 0 0 6 15.5z"/><path d="M10 13.6V9.9M8.3 11.4 10 9.7l1.7 1.7"/>"#
);

/// A cloud with a line through it: the server copy is not up to date.
pub(super) const CLOUD_OFF: &str = icon!(
    r#"<path d="M6 15.5h8.5a3.5 3.5 0 0 0 .6-6.95A5 5 0 0 0 5.4 9.6 3 3 0 0 0 6 15.5z"/><path d="M4 4l12 13"/>"#
);

/// Three quarters of a ring: work under way.
pub(super) const ACTIVITY: &str = icon!(r#"<path d="M10 3.5a6.5 6.5 0 1 0 6.5 6.5"/>"#);

/// An eye: a row that is shown.
pub(super) const EYE: &str = icon!(
    r#"<path d="M2 10s3-5.5 8-5.5S18 10 18 10s-3 5.5-8 5.5S2 10 2 10z"/><circle cx="10" cy="10" r="2.4"/>"#
);

/// An eye with a line through it: a row that is hidden.
pub(super) const EYE_OFF: &str = icon!(
    r#"<path d="M2 10s3-5.5 8-5.5S18 10 18 10s-3 5.5-8 5.5S2 10 2 10z"/><circle cx="10" cy="10" r="2.4"/><path d="M3.5 3.5l13 13"/>"#
);

/// An eyedropper: a setting takes its value from the picture.
pub(super) const EYEDROPPER: &str = icon!(
    r#"<path d="M11 6.5 4.5 13 3.5 16.5l3.5-1L13.5 9"/><path d="M10 5.5l4.5 4.5"/><path d="M12.5 5 14.6 2.9a1.8 1.8 0 0 1 2.5 2.5L15 7.5"/>"#
);

/// A tone curve over its axes: the stretch a pane is drawn with.
pub(super) const STRETCH: &str =
    icon!(r#"<path d="M3.5 3v13.5H17"/><path d="M3.5 16.5c6.5 0 5-11.5 13-12.5"/>"#);

/// A folder: the start page, where pictures are opened.
pub(super) const OPEN: &str = icon!(
    r#"<path d="M2.5 15v-9.5a1 1 0 0 1 1-1h4l1.8 2h7.2a1 1 0 0 1 1 1V15a1 1 0 0 1-1 1h-13a1 1 0 0 1-1-1z"/>"#
);

/// Two servers, one over the other, each with its light: PSF Guard.
pub(super) const SERVER: &str = icon!(
    r#"<rect x="3" y="3.5" width="14" height="5.5" rx="1.2"/><rect x="3" y="11" width="14" height="5.5" rx="1.2"/><path d="M6 6.25h0M6 13.75h0"/>"#
);

/// A pane with the whole picture inside it.
pub(super) const ZOOM_FIT: &str = icon!(
    r#"<rect x="2.5" y="3.5" width="15" height="13" rx="1.5"/><rect x="5.5" y="7" width="9" height="6" fill="black" fill-opacity="0.45"/>"#
);

/// A pane the picture runs past on both sides.
pub(super) const ZOOM_FILL: &str = icon!(
    r#"<rect x="1" y="6" width="18" height="8" fill="black" fill-opacity="0.45" stroke="none"/><rect x="4.5" y="3.5" width="11" height="13" rx="1.5"/><path d="M1 6v8M19 6v8"/>"#
);

/// 1:1, one pixel of the picture on one of the screen.
pub(super) const ZOOM_ACTUAL: &str = icon!(
    r#"<path d="M3.5 7.5 5.5 6v8.5"/><path d="M10 8.5h0M10 12.5h0"/><path d="M13.5 7.5 15.5 6v8.5"/>"#
);

/// Two windows, one over the other.
pub(super) const SECOND_WINDOW: &str = icon!(
    r#"<rect x="2.5" y="3" width="11" height="8.5" rx="1.2"/><rect x="6.5" y="8.5" width="11" height="8.5" rx="1.2" fill="black" fill-opacity="0.45"/>"#
);

/// A list with an arrow at one of its rows: the row selected in the main
/// window. Only the second window, which macOS alone has, draws this and
/// the two after it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) const FOLLOW_SELECTION: &str =
    icon!(r#"<path d="M3 5h7M3 10h7M3 15h7"/><path d="M13.5 7.5 16.5 10l-3 2.5"/>"#);

/// A finished picture in its frame: hills and a sun.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) const FINAL_PICTURE: &str = icon!(
    r#"<rect x="2.5" y="4" width="15" height="12" rx="1.5"/><path d="M4.5 13.5 8 9.5l2.8 3 1.8-1.8 3 2.8"/><path d="M13.5 7.5h0"/>"#
);

/// A pin.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) const PIN: &str =
    icon!(r#"<path d="M7.5 3h5l-.8 5 2.8 3h-9l2.8-3z"/><path d="M10 11v6"/>"#);

/// A picture with an arrow turning over it to the left.
pub(super) const TURN_LEFT: &str = icon!(
    r#"<rect x="8.5" y="8.5" width="9" height="8" rx="1"/><path d="M11.5 4a6.5 6.5 0 0 0-6.5 6.5"/><path d="M2.5 8 5 10.5 7.5 8"/>"#
);

/// A picture with an arrow turning over it to the right.
pub(super) const TURN_RIGHT: &str = icon!(
    r#"<rect x="2.5" y="8.5" width="9" height="8" rx="1"/><path d="M8.5 4a6.5 6.5 0 0 1 6.5 6.5"/><path d="M12.5 8 15 10.5 17.5 8"/>"#
);

/// A sun with its rays: brighter than white.
pub(super) const HDR: &str = icon!(
    r#"<circle cx="10" cy="10" r="3.2"/><path d="M10 2.5v2M10 15.5v2M2.5 10h2M15.5 10h2M4.7 4.7l1.4 1.4M13.9 13.9l1.4 1.4M4.7 15.3l1.4-1.4M13.9 6.1l1.4-1.4"/>"#
);

/// An arrow up: moves the selected row up its list.
pub(super) const MOVE_UP: &str = icon!(r#"<path d="M10 16V4M5 9l5-5 5 5"/>"#);

/// An arrow down: moves the selected row down its list.
pub(super) const MOVE_DOWN: &str = icon!(r#"<path d="M10 4v12M5 11l5 5 5-5"/>"#);

/// A sheet over another: a copy.
pub(super) const DUPLICATE: &str = icon!(
    r#"<rect x="7" y="7" width="10" height="10" rx="1.5"/><path d="M4.5 13H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h8a1 1 0 0 1 1 1v.5"/>"#
);

/// A folder with a plus: puts a layer in a new group.
pub(super) const GROUP: &str =
    icon!(r#"<path d="M2.5 16V4.5h5l1.8 2h8.2V16z"/><path d="M10 9v4.5M7.75 11.25h4.5"/>"#);

/// A folder with a minus: takes a group's layers out of it.
pub(super) const UNGROUP: &str =
    icon!(r#"<path d="M2.5 16V4.5h5l1.8 2h8.2V16z"/><path d="M7.75 11.25h4.5"/>"#);

/// A trash can: removes the selected row.
pub(super) const TRASH: &str = icon!(
    r#"<path d="M3.5 5.5h13M7.5 5.5V3.3h5v2.2M5.2 5.5 6 16.7h8l.8-11.2M8.3 8.7v4.8M11.7 8.7v4.8"/>"#
);

#[cfg(test)]
mod tests {
    #[test]
    fn every_icon_is_one_svg_on_the_shared_grid() {
        for icon in [
            super::UNDO,
            super::REDO,
            super::PANES_ONE,
            super::PANES_FINAL,
            super::PANES_WITH_FINAL,
            super::PANES_BEFORE_AFTER,
            super::PANES_WIPE,
            super::CLIPPING,
            super::HDR_RANGE,
            super::PICTURE_SETUP,
            super::LOUPE,
            super::SIGNAL_MAP,
            super::LOUPE_NUMBERS,
            super::HELP,
            super::SETTINGS,
            super::TOOL_PAN,
            super::TOOL_BRUSH,
            super::TOOL_HEAL,
            super::TOOL_CROP,
            super::TOOL_PROTECT,
            super::TOOL_GRADIENT,
            super::TOOL_HIGHLIGHT,
            super::STRETCH,
            super::EYEDROPPER,
            super::EYE,
            super::CLOUD_SAVED,
            super::CLOUD_SAVING,
            super::CLOUD_OFF,
            super::ACTIVITY,
            super::EYE_OFF,
            super::OPEN,
            super::SERVER,
            super::ZOOM_FIT,
            super::ZOOM_FILL,
            super::ZOOM_ACTUAL,
            super::SECOND_WINDOW,
            super::TURN_LEFT,
            super::TURN_RIGHT,
            super::HDR,
            super::FOLLOW_SELECTION,
            super::FINAL_PICTURE,
            super::PIN,
            super::MOVE_UP,
            super::MOVE_DOWN,
            super::DUPLICATE,
            super::GROUP,
            super::UNGROUP,
            super::TRASH,
        ] {
            assert!(
                icon.starts_with("<svg ") && icon.ends_with("</svg>"),
                "{icon}"
            );
            assert!(icon.contains(r#"viewBox="0 0 20 20""#), "{icon}");
            assert_eq!(icon.matches("<svg").count(), 1, "{icon}");
            // Every tag is closed, so the drawing parses.
            assert_eq!(
                icon.matches('<').count(),
                icon.matches('>').count(),
                "{icon}"
            );
        }
    }
}
