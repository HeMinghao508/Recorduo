//! The original shortcut editor is one continuous list. Section navigation
//! provides six keyboard-accessible stops even at the smallest dialog height.
use super::*;
use crate::ui::{actions::KEYS, navigation::SHORTCUT_PAGES};

const GROUPS: [(usize, &str); 4] = [
    (0, "播放与定位|Playback"),
    (7, "时间轴|Timeline"),
    (23, "添加图层|Add layers"),
    (34, "文件|Files"),
];
const ROW: f32 = 32.;
const HEADER: f32 = 36.;
const TAIL: f32 = 58.;

fn total() -> f32 {
    ROW * KEYS.len() as f32 + HEADER * GROUPS.len() as f32 + TAIL
}

fn anchor(page: usize, view: f32) -> f32 {
    let first = SHORTCUT_PAGES[page].1;
    let y = first as f32 * ROW + GROUPS.iter().filter(|&&(n, _)| n < first).count() as f32 * HEADER;
    // The last two groups can share a viewport. Keep one step to the end of
    // the list so the final keyboard stop still reveals the wheel help.
    let last = SHORTCUT_PAGES.len() - 1;
    if page == last {
        return total() - view;
    }
    y.min(total() - view - (last - page) as f32 * ROW)
}

impl Ui {
    pub(super) fn shortcut_height(&self) -> f32 {
        (self.h - 248.).clamp(200., 500.) + 160.
    }
    fn key_viewport(&self) -> f32 {
        (self.shortcut_height().min(self.h - 10.) - 160.).max(1.)
    }
    pub(in crate::ui) fn jump_shortcuts(&mut self, next: bool) {
        self.pop.action.clear();
        self.pop.input.clear();
        let page = self.pop.page;
        self.pop.page = if next {
            (page + 1).min(SHORTCUT_PAGES.len() - 1)
        } else {
            page.saturating_sub(1)
        };
        self.pop.offset = anchor(self.pop.page, self.key_viewport()).round() as usize;
        self.dirty = true;
    }
    pub(in crate::ui) fn scroll_shortcuts(&mut self, offset: f32) {
        let view = self.key_viewport();
        let at = offset.clamp(0., total() - view);
        self.pop.offset = at.round() as usize;
        self.pop.page = (0..SHORTCUT_PAGES.len())
            .rev()
            .find(|&i| anchor(i, view) <= at + 0.5)
            .unwrap_or(0);
        self.dirty = true;
    }
    pub(super) fn shortcut_list(&self, b: &mut Board, r: R) {
        let x = r.0 + 20.;
        let w = r.2 - 40.;
        let hint = if !self.pop.input.is_empty() {
            &self.pop.input
        } else if self.pop.action.is_empty() {
            "点击按键修改，点击 × 清除。|Click a shortcut to change it or × to clear it."
        } else {
            "请按下新快捷键，按 Esc 取消录入。|Press a new shortcut or Esc to cancel."
        };
        b.txt(
            R(x, r.1 + 61., w, 21.),
            hint,
            12.,
            false,
            0,
            if self.pop.input.is_empty() {
                b.t.muted
            } else {
                b.t.red
            },
        );
        let view = R(x, r.1 + 89., w, (r.3 - 160.).max(1.));
        let offset = (self.pop.offset as f32).min(total() - view.3);
        let mut y = view.1 - offset;
        let old = b.clip.replace(view);
        b.k.clip(view);
        // Retire a clipped row before a sliver of text becomes a tab stop.
        let opacity = b.opacity;
        let edge = |y: f32| (y - view.1).min(view.bottom() - y);
        for (index, &(id, default, label)) in KEYS.iter().enumerate() {
            if let Some((_, heading)) = GROUPS.iter().find(|&&(i, _)| i == index) {
                let title = R(x, y + 10., w - 16., 20.);
                if edge(title.y()) > 0. {
                    b.opacity = opacity * (edge(title.y()) / 10.).min(1.);
                    b.txt(title, heading, 13., true, 0, b.t.text);
                    let line = x + b.k.text_width(tr(heading, b.lang), 13., true) + 12.;
                    b.divider(line, title.y(), title.right() - line);
                }
                y += HEADER;
            }
            let row = R(x, y + 1., w - 14., ROW - 2.);
            y += ROW;
            if row.y() <= view.1 {
                continue;
            }
            if row.y() >= view.bottom() {
                break;
            }
            b.opacity = opacity * (edge(row.y()) / 12.).min(1.);
            let clear = R(row.right() - 26., row.1, 26., row.3);
            // The command and its shortcut form one target. Clear stays independent.
            let button = R(x, row.1, clear.0 - x - 2., row.3);
            let active = self.pop.action == id;
            let chord = self.pop.form[id].as_str().unwrap_or(default);
            let bind = format!("bind:{id}");
            b.hit(button, &bind, "", Value::Null);
            b.name(&bind, label, access::Kind::Button);
            let (hover, press, on) = b.anim(&bind, Some(active));
            let hot = if self.pt.focus_visible && b.focus == bind { 1. } else { hover };
            if hot > 0. || press > 0. {
                b.k.button_fill(button, b.t.text, b.opacity * (0.06 * hot + 0.05 * press));
            }
            let accent = if self.pop.input.is_empty() { b.t.blue } else { b.t.red };
            if on > 0. {
                b.k.circle(x + 7., row.y(), 2.5, accent, b.opacity * on);
            }
            let (text, color) = if active {
                ("等待按键…|Press keys…", accent)
            } else if chord.is_empty() {
                ("—", b.t.dim)
            } else {
                (chord, b.t.muted)
            };
            let key_width = (b.k.text_width(tr(text, b.lang), 13., false).ceil() + 2.)
                .min(button.2 * 0.58);
            let value = R(button.right() - key_width - 10., row.1, key_width, row.3);
            let name = R(x + 16., row.1, value.0 - x - 26., row.3);
            b.txt(name, label, 13., false, 0, blend_rgb(b.t.text, accent, on));
            b.txt(value, text, 13., false, 2, color);
            let unbind = format!("unbind:{id}");
            let tip = format!("{} · {}", self.text("清除|Clear"), self.text(label));
            b.button(clear, &unbind, "", 0, &tip, Value::Null);
            b.name(&unbind, &tip, access::Kind::Button);
            let scale = b.icon_scale(&unbind);
            let (hover, press, _) = b.phase(&unbind);
            let hot = if self.pt.focus_visible && b.focus == unbind { 1. } else { hover };
            let rest = if chord.is_empty() { 0.28 } else { 0.64 };
            let alpha = b.opacity * (rest + (1. - rest) * hot) * (1. - 0.25 * press);
            b.k.icon_scaled("close", clear, 12., scale, b.t.muted, alpha);
        }
        b.opacity = opacity;
        if y + TAIL > view.1 && y < view.bottom() {
            b.sub(R(x,y+12.,w-16.,18.),"Ctrl + 滚轮缩放时间轴，Shift + 滚轮平移。|Ctrl + wheel zooms and Shift + wheel pans.");
            b.sub(
                R(x, y + 30., w - 16., 18.),
                "录制控制快捷键保持不变。|Recording shortcuts are separate.",
            );
        }
        b.k.pop();
        b.clip = old;
        b.scroll_bar(view, total(), offset, "scroll:keys");
        let footer = r.bottom() - 48.;
        b.divider(x, footer - 12., w);
        let reset = "全部恢复默认|Reset all";
        let save = "保存|Save";
        let cancel = "取消|Cancel";
        let save_w = (b.k.text_width(tr(save, b.lang), 13., true).ceil() + 24.).max(72.);
        let cancel_w = (b.k.text_width(tr(cancel, b.lang), 13., false).ceil() + 18.).max(54.);
        let actions = x + w - save_w - cancel_w - 8.;
        let center = r.x().min(actions - 56.);
        let reset_w = (b.k.text_width(tr(reset, b.lang), 13., false).ceil() + 18.)
            .min(center - 56. - x).max(1.);
        b.btn(R(x, footer, reset_w, 28.), "key_reset", reset, 0);
        let page = self.pop.page.min(SHORTCUT_PAGES.len() - 1);
        b.button(
            R(center - 55., footer, 28., 28.),
            if page > 0 { "page_prev" } else { "" },
            "‹",
            0,
            "上一组|Previous section",
            Value::Null,
        );
        b.txt(
            R(center - 26., footer, 52., 28.),
            &format!("{} / {}", page + 1, SHORTCUT_PAGES.len()),
            12.,
            false,
            1,
            b.t.muted,
        );
        b.button(
            R(center + 27., footer, 28., 28.),
            if page + 1 < SHORTCUT_PAGES.len() {
                "page_next"
            } else {
                ""
            },
            "›",
            0,
            "下一组|Next section",
            Value::Null,
        );
        b.btn(R(actions, footer, cancel_w, 28.), "cancel", cancel, 0);
        b.btn(R(x + w - save_w, footer, save_w, 28.), "ok", save, 2);
    }
}
