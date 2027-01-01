use super::*;

struct Inset<'a> {
    exists: bool,
    visible: bool,
    replacement: Option<(&'a str, &'static str)>,
    reset: &'static str,
}

fn inset_state(s: &Value) -> Inset<'_> {
    let exists = flag(&s["exists"]);
    let original = flag(&s["original"]);
    Inset {
        exists,
        visible: exists && flag(&s["visible"]),
        replacement: s["replacement"].as_str().map(|path| {
            (
                path,
                if original {
                    "恢复原摄像头|Restore original"
                } else {
                    "移除小窗|Remove inset"
                },
            )
        }),
        reset: if original {
            "恢复录制时的位置和大小|Restore recorded position and size"
        } else {
            "恢复默认位置和大小|Reset position and size"
        },
    }
}

impl Fields<'_, '_> {
    fn inset_tip(&mut self, id: &str, tip: &str) {
        if let Some(hit) = self.b.hits.last_mut().filter(|h| h.id == id) {
            hit.tip = tr(tip, self.b.lang).into();
        }
    }

    pub fn clip_layout(&mut self) {
        let s = self.s;
        let mode = strv(&s["clipMode"]);
        self.y += 3.;
        let row = self.line(28.);
        let source = flag(&s["clipCamera"]);
        let action = if source {
            "跟随全局|Use global"
        } else {
            "添加画面|Add source"
        };
        let width =
            (self.b.k.text_width(self.b.lang.text(action), 13., true) + 20.).min(row.2 * 0.53);
        self.b.txt(
            R(row.0, row.1, row.2 - width - 5., row.3),
            "本段摄像头|Clip camera",
            13.,
            true,
            0,
            self.b.t.text,
        );
        let button = R(row.right() - width, row.1, width, row.3);
        if !source {
            self.b.button(
                button,
                "panel:inset",
                action,
                1,
                "选择图片或视频作为摄像头小窗。|Choose an image or video for the inset.",
                Value::Null,
            );
            return;
        }
        self.b.button(
            button,
            "prop:video:ClipMode",
            action,
            if mode == "Inherit" { 5 } else { 1 },
            "本段使用全局摄像头设置|Use project camera settings for this clip",
            json!("Inherit"),
        );

        let modes = crate::ui::panel::CLIP_CAMERA_MODES;
        let corner = s["clipCorner"].as_i64().unwrap_or(-1);
        let row = self.line(54.);
        let step = (row.2 + 5.) / modes.len() as f32;
        let font = modes.iter().fold(11.5_f32, |size, &(_, label)| {
            let width = self.b.k.text_width(self.b.lang.text(label), 11.5, true);
            size.min((11.5 * (step - 11.) / width.max(1.)).max(9.))
        });
        for (i, (key, label)) in modes.into_iter().enumerate() {
            let tile = R(row.0 + i as f32 * step, row.1, step - 5., row.3);
            let id = format!("option:video:ClipMode:{key}");
            let active = mode == key;
            self.b
                .button(tile, &id, "", if active { 5 } else { 1 }, label, json!(key));
            let (_, press, on) = self.b.phase(&id);
            let opacity = self.b.opacity * (1. - 0.32 * press);
            let t = self.b.t;
            let ink = blend_rgb(t.muted, t.bright, on);
            if on > 0. {
                self.b.k.edge(tile.pad(0.5), t.blue, opacity * on, 6., 1.);
            }
            let frame = R(tile.x() - 13., tile.1 + 9., 26., 16.);
            self.b.k.edge(frame, ink, opacity, 3., 1.3);
            let area = frame.pad(1.5);
            let camera = match key {
                "Fullscreen" => Some(area),
                "Overlay" => Some(R(
                    if matches!(corner, 0 | 2) {
                        area.0 + 1.
                    } else {
                        area.right() - 8.
                    },
                    if matches!(corner, 0 | 1) {
                        area.1 + 1.
                    } else {
                        area.1 + 6.
                    },
                    7.,
                    6.,
                )),
                _ => None,
            };
            if let Some(area) = camera {
                self.b.k.rect(area, ink, opacity, 1.5);
            }
            self.b.txt(
                R(tile.0 + 2., tile.1 + 29., tile.2 - 4., 19.),
                label,
                font,
                active,
                1,
                blend_rgb(t.text, t.bright, on),
            );
        }
        if mode == "Overlay" {
            if corner == -1 {
                self.note("自定义位置|Custom position");
            }
            self.choices(
                "ClipCorner",
                &[
                    ("左上|Top left", "0"),
                    ("右上|Top right", "1"),
                    ("左下|Lower left", "2"),
                    ("右下|Lower right", "3"),
                ],
            );
            self.number("小窗大小|Size", "ClipSize", s, 0.15, 0.65, 0.01);
            self.number("小窗边距|Edge margin", "ClipMargin", s, 0., 160., 1.);
            self.number("小窗圆角|Corner radius", "ClipRadius", s, 0., 1., 0.01);
        }
        self.y += 4.;
    }

    pub fn inset(&mut self) {
        let s = self.s;
        let inset = inset_state(s);
        if inset.exists {
            self.toggle("显示摄像头|Show webcam", "Visible", s);
            self.y+=4.;
        }
        let row = self.line(28.);
        let cell = if self.b.lang.wide() { 82. } else { 71. };
        self.b.label(
            R(row.0, row.1, row.2 - 2. * cell - 6., row.3),
            if inset.exists {
                "替换画面|Replace"
            } else {
                "添加小窗|Add inset"
            },
        );
        self.b.button(R(row.right()-2.*cell+6.,row.1,cell-6.,row.3),"prop:inset:Image","\u{eb9f}图片|Image",1,
            "选择本地图片，最大 64 MiB、4000 万像素。|Choose a local image up to 64 MiB and 40 megapixels.",Value::Null);
        self.b.button(R(row.right()-cell+6.,row.1,cell-6.,row.3),"prop:inset:Video","\u{e8b2}视频|Video",1,
            "仅使用画面，随录屏剪辑，时长不足时循环。|Video only. Follows screen edits and loops if shorter.",Value::Null);
        if let Some((path, action)) = inset.replacement {
            let row = self.line(28.);
            let name = std::path::Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(path);
            let w = if self.b.lang.wide() { 114. } else { 98. };
            self.b.sub(R(row.0, row.1, row.2 - w - 6., row.3), name);
            self.b.button(
                R(row.right() - w, row.1, w, row.3),
                "prop:inset:Restore",
                action,
                1,
                path,
                Value::Null,
            );
        }
        if !inset.exists {
            self.note("选择图片或视频作为摄像头小窗。|Choose an image or video for the inset.");
        }
        if !inset.visible {
            return;
        }
        self.y += 9.;
        self.choices(
            "Corner",
            &[
                ("左上|Top left", "0"),
                ("右上|Top right", "1"),
                ("左下|Lower left", "2"),
                ("右下|Lower right", "3"),
            ],
        );
        self.note("在画面中拖动小窗，可固定在任意位置。|Drag the inset to pin it anywhere.");
        self.number("小窗大小|Size", "Size", s, 0.15, 0.65, 0.01);
        self.number("小窗边距|Edge margin", "Margin", s, 0., 160., 1.);
        self.inset_tip("slide:inset:Margin","按画布短边 1080 像素换算，设为 0 即可贴边。|Scaled from a 1080 px short edge. Set to 0 for flush edges.");
        self.number("小窗圆角|Corner radius", "Roundness", s, 0., 1., 0.01);
        self.inset_tip(
            "slide:inset:Roundness",
            "拉满为圆形|Set to 100% for a circle",
        );
        self.border();
        self.toggle("水平镜像|Mirror horizontally", "Mirror", s);
        if flag(&s["pointer"]) {
            self.toggle("智能避让光标|Avoid cursor", "AvoidCursor", s);
            self.inset_tip("prop:inset:AvoidCursor","录制的光标靠近时小窗放大并模糊淡出，离开后恢复。|The inset enlarges, blurs and fades as the recorded cursor approaches. It returns when the cursor leaves.");
        }
        self.number("画面放大时缩小|Shrink on zoom", "Shrink", s, 0., 0.8, 0.01);
        self.number("运动模糊|Motion blur", "Blur", s, 0., 2., 0.05);
        self.shadow(true);
        self.action("prop:inset:Reset", inset.reset, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_inset_can_restore_media_without_offering_appearance_edits() {
        let state = inset_state(&Value::Null);
        assert!(!state.visible && !state.exists && state.replacement.is_none());
        let media =
            json!({"exists":true,"replacement":"sample.png","original":true,"visible":false});
        let recorded = inset_state(&media);
        assert!(recorded.exists && !recorded.visible);
        assert_eq!(
            recorded.replacement,
            Some(("sample.png", "恢复原摄像头|Restore original"))
        );
        let only =
            json!({"exists":true,"replacement":"sample.mp4","original":false,"visible":true});
        let external = inset_state(&only);
        assert!(external.visible);
        assert_eq!(
            external.replacement,
            Some(("sample.mp4", "移除小窗|Remove inset"))
        );
        assert_ne!(recorded.reset, external.reset);
    }
}
