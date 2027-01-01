//! The recorder owns elapsed time and the acknowledged pause state. Neither
//! the UI timer nor a live pause request may predict a new recorder state.
use super::*;

const COUNTDOWN_FADE: f32 = 0.40;

fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

pub(super) fn toolbar_background(b: &Board) -> u32 {
    if b.t.dark { 0x18181b } else { b.t.base }
}

// Both recorder bars reserve the left 26 DIP as a native drag handle.
pub(super) fn toolbar_panel(b: &mut Board, bounds: R) -> u32 {
    let bg = toolbar_background(b);
    let (line, grip) = if b.t.dark {
        (0x29292d, 0xb3b3c0)
    } else {
        (0xe1e1e5, 0x5d606b)
    };
    b.k.surface(bounds, Ui::TOOLBAR_RADIUS, Some(bg), Some(line), 1.);
    let (hot, press, _) = b.anim("bar_grip", None);
    let hover = hot * hot * (3. - 2. * hot) * (1. - press);
    let width = 3. + press;
    let height = 18. + 6. * hover - 3. * press;
    let alpha = 0.72 * 0.72 + 0.24 * hover + 0.4 * press;
    let handle = R(bounds.0 + 14. - width * 0.5, bounds.y() - height * 0.5, width, height);
    b.k.rect(handle, grip, alpha, width * 0.5);
    line
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Countdown(u64),
    Starting,
    Recording,
    Paused,
    Restarting,
    Saving,
    Recovering,
}
#[derive(Debug)]
struct Controls {
    phase: Phase,
    hotkeys: u64,
    changing: bool,
    keys: bool,
    audio_warning: &'static str,
}
impl Controls {
    fn read(v: &Value, pending: bool) -> Self {
        let seconds = v["countdown"].as_u64().unwrap_or_default();
        let phase = if flag(&v["recovering"]) {
            Phase::Recovering
        } else if flag(&v["restarting"]) {
            Phase::Restarting
        } else if flag(&v["saving"]) || matches!(strv(&v["stage"]), "finalizing" | "done" | "error") {
            Phase::Saving
        } else if seconds > 0 {
            Phase::Countdown(seconds)
        } else {
            match strv(&v["stage"]) {
                "recording" => Phase::Recording,
                "paused" => Phase::Paused,
                _ => Phase::Starting,
            }
        };
        // Only the two source flags reach the bar. Never render worker errors or endpoint names.
        let audio_warning = match (phase, flag(&v["micInterrupted"]), flag(&v["speakersInterrupted"])) {
            (Phase::Recording | Phase::Paused, true, true) => "麦克风和系统音中断|Mic + system lost",
            (Phase::Recording | Phase::Paused, true, false) => "麦克风中断|Mic interrupted",
            (Phase::Recording | Phase::Paused, false, true) => "系统音频中断|System audio lost",
            _ => "",
        };
        Self {
            phase,
            audio_warning,
            keys: flag(&v["displayKeys"]),
            changing: pending || flag(&v["changing"]),
            hotkeys: v["hotkeys"].as_u64().unwrap_or_default(),
        }
    }
    fn can_pause(&self) -> bool {
        self.active() && !self.changing
    }
    fn active(&self) -> bool {
        matches!(self.phase, Phase::Recording | Phase::Paused)
    }
    fn saving(&self) -> bool {
        matches!(self.phase, Phase::Saving | Phase::Recovering | Phase::Restarting)
    }
    fn shortcut(&self, index: u32) -> &'static str {
        if self.hotkeys & (1 << index) == 0 {
            return "";
        }
        ["Ctrl + Shift + F9", "Ctrl + Shift + F10", "Ctrl + Shift + F11"][index as usize]
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn countdown_startup_confirmed_pause_and_registered_keys_only() {
        let mut v = json!({"stage":"startup","countdown":3,"displayKeys":true,"hotkeys":5});
        let c = Controls::read(&v, false);
        assert!(c.keys && !c.can_pause() && !c.active());
        assert_eq!(c.phase, Phase::Countdown(3));
        assert_eq!(c.shortcut(2), "Ctrl + Shift + F11");
        assert_eq!(c.shortcut(1), "");
        v["countdown"] = 0.into();
        assert_eq!(Controls::read(&v, false).phase, Phase::Starting);
        v["stage"] = json!("recording");
        assert!(Controls::read(&v, false).can_pause());
        assert!(!Controls::read(&v, true).can_pause());
        v["changing"] = true.into();
        let c = Controls::read(&v, false);
        assert!(!c.can_pause() && c.active() && c.phase == Phase::Recording);
        v["changing"] = false.into();
        v["stage"] = json!("paused");
        v["hotkeys"] = 3.into();
        let c = Controls::read(&v, false);
        assert!(c.can_pause() && c.phase == Phase::Paused);
        assert_eq!(c.shortcut(2), "");
    }
    #[test]
    fn elapsed_seconds_follow_the_recorder_without_rounding_up() {
        assert_eq!(elapsed_label(4.9), "0:04");
        assert_eq!(elapsed_label(60.), "1:00");
        assert_eq!(elapsed_label(3723.25), "1:02:03");
        let c = Controls::read(&json!({"stage":"paused","restarting":true,"saving":true}), false);
        assert!(c.saving() && !c.active() && !c.can_pause());
        assert_eq!(c.phase, Phase::Restarting);
    }
    #[test]
    fn saving_and_recovering_lock_record_controls() {
        let mut v = json!({"stage":"recording","saving":true,"savingTime":4.75});
        let c = Controls::read(&v, false);
        assert!(c.saving() && !c.active() && !c.can_pause());
        v["recovering"] = true.into();
        assert_eq!(Controls::read(&v, false).phase, Phase::Recovering);
        assert!(Controls::read(&json!({"stage":"finalizing"}), false).saving());
    }
}

impl Ui {
    pub(crate) fn hud_centered(&self) -> Option<bool> {
        match Controls::read(&self.lobby.capture, false).phase {
            Phase::Countdown(_) => Some(true),
            Phase::Starting | Phase::Recording | Phase::Paused => Some(false),
            _ => None,
        }
    }

    pub(in crate::ui) fn refresh_hud(&mut self) {
        if let Ok((v, deadline)) = crate::recording::hud::timed_status(&self.host.recorder) {
            let was_counting = self.hud_centered() == Some(true);
            self.lobby.countdown_end = deadline;
            if Controls::read(&v, false).saving() && self.pop.dialog == "confirm" {
                self.cancel()
            }
            if self.lobby.capture != v {
                self.lobby.capture = v;
                self.dirty = true
            }
            if !was_counting && self.hud_centered() == Some(true) {
                self.lobby.countdown_shown = self.effects.then(Instant::now);
            }
        }
    }
    pub(in crate::ui) fn pause_recording(&mut self) {
        let controls = Controls::read(&self.lobby.capture, false);
        if !self.hud() || self.host.smoke || !controls.can_pause() {
            return;
        }
        if let Err(e) =
            crate::recording::hud::capture_pause(&self.host.recorder, controls.phase == Phase::Recording)
        {
            self.error(&e)
        }
        self.refresh_hud();
    }
    fn draw_countdown(&mut self, b: &mut Board, seconds: u64) {
        let now = self.last;
        let state = &self.lobby;
        let alpha = if self.effects {
            let enter = state.countdown_shown.map_or(1., |at| {
                ease(now.saturating_duration_since(at).as_secs_f32() / COUNTDOWN_FADE)
            });
            let exit = state.countdown_end.map_or(1., |at| {
                ease(at.saturating_duration_since(now).as_secs_f32() / COUNTDOWN_FADE)
            });
            b.more |= enter < 1. || state.countdown_end.is_some_and(|at| at > now);
            enter * exit
        } else {
            1.
        };
        let bounds = R(0., 0., self.w, self.h);
        let group = b.k.opacity_layer(bounds, alpha);
        let opacity = b.opacity * if group.is_some() { 1. } else { alpha };
        b.k.surface(bounds.center(152., 128.), 36., Some(0x18181b), None, 0.70 * opacity);

        // Center the visible figures, compensating for DirectWrite's line-box leading.
        let digits = R(0., -5.5, self.w, self.h).center(152., 116.);
        let label = seconds.to_string();
        if alpha < 1. {
            // The panel fades only on entry and exit, outside the second changes.
            b.k.defocused_number(&label, digits, 96., true, 0xffffff, opacity, 1. - alpha);
        } else {
            let _fade = b.k.vertical_edge_fade(bounds.center(152., 104.));
            b.rolling_text("roll:countdown", digits, &label, seconds as f64, 96., true, 1, 0xffffff);
        }
        let width = b.k.text_width(&label, 96., true).ceil() + 6.;
        b.hit(bounds.center(width, 82.), "stop_capture", "", Value::Null);
        b.name("stop_capture", self.text("取消录制|Cancel recording"), access::Kind::Button);
    }
    pub(in crate::ui) fn hud_view(&mut self, b: &mut Board) {
        let v = &self.lobby.capture;
        let c = Controls::read(v, false);
        if let Phase::Countdown(seconds) = c.phase {
            self.draw_countdown(b, seconds);
            return;
        }
        let light = !b.t.dark;
        let fg = b.t.text;
        let dim = if light { 0x747380 } else { 0xaaa9b7 };
        let red = if light { 0xef3935 } else { 0xff564e };
        let center = self.h * 0.5;
        let w = self.w;
        let line = toolbar_panel(b, R(0., 0., w, self.h));
        if c.saving() {
            let title = match c.phase {
                Phase::Restarting => "正在重新录制|Restarting",
                Phase::Recovering => "正在恢复|Recovering",
                _ => "正在保存|Saving",
            };
            let status = format!("{}  {:.0} s", self.text(title), num(&v["savingTime"]));
            let width = b.k.text_width(&status, 13., true).min(w - 56.);
            let left = (26. + w - 6. - width - 28.) * 0.5;
            loader::inline(b, left + 9., center, 18., self.start.elapsed().as_secs_f32(), self.effects);
            b.txt(R(left + 27., center - 14., width + 3., 28.), &status, 13., true, 0, fg);
            return;
        }
        if self.pop.dialog == "confirm" {
            // Do not put the destructive confirmation under either opener:
            // a double click on restart or trash must never confirm it.
            let restart = self.pop.action == "restart_now";
            let title = strv(&self.pop.form["title"]);
            let confirm = if restart { "重录|Restart" } else { "删除|Delete" };
            let accept = R(28., center - 16., 58., 32.);
            b.btn(accept, "ok", "", 1);
            b.name("ok", self.text(confirm), access::Kind::Button);
            b.txt(accept, confirm, 12., true, 1, if restart { fg } else { red });
            b.txt(R(89., center - 16., 127., 32.), title, 12., true, 1, fg);
            b.btn(R(219., center - 16., 62., 32.), "cancel", "取消|Cancel", 2);
            return;
        }
        if !self.pt.focus_visible {
            b.focus = "";
        }
        let hot = if self.pt.entered.is_none() { self.pt.hover.as_str() } else { "" };
        if c.keys {
            b.k.icon("keysIcon", R(32., 1., 14., 14.), 13., dim, 1.);
            let msg = if hot == "min" { "隐藏停记|Hide = off" } else { "全部按键|All keys" };
            b.txt(R(50., 1., 74., 14.), msg, 10., false, 0, dim);
        }
        let mut hide = self
            .text("最小化到任务栏，点击 Recorduo 恢复|Minimize to the taskbar. Click Recorduo to restore.")
            .to_owned();
        if c.keys {
            hide.push_str(
                &format!("\n{}",self.text("最小化时暂停保存普通键名。|Saving ordinary key names pauses while minimized.")),
            )
        }
        if !c.shortcut(2).is_empty() {
            hide.push('\n');
            hide.push_str(c.shortcut(2))
        }
        let pause = if c.phase == Phase::Paused { "继续|Resume" } else { "暂停|Pause" };
        let stop = if c.active() { "结束录制|Finish recording" } else { "取消录制|Cancel recording" };
        let hint = match hot {
            "pause_capture" if c.can_pause() => short_hint(self.text(pause), c.shortcut(0)),
            "stop_capture" if c.active() => short_hint(self.text("结束|Finish"), c.shortcut(1)),
            "stop_capture" => self.text("取消|Cancel").to_owned(),
            "min" => short_hint(self.text("最小化|Hide"), c.shortcut(2)),
            "restart_capture" => self.text("重新录制|Restart").into(),
            "discard_capture" => self.text("删除本段|Delete take").into(),
            _ => String::new(),
        };
        if !hint.is_empty() {
            b.txt(R(132., 1., w - 148., 13.), &hint, 10., false, 2, dim)
        }
        // Hover hints never shift the targets under the pointer. Only the
        // persistent keys badge needs an extra line above the time.
        let y = if c.keys { center + 5. } else { center };
        let height = if c.keys { 38. } else { 32. };
        let item = |x: f32, width: f32| R(x, y - height * 0.5, width, height);
        let min = item(w - 34., 28.);
        let scale = touch_scale(b, min, "min", &hide);
        b.k.rect(min.center(10. * scale, 1.5 * scale), dim, 0.9, 0.75 * scale);
        let stop_button = if !c.active() {
            item(26., 224.)
        } else if c.keys {
            item(26., 103.)
        } else {
            R(26., y - 20., 103., 40.)
        };
        let stop_scale = touch_scale(b, stop_button, "stop_capture", stop);
        let x = 45.;
        let secondary = if !c.audio_warning.is_empty() {
            c.audio_warning
        } else if c.phase == Phase::Paused {
            "已暂停|Paused"
        } else {
            ""
        };
        let cy = if secondary.is_empty() { y } else { y - 7.5 };
        // Follow the acknowledged recorder state, never a pending command.
        let (_, _, paused) = b.anim("hud:paused", Some(c.phase == Phase::Paused));
        let tint = blend_rgb(red, if light { 0xb06412 } else { 0xffbc70 }, paused);
        let radius = 9. * stop_scale;
        b.k.edge(R(x - radius, cy - radius, radius * 2., radius * 2.), tint, 1., radius, 1.4);
        let half = 3.65 * stop_scale;
        b.k.rect(R(x - half, cy - half, half * 2., half * 2.), tint, 1., 1.25 * stop_scale);
        if !c.active() {
            b.txt(R(64., y - 15., 115., 30.), "正在准备录制…|Preparing…", 13.5, true, 0, fg);
            b.txt(R(184., y - 15., 65., 30.), "取消|Cancel", 12., false, 1, dim);
            return;
        }
        let time = elapsed_label(num(&v["elapsed"]));
        let size = if time.len() >= 9 { 12. } else if time.len() >= 7 { 13. } else { 16. };
        b.txt(R(57., cy - 10., 69., 20.), &time, size, true, 1, tint);
        if !secondary.is_empty() {
            let warn = if light { 0xa44802 } else { 0xffc17a };
            b.txt(
                R(27., y + 3., 101., 16.),
                secondary,
                10.5,
                false,
                1,
                if c.audio_warning.is_empty() { dim } else { warn },
            );
        }
        b.k.rect(R(131., y - 12., 0.75, 24.), line, 1., 0.);
        let p = item(136., 36.);
        let alpha = if c.can_pause() { 1. } else { 0.36 };
        let scale = if c.can_pause() { touch_scale(b, p, "pause_capture", pause) } else { 1. };
        let radius = 9. * scale;
        b.k.edge(R(p.x() - radius, y - radius, 2. * radius, 2. * radius), fg, alpha, radius, 1.4);
        if paused > 0. {
            b.k.icon_scaled("play", p, 12., scale * (10. + 2. * paused) / 12., fg, alpha * paused);
        }
        if paused < 1. {
            let height = (8. - paused * 2.) * scale;
            for dx in [-2.2, 2.2] {
                b.k.rect(R(p.x() + (dx - 1.05) * scale, y - height * 0.5, 2.1 * scale, height),
                    fg, alpha * (1. - paused), 0.65 * scale);
            }
        }
        let r = item(175., 36.);
        let scale =
            if c.can_pause() { touch_scale(b, r, "restart_capture", "重新录制|Restart recording") } else { 1. };
        b.k.icon_scaled("restartTake", r, 23., scale, fg, alpha);
        let r = item(214., 36.);
        let scale = touch_scale(b, r, "discard_capture", "删除本段录制|Delete this take");
        b.k.icon_scaled("delete", r, 23., scale, blend_rgb(fg, red, b.phase("discard_capture").0), 1.);
    }
}

fn short_hint(name: &str, shortcut: &str) -> String {
    if shortcut.is_empty() { name.into() } else { format!("{name}  {}", shortcut.replace(" + ", "+")) }
}
fn elapsed_label(seconds: f64) -> String {
    let seconds = seconds.max(0.) as u64;
    if seconds < 3600 {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    } else {
        format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
    }
}
fn touch_scale(b: &mut Board, r: R, id: &str, tip: &str) -> f32 {
    let tip = tr(tip, b.lang);
    toolbar::control(b, r, id, tip, None);
    b.icon_scale(id)
}
