//! Compact recorder. The normal home view remains available as the project
//! library. Both surfaces use the same source, device and recording commands.
use super::{toolbar_icons::draw as icon, *};
use crate::ui::popup::choice;
mod flyout;
mod target;
mod area;
mod window_icon;
pub(in crate::ui) use target::{WindowBadge, read_window_badge};
#[cfg(test)]
mod tests;

impl Ui {
    pub(crate) const TOOLBAR_WIDTH: f32 = 444.;
    pub(crate) const TOOLBAR_HEIGHT: f32 = 54.;
    pub(crate) const TOOLBAR_RADIUS: f32 = 21.;
    const GRIP_WIDTH: f32 = 26.;
    const BUTTON_SIDE: f32 = 36.;

    // HTCAPTION never becomes a clickable control or a keyboard stop.
    pub(crate) fn grip_feedback(&mut self, over: bool, held: bool) {
        let over = over && (self.compact_home() || self.hud()) && self.drag().is_empty();
        let was_over = self.pt.hover == "bar_grip";
        if over != was_over {
            self.pt.hover = if over { "bar_grip".into() } else { String::new() };
            self.pt.entered = None;
            self.dirty = true;
        }
        if self.pt.grip_held != held {
            self.pt.grip_held = held;
            self.dirty = true;
        }
    }

    pub(crate) fn grip_settled(&self) -> bool {
        self.motion.get("bar_grip").is_none_or(|m| {
            let (hot, press, _) = m.phase();
            hot >= 1. && press >= 1.
        })
    }

    pub(crate) fn toolbar_grip(x: f32, y: f32) -> bool {
        let inset = (Self::TOOLBAR_HEIGHT - Self::BUTTON_SIDE) * 0.5;
        (0. ..Self::TOOLBAR_HEIGHT).contains(&y)
            && (x < Self::GRIP_WIDTH || !(inset..Self::TOOLBAR_HEIGHT - inset).contains(&y))
    }
    pub(crate) fn start_toolbar(&mut self) {
        self.lobby.toolbar = true;
        self.lobby.expanded = false;
        self.dirty = true;
    }
    pub(crate) fn compact_home(&self) -> bool {
        self.wants_toolbar() && !(self.effects && self.pop.modal_cover)
    }
    pub(in crate::ui) fn wants_toolbar(&self) -> bool {
        self.lobby.toolbar
            && !self.lobby.expanded
            && !self.editing()
            && !self.hud()
            && self.pop.dialog.is_empty()
            && self.pop.feedback.is_none()
    }
    pub(crate) fn library_visible(&self) -> bool {
        self.lobby.toolbar && self.lobby.expanded && !self.editing() && !self.hud()
    }
    pub(in crate::ui) fn toolbar_action(&mut self, id: &str) {
        match id {
            "library" | "collapse_toolbar" => {
                self.lobby.expanded = id == "library";
                self.pt.hover.clear();
                self.pt.focus.clear();
                self.pop.exit_menu.clear();
                self.pop.until = None;
                self.lobby.library_entered = None;
                if self.lobby.expanded {
                    self.home_list();
                } else {
                    self.queue_cover(Vec::new());
                }
            }
            "toolbar_more" => {
                let delay = self.countdown_label(self.lobby.shelf["countdown"].as_u64().unwrap_or(3));
                self.menu(
                    id,
                    vec![
                        choice(&format!("{}\t›", self.text("录制选项|Recording options")), "toolbar_options"),
                        choice(&format!("{}\t{delay}  ›", self.text("倒计时|Countdown")), "countdown"),
                        choice("打开工程或视频|Open project or video", "open"),
                        choice("新建窗口|New window", "new_window"),
                        choice("设置|Settings", "settings"),
                        choice("反馈与关于|Feedback & about", "feedback"),
                        choice("最小化|Minimize", "min"),
                        choice("关闭|Close", "close"),
                    ],
                );
            }
            "toolbar_options" => {
                let keys = flag(&self.lobby.shelf["keys"]);
                let fps = self.lobby.shelf["fps"].as_u64().unwrap_or(60);
                let state = |on| self.text(if on { "开启|On" } else { "关闭|Off" });
                let device = |label, key: &str| {
                    let status = state(self.lobby.configured(key).is_object());
                    choice(&format!("{}\t{status}  ›", self.text(label)), key)
                };
                self.menu(
                    id,
                    vec![
                        choice(&format!("{}\t{fps} fps  ›", self.text("录制帧率|Recording frame rate")), "capture_fps"),
                        device("系统声音|System audio", "speakers"),
                        device("麦克风|Microphone", "microphone"),
                        device("摄像头|Camera", "camera"),
                        (
                            format!("{}\t{}", self.text("保存并显示所有按键|Save and show all keys"), state(keys)),
                            "keys".into(),
                            json!(!keys),
                        ),
                        choice("快捷键|Keyboard shortcuts", "keys_dialog"),
                    ],
                );
            }
            "source" => self.enqueue("capture_targets", json!({"toolbar":"all"})),
            // Keyboard and accessibility activation use a navigable window list.
            "pick_window" => self.enqueue("capture_targets", json!({"toolbar":"window"})),
            _ => {}
        }
    }
    pub(crate) fn window_pressed(&self) -> bool {
        self.drag() == "pick_window"
    }
    pub(crate) fn picking_window(&self) -> bool {
        self.window_pressed() && self.pt.moved
    }
    pub(crate) fn finish_window_pick(&mut self, target: Option<mio_capture::source::Target>) {
        let accept = self.picking_window() && self.compact_home() && !self.busy && !self.lobby.started;
        self.abort();
        self.toolbar_leave_pointer();
        if !accept { return }
        let Some(target) = target else { return };
        if !matches!(target.source, mio_capture::source::Source::Window { .. }) { return }
        let entry = json!(target);
        let l = &mut self.lobby;
        // Titles can change or repeat. Keep one transient slot for newly opened windows.
        let mut i = source_index(Some(&entry), 0, &l.sources);
        if i == usize::MAX {
            i = if l.sources.get(l.source).is_some_and(|v| v["source"]["kind"] == "window") {
                l.source
            } else {
                l.sources.len()
            };
        }
        if i == l.sources.len() { l.sources.push(entry); } else { l.sources[i] = entry; }
        self.select_source(i);
    }
    pub(in crate::ui) fn select_source(&mut self, index: usize) {
        self.lobby.prepare = None;
        self.lobby.source = index;
        self.lobby.source_epoch = self.lobby.source_epoch.wrapping_add(1);
        self.dirty = true;
    }
    pub(in crate::ui) fn toolbar_sources(&mut self, kind: &str) {
        if !self.compact_home() {
            return;
        }
        let all = kind == "all";
        let mut list = Vec::new();
        if all {
            list.push(choice("自定义区域|Custom area", "pick_area"));
        }
        for (i, v) in self.lobby.sources.iter().enumerate() {
            if !all && v["source"]["kind"] != kind { continue; }
            let row = (source_title(v, self.locale()), "device:source".into(), json!(i));
            if all && v["source"]["kind"] == "region" {
                list.insert(1, row);
            } else {
                list.push(row);
            }
        }
        if list.is_empty() {
            self.toast(if kind == "window" {
                "没有可录制的窗口|No window available"
            } else {
                "没有可录制的屏幕|No display available"
            });
            return;
        }
        let checked = list.iter().position(|(_, _, v)| *v == self.lobby.source);
        self.menu(if kind == "window" { "pick_window" } else { "source" }, list);
        self.pop.checked = checked;
        self.pop.selected = checked.unwrap_or(0);
        self.reveal_option();
        self.pop.locked = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(1) >= 0 };
    }

    pub(in crate::ui) fn record_toolbar(&mut self, b: &mut Board) {
        if !self.pt.focus_visible {
            b.focus = "";
        }
        let bar = R(0., self.lobby.bar_y, self.w, Self::TOOLBAR_HEIGHT);
        let y = bar.y();
        let side = Self::BUTTON_SIDE;
        let button = |x: f32| R(x - side * 0.5, y - side * 0.5, side, side);
        let fg = b.t.text;
        let accent = if b.t.dark { 0x0094ff } else { b.t.blue };
        let line = super::hud::toolbar_panel(b, bar);
        for x in [199., 361.] {
            b.k.rect(R(x, y - 12., 0.75, 24.), line, 1., 0.);
        }
        self.source_button(b, R(Self::GRIP_WIDTH, y - side * 0.5, 132., side));
        let r = button(178.);
        let tip = self.text("拾取窗口 · 单击后选取或拖到窗口|Pick window · Click then select, or drag to a window");
        let (_, _, active) = control(b, r, "pick_window", tip, Some(self.window_pressed()));
        let s = 19.5 * b.icon_scale("pick_window");
        icon(b, "pick_window", r.center(s, s), blend_rgb(fg, accent, active), 1.);

        for (index, label) in ["麦克风|Microphone", "系统声音|System audio", "摄像头|Camera"].into_iter().enumerate() {
            self.device_button(b, button(220. + 40. * index as f32), index, self.text(label));
        }

        let l = &self.lobby;
        let r = button(340.);
        control(b, r, "record", self.text("开始录制|Start recording"), None);
        let scale = b.icon_scale("record");
        let radius = 9. * scale;
        let red = if b.t.dark { 0xff564e } else { 0xef3935 };
        b.k.edge(r.center(radius * 2., radius * 2.), red, 1., radius, 1.4);
        if l.started || matches!(l.prepare, Some(Prepare::Record(_))) {
            b.spinner(r.x(), y, self.effects, self.start.elapsed().as_secs_f32());
        } else {
            b.k.circle(r.x(), y, 6.5 * scale, red, 1.);
        }
        let r = button(382.);
        control(b, r, "library", self.text("主页|Home"), None);
        let s = 19. * b.icon_scale("library");
        icon(b, "home", r.center(s, s), fg, 1.);

        let more = button(420.);
        let open = !self.pop.menu.is_empty() && self.pop.source_id == "toolbar_more";
        let (hot, _, t) = control(b, more, "toolbar_more", self.text("更多|More"), Some(open));
        let scale = b.icon_scale("toolbar_more");
        for x in [-4.5, 0., 4.5] {
            b.k.circle(more.x() + x * scale, y, 1.25 * scale, fg, 0.65 + 0.35 * hot.max(t));
        }
        if flag(&l.shelf["keys"]) {
            b.k.circle(more.x(), y + 10., 1.5, b.t.muted, 0.9);
        }
    }

    fn device_button(&mut self, b: &mut Board, r: R, index: usize, label: &str) {
        let key = super::devices::KEYS[index];
        let l = &self.lobby;
        let configured = l.configured(key).is_object();
        let on = l.wanted[index].unwrap_or(configured);
        let camera = key == "camera";
        let state = if !on {
            "off"
        } else if !configured {
            "starting"
        } else if l.standby[key].is_object() {
            "standby"
        } else if !camera {
            strv(&self.lobby.levels[key]["state"])
        } else if l.camera.as_ref().is_some_and(|c| c.ready()) {
            "ready"
        } else {
            "starting"
        };
        let status = self.text(match state {
            "standby" => "录制时启用|Enabled when recording",
            "off" => "已关闭|Off",
            "ready" => "已开启|On",
            "muted" => "静音|Muted",
            "unavailable" => "不可用|Unavailable",
            _ => "连接中|Starting",
        });
        let name = strv(&l.chosen[key]["name"]).replace(['|', '\t', '\r', '\n'], " ");
        let detail = if state == "ready" && !name.is_empty() { &name } else { status };
        let tip = format!("{label} · {detail} · {}", self.text("右键选择设备|Right-click to choose a device"));
        let id = format!("toggle_device:{key}");
        let (_, background, _) = control(b, r, &id, &tip, Some(on));
        let scale = b.icon_scale(&id);
        let glyph = &mut self.lobby.switches[index];
        glyph.paint(b, key, r, state, background, scale);
        if camera && state == "ready" {
            // Keep the camera outline in place when a live frame arrives.
            self.draw_camera_avatar(b, R(r.right() - 15., r.bottom() - 15., 14., 14.));
        }
        if !camera && state == "ready" {
            self.toolbar_meter(b, r, key);
        }
    }

    fn toolbar_meter(&self, b: &mut Board, r: R, key: &str) {
        let l = &self.lobby;
        let index = usize::from(key == "microphone");
        let peak = &l.meters[index];
        let previous = &l.previous_meters[index];
        let progress = if self.effects {
            l.last_meter.map_or(1., |at| (at.elapsed().as_secs_f32() / 0.042).min(1.))
        } else {
            1.
        };
        let fg = if l.levels[key]["state"] == "unavailable" { b.t.red } else { b.t.text };
        b.more |= progress < 1. && previous != peak;
        for (i, v) in peak.iter().enumerate() {
            let level = previous[i] + (*v - previous[i]) * curve(progress);
            let h = meter_height(i, level) * 0.42;
            b.k.rect(R(r.x() - 6.7 + i as f32 * 3., r.y() + 13. - h / 2., 1.4, h),
                fg, 0.4 + level * 0.4, 0.7);
        }
    }
}

pub(super) fn control(b: &mut Board, r: R, id: &str, tip: &str, active: Option<bool>) -> (f32, u32, f32) {
    let toggle = id.starts_with("toggle_device:");
    // Keep the full state for screen readers without opening a hover bubble.
    let hint = if toggle || id == "record" { "" } else { tip };
    b.hit(r, id, hint, if toggle { json!(active == Some(false)) } else { Value::Null });
    b.name(id, tip, if toggle { access::Kind::Switch } else { access::Kind::Button });
    let (hot, press, on) = b.anim(id, active);
    let opacity = 0.065 * hot + 0.065 * press;
    let opacity = if b.focus == id { opacity.max(0.14) } else { opacity };
    if opacity > 0. {
        b.k.surface(r, 8., Some(b.t.text), None, opacity);
    }
    (hot, blend_rgb(super::hud::toolbar_background(b), b.t.text, opacity), on)
}
