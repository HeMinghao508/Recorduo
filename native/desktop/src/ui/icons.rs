//! Recorduo's 24-unit line icons. Only application controls opt into this
//! catalog. Project text, cursor assets and other MacStyle apps are unaffected.
use crate::ink::{IconSet, Ink};
use windows::Win32::Graphics::Dxgi::IDXGISurface;

mod controls;
mod media;
#[cfg(test)]
mod tests;

const TOOLS: &[(&str, &str)] = &[
    (
        "micIcon",
        "M8.4 5.2a3.6 3.6 0 0 1 7.2 0V11a3.6 3.6 0 0 1-7.2 0ZM4.5 10.6C4.5 20.4 19.5 20.4 19.5 10.6M12 18V22M8.8 22H15.2",
    ),
    (
        "webcamIcon",
        "M5 5.1H12.6Q15.7 5.1 15.7 8.2V15.8Q15.7 18.9 12.6 18.9H5Q1.9 18.9 1.9 15.8V8.2Q1.9 5.1 5 5.1ZM15.7 9.7L20.8 6.9Q22.1 6.2 22.1 7.8V16.2Q22.1 17.8 20.8 17.1L15.7 14.3",
    ),
    (
        "timerIcon",
        "M21.3 8.9A9.6 9.6 0 1 1 14 2.6M18.2 4.9a.75.75 0 1 0 1.5 0a.75.75 0 1 0-1.5 0M12 7V12L15.7 14.5",
    ),
    (
        "home",
        "M2.1 10.3L10.5 3.3Q12 2.1 13.5 3.3L21.9 10.3M4.2 8.6V18.2Q4.2 21.2 7.2 21.2H16.8Q19.8 21.2 19.8 18.2V8.6M15 13.7a3 3 0 1 1-6 0a3 3 0 1 1 6 0",
    ),
    // Editor sidebars. The pointer follows the upright Tahoe silhouette.
    (
        "railCaptions",
        "M7 4.2H17Q22 4.2 22 9.2V14.8Q22 19.8 17 19.8H7Q2 19.8 2 14.8V9.2Q2 4.2 7 4.2ZM6.4 11.1H8.6M12 11.1H17.6M6.4 14.8H13.1M16.4 14.8H17.6",
    ),
    (
        "railMic",
        "M8.2 6A3.8 3.8 0 0 1 15.8 6V10.6A3.8 3.8 0 0 1 8.2 10.6ZM4.7 10.9A7.3 7.3 0 0 0 19.3 10.9M12 18.2V21.8",
    ),
    (
        "railCanvas",
        "M8 3H16C20 3 21.5 4.5 21.5 8.5V15.5C21.5 19.5 20 21 16 21H8C4 21 2.5 19.5 2.5 15.5V8.5C2.5 4.5 4 3 8 3ZM3 17.5L7.4 13Q9 11.4 10.5 13L12 14.5M9.4 17.1L15.5 10.9Q17.2 9.2 18.9 10.9L21.5 13.5M9.6 8.3A1.4 1.4 0 1 1 6.8 8.3A1.4 1.4 0 1 1 9.6 8.3Z",
    ),
    (
        "railPointer",
        "M5.1 3.6C5.1 2.35 6.5 1.85 7.45 2.7L19.1 13.1C20.1 14 19.6 15.3 18.27 15.3H14.2L16 19.15C17.08 21.46 13.57 23.06 12.5 20.78L10.5 16.52L7.54 19.55C6.6 20.52 5.1 20.02 5.1 18.76Z",
    ),
    (
        "railKeys",
        "M6.5 4.6H17.5Q22.2 4.6 22.2 9.3V14.7Q22.2 19.4 17.5 19.4H6.5Q1.8 19.4 1.8 14.7V9.3Q1.8 4.6 6.5 4.6ZM5.6 8.5H6.3M9.65 8.5H10.35M13.65 8.5H14.35M17.7 8.5H18.4M7.65 12H8.35M11.65 12H12.35M15.65 12H16.35M8.4 15.45H15.6",
    ),
    (
        "railMarkup",
        "M3.1 18.1L4.1 14.8Q4.4 13.8 5.2 13L15.25 2.95A3.22 3.22 0 0 1 19.8 7.5L9.75 17.55Q8.95 18.35 7.95 18.65L4.65 19.65Q2.5 20.25 3.1 18.1ZM13.3 4.9L17.85 9.45M13.5 20H21",
    ),
    (
        "railMarks",
        "M15 7V6.4Q15 2.7 11.3 2.7H6.4Q2.7 2.7 2.7 6.4V11.3Q2.7 15 6.4 15H7M21.4 15.4A6 6 0 1 1 9.4 15.4A6 6 0 1 1 21.4 15.4Z",
    ),
    (
        "railCamera",
        "M6.6 5.1H11.1Q15.7 5.1 15.7 9.7V14.3Q15.7 18.9 11.1 18.9H6.6Q2 18.9 2 14.3V9.7Q2 5.1 6.6 5.1ZM15.7 10L19.8 7.3Q22 5.9 22 8.6V15.4Q22 18.1 19.8 16.7L15.7 14M5.7 9H8.3",
    ),
    (
        "railAudio",
        "M3 10.2V13.8M7.5 6.3V17.7M12 2.9V21.1M16.5 7.8V16.2M21 9.7V14.3",
    ),
    (
        "railGear",
        "M8.94 4.61C10.38 4.01 9.55 1.82 11 1.77L13 1.77C14.45 1.82 13.62 4.01 15.06 4.61C16.5 5.2 17.47 3.07 18.53 4.06L19.94 5.47C20.93 6.53 18.8 7.5 19.39 8.94C19.99 10.38 22.18 9.55 22.23 11L22.23 13C22.18 14.45 19.99 13.62 19.39 15.06C18.8 16.5 20.93 17.47 19.94 18.53L18.53 19.94C17.47 20.93 16.5 18.8 15.06 19.39C13.62 19.99 14.45 22.18 13 22.23L11 22.23C9.55 22.18 10.38 19.99 8.94 19.39C7.5 18.8 6.53 20.93 5.47 19.94L4.06 18.53C3.07 17.47 5.2 16.5 4.61 15.06C4.01 13.62 1.82 14.45 1.77 13L1.77 11C1.82 9.55 4.01 10.38 4.61 8.94C5.2 7.5 3.07 6.53 4.06 5.47L5.47 4.06C6.53 3.07 7.5 5.2 8.94 4.61ZM15.35 12A3.35 3.35 0 1 1 8.65 12A3.35 3.35 0 1 1 15.35 12Z",
    ),
    (
        "hotspot",
        "M19.7 12a7.7 7.7 0 1 1-15.4 0a7.7 7.7 0 1 1 15.4 0M12 2V7M12 17V22M2 12H7M17 12H22",
    ),
    (
        "pen",
        "M3 20.7L4.3 15.2L16.5 3A3.2 3.2 0 0 1 21 7.5L8.8 19.7L3.4 21Q2.9 21.1 3 20.7ZM14.5 5L19 9.5",
    ),
    (
        "arrow",
        "M3.3 20.7L20.5 3.5M8.4 3.5H18.5Q20.5 3.5 20.5 5.5V15.6",
    ),
    ("line", "M3.3 20.7L20.7 3.3"),
    (
        "rect",
        "M6.6 3.5H17.4Q21.7 3.5 21.7 7.8V16.2Q21.7 20.5 17.4 20.5H6.6Q2.3 20.5 2.3 16.2V7.8Q2.3 3.5 6.6 3.5Z",
    ),
    (
        "dashed",
        "M2.3 7.7Q2.3 3.5 6.5 3.5M10.3 3.5H13.7M17.5 3.5Q21.7 3.5 21.7 7.7M21.7 10.7V13.3M21.7 16.3Q21.7 20.5 17.5 20.5M13.7 20.5H10.3M6.5 20.5Q2.3 20.5 2.3 16.3M2.3 13.3V10.7",
    ),
    (
        "ellipse",
        "M21.5 12A9.5 9.5 0 1 1 2.5 12A9.5 9.5 0 1 1 21.5 12Z",
    ),
    (
        "text",
        "M3.8 8V6.2Q3.8 4 6 4H18Q20.2 4 20.2 6.2V8M12 4V20M8 20H16",
    ),
    (
        "blur",
        "M2.4 7.4V5.8Q2.4 2.6 5.6 2.6H7.2M16.8 2.6H18.4Q21.6 2.6 21.6 5.8V7.4M21.6 16.6V18.2Q21.6 21.4 18.4 21.4H16.8M7.2 21.4H5.6Q2.4 21.4 2.4 18.2V16.6M5.6 13.6L13.6 5.6M10.4 18.4L18.4 10.4",
    ),
    (
        "spotlight",
        "M21.5 12A9.5 9.5 0 1 1 2.5 12A9.5 9.5 0 1 1 21.5 12ZM8.5 12a3.5 3.5 0 1 0 7 0a3.5 3.5 0 1 0-7 0",
    ),
    (
        "loupe",
        "M17.6 10.1a7.5 7.5 0 1 1-15 0a7.5 7.5 0 1 1 15 0ZM15.6 15.6L21.6 21.6M6.4 10Q6.9 6.9 10 6.4",
    ),
    ("minimize", "M3 12H21"),
    (
        "maximize",
        "M7 3H17Q21 3 21 7V17Q21 21 17 21H7Q3 21 3 17V7Q3 3 7 3Z",
    ),
    (
        "restore",
        "M7 3H18Q21 3 21 6V17M6 7H14Q17 7 17 10V18Q17 21 14 21H6Q3 21 3 18V10Q3 7 6 7Z",
    ),
    ("sortUp", "M12 21V3M5.7 9.4L12 3L18.3 9.4"),
    ("sortDown", "M12 3V21M5.7 14.6L12 21L18.3 14.6"),
    (
        "chevronLeft",
        "M15.4 4.4L8.7 11.2Q7.9 12 8.7 12.8L15.4 19.6",
    ),
    ("check", "M3.5 12L8.9 17.4Q9.5 18 10.1 17.4L20.7 6.6"),
    (
        "external",
        "M4.2 19.8L19.8 4.2M8.5 4.2H18Q19.8 4.2 19.8 6V15.5",
    ),
    (
        "mail",
        "M5.6 4.5H18.4Q21.7 4.5 21.7 7.8V16.2Q21.7 19.5 18.4 19.5H5.6Q2.3 19.5 2.3 16.2V7.8Q2.3 4.5 5.6 4.5ZM3.2 6.1L10.6 12.2Q12 13.4 13.4 12.2L20.8 6.1",
    ),
];

fn path(id: &str) -> Option<&'static str> {
    let id = match id {
        "speech" => "micIcon",
        "quiet" => "soundLow",
        "cursor" => "railPointer",
        "keysIcon" => "keyboard",
        "allProjects" => "grid",
        id => id,
    };
    controls::CONTROLS
        .iter()
        .chain(media::MEDIA)
        .chain(TOOLS)
        .find_map(|&(key, svg)| (key == id).then_some(svg))
}

// Keep the UI's existing command and localization tokens. These are only
// interpreted in icon slots, never in a filename, subtitle or text input.
pub(crate) fn glyph(code: char) -> Option<&'static str> {
    Some(match code as u32 {
        0xe70d => "chevronDown",
        0xe76c => "chevronRight",
        0xe70f => "pen",
        0xe710 => "addLayer",
        0xe712 => "itemMenu",
        0xe713 => "prefs",
        0xe714 => "webcamIcon",
        0xe718 => "pin",
        0xe71b => "snap",
        0xe71f => "minus",
        0xe720 => "micIcon",
        0xe721 => "searchShelf",
        0xe72b => "back",
        0xe735 => "presets",
        0xe74d => "delete",
        0xe74e => "save",
        0xe74f => "mute",
        0xe765 => "keyboard",
        0xe767 => "soundOn",
        0xe768 => "play",
        0xe769 => "pause",
        0xe774 => "globe",
        0xe787 => "calendar",
        0xe790 => "scene",
        0xe792 => "saveAs",
        0xe7a6 => "redo",
        0xe7a7 => "undo",
        0xe7a8 => "crop",
        0xe7ba => "warning",
        0xe7f0 => "caption",
        0xe823 => "time",
        0xe892 => "prev",
        0xe893 => "next",
        0xe898 => "export",
        0xe89f => "panel",
        0xe8a3 => "plus",
        0xe8a5 => "doc",
        0xe8b2 => "clip",
        0xe8b7 | 0xe8e5 => "folder",
        0xe8b9 => "screenFilm",
        0xe8bb => "close",
        0xe8c6 => "split",
        0xe8c8 => "duplicate",
        0xe8d6 => "sound",
        0xe8f2 => "contact",
        0xe916 => "timerIcon",
        0xe91b => "aspect",
        0xe921 => "minimize",
        0xe922 => "maximize",
        0xe923 => "restore",
        0xe945 => "suggest",
        0xe962 => "mouse",
        0xe993 => "soundLow",
        0xe9a6 => "fit",
        0xeb9f => "photo",
        0xec49 => "speed",
        _ => return None,
    })
}

pub(crate) fn ink(target: IDXGISurface) -> windows::core::Result<Ink> {
    static SET: IconSet = IconSet { path, glyph };
    Ok(Ink::new(target)?.with_icons(&SET))
}
