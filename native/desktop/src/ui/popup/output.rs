//! Export settings and progress use the editor snapshot, independent of preview resolution.
use super::*;

fn choices(b: &mut Board, row: R, field: &str, selected: &Value, items: &[(&str, Value)]) {
    let width = row.2 / items.len() as f32;
    let band = row.center(row.2, (row.3 - 4.).min(24.));
    b.k.button_fill(band, b.t.control, b.opacity);
    for (i, (title, value)) in items.iter().enumerate() {
        let id = format!(
            "out_set:{field}:{}",
            value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string())
        );
        let r = R(row.0 + i as f32 * width, row.1 + 2., width, row.3 - 4.);
        let on = selected == value;
        b.button(r, &id, "", if on { 2 } else { 0 }, "", value.clone());
        b.name(&id, title, access::Kind::Choice);
        if let Some(h) = b.hits.last_mut().filter(|h| h.id == id) {
            h.checked = on;
        }
        b.txt(
            r,
            title,
            if band.3 < 20. { 12. } else { 13. },
            false,
            1,
            blend_rgb(b.t.text, b.t.on_accent, b.phase(&id).2),
        );
    }
}

const FORMAT: &str = "格式|Format";
const RESOLUTION: &str = "分辨率|Resolution";
const RATE: &str = "帧率|Frame rate";
const QUALITY: &str = "画质|Quality";

fn duration_label(seconds: u64) -> String {
    if seconds < 3600 {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    } else {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    }
}

fn phase_label(stage: &str) -> &'static str {
    match stage {
        "audio" => "正在处理音频|Processing audio",
        "encoding" => "正在准备编码器|Preparing encoder",
        "rendering" => "正在渲染画面|Rendering video",
        "finalizing" => "正在写入文件|Finalizing file",
        "cancelling" => "正在取消…|Cancelling…",
        "preparing" => "正在准备导出|Preparing export",
        _ => "正在处理|Processing",
    }
}

fn encoding(v: &Value, lang: Locale) -> String {
    let encoder = match strv(&v["encoder"]) {
        "h264_nvenc_d3d11" | "h264_nvenc" => "NVIDIA NVENC",
        "h264_qsv" => "Intel Quick Sync",
        "h264_amf" => "AMD AMF",
        "libx264" => "H.264 · x264",
        "gif" => "GIF",
        _ => "",
    };
    let quality = tr(
        match strv(&v["quality"]) {
            "small" => "小体积|Compact",
            "standard" => "标准|Standard",
            "high" => "高画质|High",
            _ => "",
        },
        lang,
    );
    match (encoder, quality) {
        ("", "") => String::new(),
        ("", q) => format!("{} · {q}", tr(QUALITY, lang)),
        (codec, "") => codec.to_string(),
        (codec, q) => format!("{codec}   ·   {q}"),
    }
}

fn parameters(b: &mut Board, r: R, dimensions: (u32, u32), v: &Value) {
    let (ow, oh) = dimensions;
    let fps = num(&v["fps"]);
    let format = strv(&v["format"]).to_ascii_uppercase();
    let dimensions = format!("{ow} × {oh}");
    let fps_label = format!("{fps:.0} fps");
    let band = R(r.0 + 20., r.1 + 61., r.2 - 40., 64.);
    b.k.rect(band, b.t.control, 0.47 * b.opacity, 10.);
    let cuts = [0., 0.46, 0.75, 1.];
    for (i, (label, text, id, number)) in [
        (
            RESOLUTION,
            dimensions.as_str(),
            "export:dimensions",
            ow.min(oh) as f64,
        ),
        (RATE, fps_label.as_str(), "export:rate", fps),
        (FORMAT, format.as_str(), "", 0.),
    ]
    .into_iter()
    .enumerate()
    {
        let left = band.0 + (band.2 * cuts[i]).round();
        let width = (band.2 * cuts[i + 1]).round() - (left - band.0);
        if i > 0 {
            b.k.rect(
                R(left, band.1 + 14., 1., 36.),
                b.t.muted,
                0.19 * b.opacity,
                0.5,
            );
        }
        b.txt(
            R(left, band.1 + 7., width, 17.),
            label,
            11.5,
            false,
            1,
            b.t.muted,
        );
        let area = R(left + 3., band.1 + 24., width - 6., 32.);
        if id.is_empty() {
            b.txt(area, text, 18., true, 1, b.t.blue);
        } else {
            let size = if b.k.text_width(text, 19., true) > area.2 - 8. {
                16.
            } else {
                19.
            };
            b.rolling_text(id, area, text, number, size, true, 1, b.t.text);
        }
    }
    if access::listening() {
        let text = format!("{dimensions}   ·   {fps_label}   ·   {format}");
        b.hit(band, "export_summary", "", Value::Null);
        b.name("export_summary", &text, access::Kind::Text);
    }
}

impl Ui {
    fn export_captions_available(&self) -> bool {
        array(&self.screen.doc["layers"])
            .iter()
            .any(|l| l["kind"] == "caption")
    }

    pub(super) fn export_height(&self) -> f32 {
        let f = &self.pop.form;
        let mp4 = f["format"] == "mp4";
        let switches = usize::from(self.export_captions_available())
            + usize::from(mp4)
            + usize::from(mp4 && flag(&f["hardware"]));
        let choices = if mp4 { 4. } else { 3. };
        137. + choices * 41.
            + if switches > 0 {
                16. + switches as f32 * 30.
            } else {
                0.
            }
            + 68.
    }

    pub(super) fn export_settings(&self, b: &mut Board, r: R) {
        let f = &self.pop.form;
        let gif = f["format"] == "gif";
        let x = r.0 + 20.;
        let w = r.2 - 40.;
        let output = mio_core::clock::output_size(
            num(&self.screen.doc["aspect"]),
            num(&f["shortEdge"]) as u32,
        );
        parameters(b, r, output, f);
        let scale = ((r.3 - 205.) / (self.export_height() - 205.)).clamp(0.65, 1.);
        let mut y = r.1 + 137.;
        let heading = [FORMAT, RESOLUTION, RATE, QUALITY]
            .map(|s| b.k.text_width(tr(s, b.lang), 13., false))
            .into_iter()
            .fold(64., f32::max)
            .ceil()
            + 10.;
        let mut row = |b: &mut Board, label: &str, field: &str, items: &[(&str, Value)]| {
            let h = 41. * scale;
            b.label(R(x, y, heading - 4., h), label);
            let rect = R(x + heading, y, w - heading, h);
            choices(b, rect.center(rect.2, h.min(32.)), field, &f[field], items);
            y += h;
        };
        row(
            b,
            FORMAT,
            "format",
            &[("MP4", json!("mp4")), ("GIF", json!("gif"))],
        );
        let mut numbers = |label: &str, field: &str, values: &[u32], suffix: &str| {
            let labels = values
                .iter()
                .map(|v| format!("{v}{suffix}"))
                .collect::<Vec<_>>();
            let options = labels
                .iter()
                .zip(values)
                .map(|(name, value)| (name.as_str(), json!(value)))
                .collect::<Vec<_>>();
            row(b, label, field, &options);
        };
        numbers(
            RESOLUTION,
            "shortEdge",
            if gif {
                &[360, 480, 720, 1080]
            } else {
                &[720, 1080, 1440, 2160]
            },
            "p",
        );
        numbers(
            RATE,
            "fps",
            if gif {
                &[10, 12, 15, 20, 24]
            } else {
                &[24, 25, 30, 50, 60]
            },
            " fps",
        );
        if !gif {
            row(
                b,
                QUALITY,
                "quality",
                &[
                    ("小体积|Compact", json!("small")),
                    ("标准|Standard", json!("standard")),
                    ("高画质|High", json!("high")),
                ],
            );
        }
        if !gif || self.export_captions_available() {
            b.divider(x, y + 8. * scale, w);
            y += 16. * scale;
        }
        for (show, field, label) in [
            (!gif, "hardware", "优先硬件编码|Prefer hardware encoding"),
            (!gif && f["hardware"] == true, "nvenc", "NVIDIA NVENC"),
            (
                self.export_captions_available(),
                "captions",
                "烧录字幕|Burn captions",
            ),
        ] {
            if show {
                b.toggle(
                    R(x, y, w, 30. * scale),
                    &format!("export:{field}"),
                    label,
                    flag(&f[field]),
                );
                y += 30. * scale;
            }
        }
        let bottom = r.bottom() - 52.;
        b.divider(x, bottom - 12. * scale, w);
        let seconds = self.duration().max(0.) as u64;
        let length = duration_label(seconds);
        let title = self.text("选择位置并导出|Export to…");
        let width = b.k.text_width(title, 13., true).ceil() + 49.;
        let button = R(r.right() - 20. - width, bottom, width, 32.);
        let duration = tr("视频时长|Duration", b.lang);
        b.sub(
            R(x, bottom, w - width - 8., 32.),
            &format!("{duration}   {length}"),
        );
        b.btn(button, "ok", "", 2);
        b.name("ok", title, access::Kind::Button);
        let scale = b.icon_scale("ok");
        b.k.icon_scaled("export", R(button.0 + 11., bottom, 17., 32.), 18., scale, b.t.on_accent, b.opacity);
        b.txt(
            R(button.0 + 34., bottom, width - 45., 32.),
            title,
            13.,
            true,
            0,
            b.t.on_accent,
        );
    }

    fn progress_summary_height(&self) -> f32 {
        let v = &self.screen.exporting;
        if v["width"].is_number()
            && v["height"].is_number()
            && v["fps"].is_number()
            && v["format"].is_string()
        {
            80.
        } else {
            0.
        }
    }

    pub(super) fn progress_dialog(&self) -> (&'static str, f32, f32) {
        let v = &self.screen.exporting;
        let title = match strv(&v["state"]) {
            "done" => "导出完成|Export complete",
            "cancelled" => "已取消导出|Export cancelled",
            "error" => "导出失败|Export failed",
            _ if flag(&self.pop.form["cancelling"]) || v["stage"] == "cancelling" => {
                "正在取消…|Cancelling…"
            }
            _ => "正在导出|Exporting",
        };
        let height = if v["state"] == "done" || v["state"] == "error" {
            240.
        } else {
            172.
        };
        (title, 440., height + self.progress_summary_height())
    }

    pub(super) fn export_activity(&self, b: &mut Board, r: R) {
        let v = &self.screen.exporting;
        let state = strv(&v["state"]);
        let running = matches!(state, "running" | "starting");
        let stopping =
            running && (flag(&self.pop.form["cancelling"]) || v["stage"] == "cancelling");
        let x = r.0 + 20.;
        let w = r.2 - 40.;
        let bottom = r.bottom() - 48.;
        let percent = if state == "done" {
            100.
        } else {
            (num(&v["progress"]).clamp(0., 1.) * 100.).round().min(99.)
        };
        let percent_label = format!("{percent:.0}%");
        let title = tr(self.progress_dialog().0, b.lang);
        let metadata = encoding(v, b.lang);
        let stage = if stopping {
            "正在取消…|Cancelling…"
        } else {
            phase_label(strv(&v["stage"]))
        };
        let time = v["elapsedMs"].as_u64().map(|ms| ms / 1000);
        let failed = state == "error";
        let accent = if failed {
            b.t.red
        } else if stopping || state == "cancelled" {
            b.t.muted
        } else {
            b.t.blue
        };
        b.rolling_text(
            "export:percent",
            R(r.right() - 126., r.1 + 13., 106., 42.),
            &percent_label,
            percent,
            27.,
            true,
            2,
            accent,
        );
        let summary = self.progress_summary_height();
        if summary > 0. {
            parameters(b, r, (num(&v["width"]) as u32, num(&v["height"]) as u32), v);
        }
        let meter = r.1 + 66. + summary;
        let pending = export_progress(
            b,
            R(x, meter, w, 28.),
            v,
            stopping,
            self.effects,
            self.start.elapsed().as_secs_f32(),
        );
        let row_y = meter + 19.;
        let pad = if pending { 27. } else { 0. };
        let mut space = w - pad;
        if let Some(seconds) = time {
            let value = duration_label(seconds);
            let digits =
                b.k.text_width(
                    if seconds < 3600 {
                        "88:88"
                    } else if seconds < 36000 {
                        "8:88:88"
                    } else {
                        "888:88:88"
                    },
                    16.,
                    true,
                )
                .ceil()
                    + 6.;
            let label = tr("已用时间|Elapsed", b.lang);
            let label_width = b.k.text_width(label, 12., false).ceil() + 4.;
            let right = x + w - digits;
            b.rolling_text(
                "export:elapsed",
                R(right, row_y, digits, 28.),
                &value,
                seconds as f64,
                16.,
                true,
                2,
                b.t.text,
            );
            b.sub(R(right - label_width - 4., row_y, label_width, 28.), label);
            space -= digits + label_width + 16.;
        }
        let phase = if running {
            tr(stage, b.lang)
        } else {
            metadata.as_str()
        };
        b.txt(
            R(x + pad, row_y, space, 28.),
            phase,
            if running { 14. } else { 12. },
            running,
            0,
            if running { b.t.text } else { b.t.muted },
        );
        if access::listening() {
            let mut text = if running && !stopping {
                format!("{title} {percent_label}")
            } else {
                title.to_string()
            };
            if running && !stopping && v["stage"].is_string() {
                text.push_str(" · ");
                text.push_str(phase)
            }
            if let Some(seconds) = time {
                text.push_str(&format!(
                    " · {} {}",
                    tr("已用时间|Elapsed", b.lang),
                    duration_label(seconds)
                ));
            }
            b.hit(R(x, row_y, w, 28.), "export_status", "", Value::Null);
            b.name("export_status", &text, access::Kind::Status);
        }
        if running {
            b.sub(R(x, bottom, w - 90., 28.), &metadata);
            if !stopping {
                b.btn(R(r.right() - 98., bottom, 78., 28.), "ok", "取消|Cancel", 1);
            }
            return;
        }
        let detail = v["error"].as_str().unwrap_or(strv(&v["path"]));
        if matches!(state, "done" | "error") && !detail.is_empty() {
            b.divider(x, meter + 55., w);
            let dy = meter + 64.;
            let lines = detail
                .lines()
                .flat_map(|s| path_lines(s, w - 6.))
                .collect::<Vec<_>>();
            let pages = lines.len().div_ceil(3).max(1);
            let page = self.pop.page.min(pages - 1);
            let visible = &lines[page * 3..((page + 1) * 3).min(lines.len())];
            if access::listening() {
                let text = visible.join("");
                b.hit(R(x, dy, w, 51.), "export_detail", "", Value::Null);
                b.name("export_detail", &text, access::Kind::Text);
            }
            for (i, line) in visible.iter().enumerate() {
                b.sub(R(x, dy + i as f32 * 17., w, 17.), line)
            }
            if pages > 1 {
                b.button(
                    R(x, bottom, 28., 28.),
                    if page > 0 { "path_back" } else { "" },
                    "‹",
                    1,
                    detail,
                    Value::Null,
                );
                b.sub(
                    R(x + 36., bottom, 72., 28.),
                    &format!("{} / {pages}", page + 1),
                );
                b.button(
                    R(x + 108., bottom, 28., 28.),
                    if page + 1 < pages { "path_next" } else { "" },
                    "›",
                    1,
                    detail,
                    Value::Null,
                );
            }
        }
        if state == "done" && v["path"].is_string() {
            let reveal = "打开文件夹|Show in folder";
            let done = "完成|Done";
            let reveal_width =
                (b.k.text_width(tr(reveal, b.lang), 13., true) + 22.).clamp(116., 180.);
            let done_width = (b.k.text_width(tr(done, b.lang), 13., true) + 18.)
                .clamp(68., (w - 144. - reveal_width).max(68.));
            b.btn(
                R(
                    x + w - reveal_width - done_width - 8.,
                    bottom,
                    done_width,
                    28.,
                ),
                "cancel",
                done,
                1,
            );
            b.btn(
                R(x + w - reveal_width, bottom, reveal_width, 28.),
                "ok",
                reveal,
                2,
            );
        } else {
            b.btn(R(r.right() - 88., bottom, 68., 28.), "ok", "关闭|Close", 2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_readout_duration_and_encoder_do_not_guess_device() {
        assert_eq!(duration_label(0), "00:00");
        assert_eq!(duration_label(3599), "59:59");
        assert_eq!(duration_label(3600), "1:00:00");
        assert_eq!(duration_label(366123), "101:42:03");
        assert_eq!(
            encoding(&json!({"quality":"high","hardware":true}), true.into()),
            "Quality · High"
        );
        assert_eq!(
            encoding(&json!({"quality":"high","encoder":"libx264"}), true.into()),
            "H.264 · x264   ·   High"
        );
        assert_eq!(encoding(&json!({"encoder":"gif"}), true.into()), "GIF");
    }
}
