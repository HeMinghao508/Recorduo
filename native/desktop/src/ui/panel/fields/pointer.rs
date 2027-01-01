//! Cursor and keystroke inspectors. All coordinates are pre-transform DIPs.
use super::*;

const FAMILIES: [(&str, &str); 5] = [
    ("macOS", "macOS"),
    ("Tahoe", "Tahoe"),
    ("反色|Inverse", "反色 Tahoe|Inverted Tahoe"),
    ("圆点|Dot", "圆点|Dot"),
    ("Figma", "Figma"),
];
const ROLES: [&str; 10] = [
    "箭头|Arrow",
    "文字|Text",
    "手形|Hand",
    "十字|Crosshair",
    "移动|Move",
    "水平|Horizontal",
    "垂直|Vertical",
    "↖ ↘",
    "↙ ↗",
    "向上|Up",
];

impl Fields<'_, '_> {
    // Disabled switches stay visible but cannot be focused or activated.
    fn switch(&mut self, r: R, key: &str, label: &str, on: bool, enabled: bool) {
        let n = self.b.hits.len();
        let layer = (!enabled).then(|| self.b.k.opacity_layer(r.pad(-1.), 0.45));
        self.b
            .toggle(r, &format!("prop:{}:{key}", self.page), label, on);
        drop(layer);
        if !enabled {
            self.b.hits.truncate(n)
        }
    }

    pub(in crate::ui::panel) fn cursor(&mut self, clip: R) {
        let s = self.s;
        let c = &s["style"];
        let editable = flag(&s["editable"]);
        if editable {
            let row = R(self.x,self.y,self.w,28.);
            self.y+=28.;
            let wide = row.2 >= 294.;
            let title = if wide { if self.b.lang.wide(){47.}else{28.} } else { 0. };
            if wide {
                self.b.txt(
                    R(row.0, row.1, title, row.3),
                    "光标|Cursor",
                    13.,
                    true,
                    0,
                    self.b.t.text,
                )
            }
            let reset = R(row.0 + title, row.1, 44., row.3);
            self.b.btn(reset, "prop:cursor:Reset", "重置|Reset", 0);
            let captured = num(&s["assets"]) > 0.;
            let gap = if wide { 12. } else { 6. };
            let w = if self.b.lang.wide() { 106. } else { 92. };
            let left = (reset.right() + 4.).max(row.right()-2.*w-gap);
            self.switch(
                R(left, row.1, row.right() - left - w - gap, row.3),
                "Visible",
                "显示光标|Cursor",
                flag(&c["Visible"]),
                true,
            );
            self.switch(
                R(row.right() - w, row.1, w, row.3),
                "UseReal",
                "真实光标|Real cursor",
                captured && flag(&c["UseReal"]),
                captured,
            );
            if let Some(h) = self
                .b
                .hits
                .last_mut()
                .filter(|h| h.id == "prop:cursor:UseReal")
            {
                h.tip=self.ui.text("保留主样式和库中的替换图，其他工具使用录制原图。|Keep primary and library matches. Use captured images for other tools.").into();
            }
            if !captured {
                self.note("此轨迹没有录制原图。|No original cursor images.")
            }
            let family = strv(&s["family"]);
            let shadow = flag(&c["Shadow"]);
            let real = captured && flag(&c["UseReal"]);
            let original = real && flag(&c["OriginalPrimary"]);
            self.y+=5.;
            let row = self.line(58.);
            let w = (row.2 + 4.) / 5.;
            for (i, key) in crate::inspector::pointer::FAMILIES.iter().enumerate() {
                let r = R(row.0 + w * i as f32, row.1, w - 4., row.3);
                let selected = *key == family && !original;
                let id = format!("option:cursor:Style:{key}");
                let (caption, title) = FAMILIES[i];
                self.b
                    .button(r, &id, "", if selected { 5 } else { 1 }, title, json!(key));
                self.b.k.edge(
                    r,
                    if selected {
                        self.b.t.blue
                    } else {
                        self.b.t.edge
                    },
                    1.,
                    10.,
                    1.,
                );
                let cache = if *key == family {
                    "asset/role/0".to_owned()
                } else {
                    cursors::swatch(key, shadow)
                };
                if let Some(pic) = self.ui.images.get(&cache) {
                    let size = if *key == "dot" { 27f32 } else { 36f32 }.min(r.2 - 3.);
                    pic.show(
                        self.b.k,
                        R(r.x() - size / 2., r.1 + 20. - size / 2., size, size).fit(pic.aspect()),
                    );
                }
                self.b.txt(
                    R(r.0, r.1 + 39., r.2, 17.),
                    caption,
                    10.5,
                    false,
                    1,
                    if selected {
                        self.b.t.bright
                    } else {
                        self.b.t.muted
                    },
                );
            }
            self.y+=4.;
            self.cursor_library(family);
            self.number("光标大小|Cursor size", "Size", c, 0.5, 10., 0.05);
            self.number("光标运动模糊|Cursor motion blur", "Blur", c, 0., 2., 0.05);
            let optical = c["Effect"] == "optical";
            let optics_height = if optical { 2. * 60. } else { 0. };
            for (id, title, hint, span) in [
                ("clicks", "点击效果|Click effects", "", 7. + 31. + optics_height),
                ("press", "点击缩放|Click scaling", "", 7. + 2. * 60. + 23.),
                ("movement", "移动效果|Movement", "平滑与摆动|Smoothing and sway", 2. * 60.),
                ("more", "更多光标设置|More cursor settings", "", 7. + 28. * if real { 5. } else { 4. }),
            ] {
                let open = self.ui.prefs["cursor_sections"][id]
                    .as_bool()
                    .unwrap_or(false);
                self.y+=7.;
                let header = R(self.x, self.y, self.w, 36.);
                self.b.k.rect(header,self.b.t.control,self.b.opacity,8.);
                if !hint.is_empty() {
                    let x=header.0+32.+self.b.k.text_width(self.ui.text(title),13.,true);
                    self.b.txt(R(x,header.1,(header.right()-x-9.).max(0.),header.3),hint,11.,false,2,self.b.t.muted);
                }
                let amount = self
                    .b
                    .disclosure(header, &format!("fold:{id}"), title, open);
                self.y += 36.;
                if amount == 0. {
                    continue;
                }
                let start = self.y;
                let cropped = R(self.x - 2., start, self.w + 4., span * amount).intersect(clip);
                let clip_before = self.b.clip;
                self.b.k.clip(cropped);
                self.b.clip = Some(cropped);
                let first = self.b.hits.len();
                if id == "clicks" {
                    self.y+=7.;
                    self.choices(
                        "Effect",
                        &[
                            ("无光效|None", "none"),
                            ("涟漪|Ripple", "ripple"),
                            ("光晕|Halo", "halo"),
                            ("光学|Optical", "optical"),
                        ],
                    );
                    if optical {
                        self.number("光学强度|Optical intensity", "OpticalStrength", c, 0., 2., 0.01);
                        self.number("光学范围|Optical range", "OpticalRange", c, 0.25, 2., 0.01);
                    }
                } else if id == "press" {
                    self.y += 7.;
                    self.number("点击缩放幅度|Click scale", "Press", c, 0., 1., 0.01);
                    self.separator();
                    self.number(
                        "按下与弹起时长|Press and release time",
                        "PressDurationMs",
                        c,
                        60.,
                        mio_core::cursor::MAX_PRESS_DURATION_MS as f64,
                        5.,
                    );
                    if let Some(hit) = self.b.hits.last_mut().filter(|h| h.id == "slide:cursor:PressDurationMs") {
                        let total = num(&hit.meta[3]).round() as i32;
                        let down = mio_core::cursor::click_durations_ms(total).0.round() as i32;
                        hit.tip = self.ui.text("原速下按下约 {down} ms，弹起约 {up} ms。长按保持缩小，松手即弹起。|At 1×, press takes ~{down} ms and release ~{up} ms. Hold to stay small, release to recover.")
                            .replace("{down}", &down.to_string())
                            .replace("{up}", &(total - down).to_string());
                    }
                } else if id == "movement" {
                    self.number("轨迹平滑|Smoothing", "Smooth", c, 0., 1., 0.01);
                    self.number("方向摆动|Sway", "Sway", c, 0., mio_core::cursor::MAX_SWAY as f64, 0.01);
                } else {
                    self.cursor_options(c, real);
                }
                if !open {
                    self.b.hits.truncate(first)
                }
                self.b.clip = clip_before;
                self.b.k.pop();
                self.y = start + (self.y - start) * amount;
            }
        } else {
            self.note(if flag(&s["empty"]) {
                "无独立光标数据|No cursor track"
            } else {
                "光标始终隐藏|Cursor hidden throughout"
            });
            self.cursor_library(strv(&s["family"]));
        }
    }
    fn cursor_options(&mut self, c: &Value, real: bool) {
        self.y += 7.;
        self.toggle("过滤光标闪烁|Filter cursor flicker", "FilterChanges", c);
        if let Some(h) = self.b.hits.last_mut().filter(|h| h.id == "prop:cursor:FilterChanges") {
            h.tip = self.ui.text("略过移动时的短暂样式变化，保留点击和稳定停留的指针。|Skip brief icon changes while moving. Keep deliberate clicks and sustained changes.").into();
        }
        if real {
            self.toggle("主样式使用录制原图|Use recorded primary icons", "OriginalPrimary", c);
        }
        self.toggle("拖拽松手缩放|Scale on drag release", "DragReleaseScale", c);
        if let Some(h) = self.b.hits.last_mut().filter(|h| h.id == "prop:cursor:DragReleaseScale") {
            h.tip = self.ui.text("拖拽松手后，光标放大再平滑缩回原大小。|After a drag, the cursor enlarges then smoothly returns to its original size.").into();
        }
        self.toggle("打字时隐藏光标|Hide cursor while typing", "HideWhileTyping", c);
        if let Some(h) = self.b.hits.last_mut().filter(|h| h.id == "prop:cursor:HideWhileTyping") {
            h.tip = self.ui.text("打字时光标淡出，停止输入或移动鼠标时淡入。|The cursor fades out as you type and back in when you pause or move the mouse.").into();
        }
        self.toggle("循环光标|Loop cursor", "LoopCursor", c);
        if let Some(h) = self.b.hits.last_mut().filter(|h| h.id == "prop:cursor:LoopCursor") {
            h.tip = self.ui.text("片尾时，光标平滑回到首帧的位置。|At the end of the video, the cursor glides back to its first-frame position.").into();
        }
    }
    fn cursor_library(&mut self, family: &str) {
        let r = self.line(31.);
        let n=num(&self.s["assets"]) as usize;
        let name=crate::inspector::pointer::FAMILIES.iter().position(|v|*v==family)
            .map(|i|self.ui.text(FAMILIES[i].1)).unwrap_or(family);
        let tip=self.b.lang.text("查看 {name} 的全部形态和 {n} 张录制原图|Browse {name} variants and {n} captured assets")
            .replace("{n}",&n.to_string()).replace("{name}",name);
        self.b.button(
            r,
            "panel:library",
            "",
            1,
            &tip,
            Value::Null,
        );
        self.b.name("panel:library","光标库|Cursor library",access::Kind::Button);
        self.b.txt(
            R(r.0 + 7., r.1, r.2 - 154., r.3),
            "光标库 ›|Library ›",
            12.,
            false,
            0,
            self.b.t.text,
        );
        for (i, id) in [0, 1, 2, 3, 5].into_iter().enumerate() {
            let r = R(r.right() - 146. + i as f32 * 29., r.1, 28., r.3);
            if let Some(pic) = self.ui.images.get(&format!("asset/role/{id}")) {
                let size = if id == 0 && family == "dot" { 18. } else { 24. };
                pic.show(self.b.k, r.center(size, size).fit(pic.aspect()));
            }
        }
    }
    pub(in crate::ui::panel) fn gallery(&mut self) {
        let w = (self.w - 16.) / 5.;
        for (i, label) in ROLES.iter().enumerate() {
            let r = R(
                self.x + (w + 4.) * (i % 5) as f32,
                self.y + 63. * (i / 5) as f32,
                w,
                59.,
            );
            self.b.k.rect(r, self.b.t.control, 1., 9.);
            if let Some(pic) = self.ui.images.get(&format!("asset/role/{i}")) {
                let size = w.min(36.);
                pic.show(
                    self.b.k,
                    R(r.x() - size / 2., r.1 + 3., size, size).fit(pic.aspect()),
                );
            }
            self.b.txt(
                R(r.0, r.1 + 40., r.2, 16.),
                label,
                10.5,
                false,
                1,
                self.b.t.muted,
            );
        }
        self.y += 126.;
        self.heading("录制的工具光标|Captured tools")
    }
    pub(in crate::ui::panel) fn input(&mut self, clip: R, scroll: f32) -> f32 {
        let s = self.s;
        let rows = array(&s["rows"]);
        let has = !rows.is_empty();
        let all = flag(&s["all"]);
        let row = self.line(28.);
        self.switch(
            row,
            "ShowKeys",
            "显示快捷键|Show shortcuts",
            flag(&s["show"]),
            has || all,
        );
        let row = self.line(28.);
        self.switch(
            row,
            "ShowAllKeys",
            "显示所有按键|Show all keys",
            all && flag(&s["showAll"]),
            all,
        );
        if !has {
            self.note(if all {
                "仅保留了演示按键|Presentation keys only"
            } else if flag(&s["typing"]) {
                "仅记录输入时间，未记录键名|Timing only. No key names."
            } else {
                "没有按键记录|No recorded shortcuts"
            });
            return 0.;
        }
        if flag(&s["show"]) {
            let c = &s["style"];
            self.choices(
                "Animation",
                &[
                    ("消散|Drift", "dissolve"),
                    ("淡入淡出|Fade", "fade"),
                    ("灵动岛|Island", "island"),
                ],
            );
            let island = c["Animation"] == "island";
            if island {
                self.toggle("岛屿描边|Island outline", "IslandStroke", c);
                if flag(&c["IslandStroke"]) {
                    colors::shade_row(
                        self.b,
                        R(self.x, self.y, self.w, 28.),
                        "input",
                        "IslandColor",
                        strv(&c["IslandColor"]),
                    );
                    self.y += 35.;
                }
            }
            self.y+=4.;
            let row = self.line(27.);
            let position = strv(&c["Position"]);
            let label = INPUT_POSITIONS
                .iter()
                .find(|(id, _)| *id == position)
                .unwrap_or(&INPUT_POSITIONS[0])
                .1;
            self.b.label(row, "位置|Position");
            let menu_width=(self.b.k.text_width(tr(label,self.b.lang),13.,false)+38.).clamp(62.,row.2-66.);
            self.b.btn(
                R(row.right()-menu_width, row.1, menu_width, row.3),
                "input_position",
                &format!("{}   ⌄", tr(label, self.b.lang)),
                1,
            );
            if island && matches!(position, "auto" | "top") {
                self.number("顶部边距|Top margin", "IslandTopMargin", c, 0., 300., 1.)
            }
            self.number("大小|Size", "Size", c, 0.55, 2., 0.05);
            self.number("停留时间|Hold", "Hold", c, 0.2, 3., 0.05);
        }
        let top = (self.y - clip.1 + scroll).max(0.);
        let page = self.ui.screen.input_page;
        let more = flag(&s["more"]);
        self.separator();
        let r = self.line(22.);
        self.b.txt(
            r,
            "快捷键记录|Recorded shortcuts",
            13.,
            true,
            0,
            self.b.t.text,
        );
        if more || page > 0 {
            self.b.button(
                R(r.right() - 132., r.1, 28., 28.),
                if page > 0 { "event_page:prev" } else { "" },
                "‹",
                0,
                "上一页|Previous page",
                Value::Null,
            );
            self.b.button(
                R(r.right() - 28., r.1, 28., 28.),
                if more { "event_page:next" } else { "" },
                "›",
                0,
                "下一页|Next page",
                Value::Null,
            );
            self.b.txt(
                R(r.right() - 104., r.1, 76., 28.),
                &format!("{}–{}", page * 60 + 1, page * 60 + rows.len()),
                11.,
                false,
                1,
                self.b.t.muted,
            )
        } else {
            self.b
                .txt(r, &rows.len().to_string(), 12., false, 2, self.b.t.muted)
        }
        for (i, event) in rows.iter().enumerate() {
            let r = self.line(28.);
            if r.bottom() < clip.1 || r.1 > clip.bottom() {
                continue;
            }
            let name = strv(&event["label"]);
            self.b
                .button(r, &format!("key_time:{i}"), "", 1, name, Value::Null);
            let _ = self.b.k.text(
                name,
                R(r.0 + 6., r.1, r.2 - 98., r.3),
                12.,
                true,
                0,
                self.b.t.text,
                self.b.opacity,
            );
            self.b.txt(
                R(r.0, r.1, r.2 - 6., r.3),
                &clock(num(&event["at"])),
                11.,
                false,
                2,
                self.b.t.muted,
            )
        }
        top
    }
}
