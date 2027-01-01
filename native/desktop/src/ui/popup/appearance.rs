//! Appearance uses the same preference actions as the editor inspector.
use super::*;
use crate::ui::locale::LANGUAGES;
use macstyle_ui_native::drawer::{self, Drawer, Leading, Navigation};

const VERSION: &str = concat!("Recorduo ", env!("CARGO_PKG_VERSION"));
fn platform() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "Windows x64",
        "aarch64" => "Windows ARM64",
        "x86" => "Windows x86",
        _ => "Windows",
    }
}
const THEMES: [(&str, &str); 3] = [
    ("dark", "深色|Dark"),
    ("light", "浅色|Light"),
    ("system", "跟随系统|System"),
];

const LANG_DRAWER: Drawer<'static> = Drawer {
    opener: "language_drawer",
    back: "drawer_back",
    prefix: "appearance:language:",
    title: "语言|Language",
    items: LANGUAGES,
};

fn version_access(b: &mut Board, r: R) {
    if access::listening() {
        b.hit(r, "appearance_version", "", Value::Null);
        b.name(
            "appearance_version",
            &format!("{VERSION} · {}", platform()),
            access::Kind::Text,
        );
    }
}

impl Ui {
    pub(in crate::ui) fn open_appearance(&mut self) {
        self.dialog("appearance", Value::Null);
    }

    pub(in crate::ui) fn set_language_drawer(&mut self, open: bool) {
        if self.pop.dialog != "appearance" || self.pop.language_open == open {
            return;
        }
        self.pop.language_open = open;
        self.pop.language_tick = Some(Instant::now());
        self.pt.focus = if open {
            format!("appearance:language:{}", self.language())
        } else {
            "language_drawer".into()
        };
        // Retire the previous focus scope immediately, including stale
        // pointer targets between a click and the next present.
        self.pt.hover.clear();
        self.pt.entered = None;
        self.pt.tip_shown = None;
        self.hits.clear();
        self.dirty = true;
    }

    pub(in crate::ui) fn choose_appearance(&mut self, key: &str, value: &str) {
        if self.pop.dialog != "appearance" {
            return;
        }
        let options = match key {
            "theme" if !self.pop.language_open => THEMES.as_slice(),
            "language" if self.pop.language_open => LANGUAGES,
            _ => return,
        };
        if !options.iter().any(|v| v.0 == value) {
            return;
        }
        if self.prefs[key] != value {
            self.run_action(&format!("pref:{key}"), json!(value));
        }
        if key == "language" {
            self.set_language_drawer(false);
        }
    }

    fn current_theme(&self) -> &'static str {
        match self.prefs["theme"].as_str() {
            Some("system") => "system",
            Some("light") => "light",
            _ => "dark",
        }
    }

    pub(in crate::ui) fn appearance_key(&mut self, key: u32) -> bool {
        if self.pop.dialog != "appearance" {
            return false;
        }
        let focus = self.pt.focus.as_str();
        let next = if self.pop.language_open {
            match LANG_DRAWER.key(key, focus) {
                Navigation::Back => {
                    self.set_language_drawer(false);
                    return true;
                }
                Navigation::Choose(code) => {
                    self.choose_appearance("language", code);
                    return true;
                }
                Navigation::Consumed => return true,
                Navigation::Ignored => return false,
                Navigation::Focus(id) => id,
            }
        } else {
            if !(37..=40).contains(&key) {
                return false;
            }
            let theme = || format!("appearance:theme:{}", self.current_theme());
            if let Some(value) = focus.strip_prefix("appearance:theme:") {
                match key {
                    38 => "dialog_close".into(),
                    40 => "language_drawer".into(),
                    _ => {
                        let at = THEMES.iter().position(|v| v.0 == value).unwrap_or(0);
                        let step = if key == 37 { THEMES.len() - 1 } else { 1 };
                        format!("appearance:theme:{}", THEMES[(at + step) % THEMES.len()].0)
                    }
                }
            } else {
                match (focus, key) {
                    ("language_drawer", 39) => {
                        self.set_language_drawer(true);
                        return true;
                    }
                    ("language_drawer", 40) => "keys_dialog".into(),
                    ("keys_dialog", 38) => "language_drawer".into(),
                    ("keys_dialog", 40) => "cancel".into(),
                    ("cancel", 38) => "keys_dialog".into(),
                    ("dialog_close", 38) => "cancel".into(),
                    _ => theme(),
                }
            }
        };
        self.pt.focus = next;
        self.pt.focus_visible = true;
        self.dirty = true;
        true
    }

    fn draw_language_drawer(&mut self, b: &mut Board, r: R) {
        let open = self.pop.language_open;
        let (amount, more) = drawer::advance(
            &mut self.pop.language_slide,
            &mut self.pop.language_tick,
            open,
            self.effects,
        );
        b.more |= more;
        if let Some(bounds) = LANG_DRAWER.draw(
            b,
            r,
            amount,
            open,
            self.language(),
            self.pt.focus_visible,
            |b, rect, code, alpha| flags::draw(&self.images, b, rect, code, alpha),
        ) {
            self.pop.language_bounds = bounds;
        }
    }

    pub(super) fn appearance(&mut self, b: &mut Board, r: R) {
        let x = r.0 + 20.;
        let width = r.2 - 40.;
        let gap = 12.;
        let size = (width - 2. * gap) / 3.;
        let row_height = ((r.3 - 174.) / 4.).clamp(30., 44.);
        let keys_top = r.bottom() - 82. - row_height;
        let language_top = keys_top - row_height;
        let top = (language_top - 56.).clamp(r.1 + 51., r.1 + 82.);
        let height = (language_top - top - 16.).clamp(28., 92.);
        if top >= r.1 + 71. {
            b.txt(
                R(x, top - 23., width, 20.),
                "主题|Theme",
                13.,
                true,
                0,
                b.t.text,
            );
        }
        for (i, (mode, title)) in THEMES.into_iter().enumerate() {
            let tile = R(x + i as f32 * (size + gap), top, size, height);
            let id = format!("appearance:theme:{mode}");
            drawer::theme_tile(b, tile, &id, title, mode, self.current_theme() == mode);
        }
        // Align the leading icons with the center of the logo below.
        let row = |y| R(x - 6., y, width + 12., row_height);
        let (code, name) = LANGUAGES
            .iter()
            .copied()
            .find(|v| v.0 == self.language())
            .unwrap_or(LANGUAGES[0]);
        drawer::entry(
            b,
            row(language_top),
            LANG_DRAWER.opener,
            LANG_DRAWER.title,
            Leading::Icon("globe"),
            self.pt.focus_visible,
            Some(name),
            |b, rect, alpha| flags::draw(&self.images, b, rect, code, alpha),
        );
        drawer::entry(
            b,
            row(keys_top),
            "keys_dialog",
            "编辑快捷键|Editor shortcuts",
            Leading::Icon("keysIcon"),
            self.pt.focus_visible,
            None,
            |_, _, _| {},
        );
        b.divider(x + 37., keys_top - 0.5, width - 37.);
        b.divider(x, r.bottom() - 68., width);
        let footer = R(x, r.bottom() - 55., width - 100., 40.);
        if let Some(logo) = self.images.get("logo") {
            logo.draw_alpha(b.k, &b.k.rt, R(x, footer.y() - 16., 32., 32.), b.opacity);
        }
        b.txt(
            R(x + 42., footer.1, footer.2 - 42., 20.),
            VERSION,
            13.,
            true,
            0,
            b.t.text,
        );
        let platform = format!(
            "{} · {}",
            tr("当前版本|Current version", b.lang),
            platform()
        );
        b.sub(R(x + 42., footer.y(), footer.2 - 42., 18.), &platform);
        version_access(b, footer);
        b.btn(
            R(r.right() - 106., footer.y() - 16., 86., 32.),
            "cancel",
            "完成|Done",
            2,
        );
        self.draw_language_drawer(b, r);
    }

    pub(in crate::ui) fn language_selector(&self, b: &mut Board, r: R) {
        let code = self.language();
        let title = LANGUAGES
            .iter()
            .find(|v| v.0 == code)
            .unwrap_or(&LANGUAGES[0])
            .1;
        drawer::selector(b, r, "language", title, |b, rect, alpha| {
            flags::draw(&self.images, b, rect, code, alpha)
        });
    }

    pub(in crate::ui) fn workspace_version(&self, b: &mut Board, r: R) {
        b.txt(
            r,
            &format!("{VERSION} · {}", platform()),
            11.5,
            false,
            1,
            b.t.muted,
        );
        version_access(b, r);
    }
}
