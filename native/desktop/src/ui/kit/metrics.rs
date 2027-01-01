//! Bind editor command semantics to the public presentation options.
use super::{ButtonSpec, R};
use macstyle_ui_native::inset;
pub(super) fn spec(id: &str, s: &str) -> ButtonSpec {
    let choice = id.starts_with("option:") || id.starts_with("preset:default:");

    let segment = choice
        || matches!(id, "history_list" | "history_grid")
        || ["out_set:", "motion_page:", "speech_set:language:", "tool:"]
            .iter()
            .any(|prefix| id.starts_with(prefix));

    let chrome = matches!(id, "min" | "max" | "close");

    let symbol_size = if chrome {
        11.
    } else if matches!(
        id,
        "prev"
            | "next"
            | "in"
            | "out"
            | "fit"
            | "add"
            | "suggest"
            | "panel:speech"
            | "split"
            | "snap"
            | "delete"
            | "duplicate"
            | "pause_capture"
            | "stop_capture"
            | "discard_capture"
    ) {
        15.
    } else {
        14.
    };

    let glyph = match (id, s) {
        ("home", "⌂") => "home",
        (_, "↶") => "undo",
        (_, "↷") => "redo",
        ("crop", "⌗") => "crop",
        ("save", _) => "save",
        ("search", _) => "searchShelf",
        ("play", "▶") => "play",
        ("play", _) => "pause",
        ("prev", _) => "prev",
        ("next", _) => "next",
        ("in", _) => "plus",
        ("out", _) => "minus",
        ("fit", _) => "fit",
        ("duplicate", _) => "duplicate",
        ("delete", _) => "delete",
        ("snap", _) => "snap",
        ("split", _) => "split",
        ("suggest", "⊕") => "suggest",
        ("add", "＋") => "addLayer",
        ("cancel" | "search_clear" | "close" | "dialog_close", "×") => "close",
        ("ok", "✓") => "check",
        (key, "⧉") if key.starts_with("copy_contact:") => "duplicate",
        ("path_back" | "page_prev" | "event_page:prev" | "review_page:prev" | "", "‹") => "chevronLeft",
        ("path_next" | "page_next" | "event_page:next" | "review_page:next" | "", "›") => "chevronRight",
        ("tools", "✎") => "pen",
        ("volume" | "mute_monitor", "×") => "mute",
        ("volume" | "mute_monitor", "◖)") => "soundLow",
        ("volume" | "mute_monitor", _) => "soundOn",
        ("feedback", "☵") => "contact",
        ("panel:speech", "♩") => "speech",
        (_, "◫") => "panel",
        (_, "⋯") => "itemMenu",
        _ => "",
    };

    let leading = match id {
        "home" => "home",
        "crop" => "crop",
        "open" => "folder",
        "export" => "export",
        "panel:presets" => "presets",
        "add" => "addLayer",
        "add_zoom" | "music" | "prop:scene:Import" if s.starts_with('＋') => "addLayer",
        "suggest" => "suggest",
        _ => "",
    };

    let padding = if id.starts_with("tool:") {
        (0., 0.)
    } else if id.starts_with("option:") {
        (3., 3.)
    } else if id.starts_with("slot:") {
        (1., 1.)
    } else if id.starts_with("number:") {
        (2., 1.)
    } else if id.starts_with("hexfield:") || id.starts_with("cue:") {
        (4., 4.)
    } else if id.starts_with("preset:apply:") {
        (7., 4.)
    } else {
        (9., 4.)
    };

    ButtonSpec {
        choice,
        segment,
        chrome,
        symbol_size,
        glyph,
        leading,
        padding,
        tight: id.starts_with("number:")
            || id.starts_with("slot:")
            || id.starts_with("preset:")
            || id.starts_with("color:")
            || id.starts_with("hexfield:"),
        full_row: !matches!(
            id,
            "open" | "collapse_toolbar" | "keys_dialog" | "preset_save" | "language"
        ) && !id.starts_with("history_filter:"),
        field: id.starts_with("number:") || id.starts_with("hexfield:") || id == "preset_save",
        promotional: false,
        close: id == "close",
        blank: matches!(id, "search" | "open"),
        suffix: if id == "project_name" {
            ".recorduo"
        } else {
            ""
        },
        compact: false,
        menu: matches!(id, "add" | "mini" | "aspect" | "panel:presets"),
    }
}

pub(in crate::ui) fn edit_content(r: R, action: &str) -> R {
    let (x, y) = match action {
        "preset_name" => (9., 1.),
        "set_hex" => (4., 4.),
        "frame_entry" => (6., 1.),
        _ if action.starts_with("number:") => (6., 1.),
        _ => (10., 7.),
    };
    inset(r, x, y)
}

#[test]
fn native_button_and_input_keep_original_insets_and_compact_overrides() {
    let r = R(4., 6., 160., 26.);
    let b = spec("settings", "设置").bounds(r, "设置");
    assert_eq!(b.abs(), [4., 5., 164., 33.]);
    assert_eq!(
        spec("settings", "设置").content(b, "设置").abs(),
        [13., 9., 155., 29.]
    );
    assert_eq!(
        spec("option:font", "选项").content(b, "选项").abs(),
        [7., 8., 161., 30.]
    );
    assert_eq!(spec("help", "?").content(b, "?").abs(), b.abs());
    assert_eq!(
        spec("settings", "设置").face(b, "设置").abs(),
        [4., 7., 164., 31.]
    );
    assert_eq!(spec("play", "▶").face(b, "▶").abs(), [4., 7., 164., 31.]);
    let card = R(4., 6., 150., 80.);
    assert_eq!(
        spec("appearance:theme:system", "").face(card, "").abs(),
        card.abs()
    );
    let r = R(0., 0., 200., 38.);
    for kind in ["rename", "set_caption", "mark_text", "search_text"] {
        assert_eq!(edit_content(r, kind).abs(), [10., 7., 190., 31.]);
    }
    assert_eq!(edit_content(r, "number:volume").abs(), [6., 1., 194., 37.]);
    assert_eq!(edit_content(r, "set_hex").abs(), [4., 4., 196., 34.]);
    assert_eq!(edit_content(r, "preset_name").abs(), [9., 1., 191., 37.]);
}
