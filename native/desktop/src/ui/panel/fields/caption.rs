use super::*;
use crate::captions::style::PRESETS;

impl Fields<'_, '_> {
    pub(super) fn caption_list(&mut self) {
        let cues = &self.ui.screen.caption_list;
        if cues.total == 0 {
            return;
        }
        self.heading(&format!(
            "{} · {}",
            tr("字幕|Captions", self.b.lang),
            cues.total
        ));

        // Only lay out the part inside the scroll viewport, even for long transcripts.
        const STEP: f32 = 32.;
        let top = self.y;
        self.y += STEP * cues.total as f32;
        let clip = self.b.clip.unwrap_or(R(self.x, top, self.w, self.y - top));
        let first = (((clip.1 - top) / STEP).floor() as usize).min(cues.total);
        let end = (((clip.bottom() - top) / STEP).ceil() as usize).min(cues.total);
        let time_width = clock(cues.latest).len() as f32 * 7. + 9.;
        let selected = self.ui.item();
        let b = &mut self.b;
        for row in first..end {
            let layer = &self.ui.screen.doc["layers"][cues.ordered[row]];
            let i = num(&layer["index"]) as usize;
            let active = selected == (2, i);
            let area = R(self.x, top + STEP * row as f32, self.w, STEP - 4.);
            let time = R(area.0, area.1, time_width, area.3);
            let body = R(time.right(), area.1, area.2 - time_width, area.3);
            let seek = format!("reveal_caption:{i}");
            let edit = format!("caption:{i}");
            let stamp = clock(num(&layer["start"]));
            let label = strv(&layer["label"]);
            // The action reads the full, unmodified cue by index. This is only
            // the bounded, single-line summary; never translate user text.
            let line = label[..label.floor_char_boundary(480)].replace(['\r', '\n'], " ");
            b.hit(time, &seek, &stamp, Value::Null);
            b.name(&seek, &stamp, access::Kind::Button);
            b.hit(body, &edit, "编辑字幕文字|Edit caption text", Value::Null);
            b.name(&edit, &line, access::Kind::Button);
            let (seek_hot, seek_press, on) = b.anim(&seek, Some(active));
            let (edit_hot, edit_press, _) = b.anim(&edit, None);
            let hover = seek_hot.max(edit_hot);
            let press = seek_press.max(edit_press);
            let surface = blend_rgb(b.t.control, b.t.tint, on);
            b.k.rect(
                area,
                surface,
                b.opacity * on.max(hover * 0.7).max(press),
                6.,
            );
            let accent = blend_rgb(b.t.muted, b.t.bright, on.max(seek_hot));
            b.txt(
                R(time.0 + 5., time.1, time.2 - 5., time.3),
                &stamp,
                12.,
                false,
                0,
                accent,
            );
            let ink = blend_rgb(b.t.text, b.t.bright, edit_hot);
            let _ = b.k.text(
                &line,
                R(body.0, body.1, body.2 - 5., body.3),
                13.,
                false,
                0,
                ink,
                b.opacity,
            );
            if b.focus == seek || b.focus == edit {
                let target = if b.focus == seek { time } else { body };
                b.k.edge(target, b.t.blue, b.opacity, 6., 1.5);
            }
        }
    }

    pub(super) fn caption_cards(&mut self) {
        let row = self.line(38.);
        let step = (row.2 + 6.) / PRESETS.len() as f32;
        let b = &mut self.b;
        let size = if PRESETS
            .iter()
            .any(|p| b.k.text_width(tr(p.title, b.lang), 13., true) > step - 22.)
        {
            11.5
        } else {
            13.
        };
        for (i, preset) in PRESETS.iter().enumerate() {
            let tile = R(row.0 + step * i as f32, row.1, step - 6., row.3);
            let id = format!("option:caption:Style:{}", preset.id);
            let active = self.s["Style"] == preset.id;
            b.hit(tile, &id, preset.title, json!(preset.id));
            b.name(&id, preset.title, access::Kind::Choice);
            if let Some(hit) = b.hits.last_mut().filter(|h| h.id == id) {
                hit.checked = active;
            }

            // The localized name is the preview. Keep a common baseline and
            // enough contrast for white letters even in the light theme.
            let (hover, press, on) = b.anim(&id, Some(active));
            let frame = tile.pad(1. + press);
            let tone = if b.t.dark { b.t.control } else { 0x62636a };
            let surface = blend_rgb(tone, b.t.blue, 0.16 * on + 0.09 * hover);
            b.k.rect(frame, surface, b.opacity, 8.);
            let title = tr(preset.title, b.lang);
            let width = (b.k.text_width(title, size, true) + 16.).min(tile.2 - 8.);
            let sample = tile.center(width, 23.);
            if preset.opacity > 0. {
                b.k.rect(sample, preset.fill, b.opacity * preset.opacity as f32, 6.);
            }
            b.txt(sample, preset.title, size, true, 1, preset.ink);
            let highlight = if b.focus == id {
                1.
            } else {
                on.max(hover * 0.48)
            };
            if highlight > 0. {
                b.k.edge(frame, b.t.blue, b.opacity * highlight, 8., 1.5);
            }
        }
    }
}
