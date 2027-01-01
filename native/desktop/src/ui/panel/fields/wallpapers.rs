use super::*;
use mio_scene::native::{WALLPAPERS, wallpaper_key};

impl Fields<'_, '_> {
    pub(super) fn wallpapers(&mut self) {
        const GAP: f32 = 6.;
        let slots = WALLPAPERS.len() + 1;
        let columns = (((self.w + GAP) / (30. + GAP)).floor() as usize).clamp(1, slots);
        let side = ((self.w + GAP) / columns as f32 - GAP).min(38.);
        let pitch = side + GAP;
        let (x, y) = (self.x, self.y + 4.);
        let cell = |i: usize| {
            R(
                x + (i % columns) as f32 * pitch,
                y + (i / columns) as f32 * pitch,
                side,
                side,
            )
        };
        let external = self.s["Background"] == "image";
        let current = wallpaper_key(self.s["Wallpaper"].as_str());
        for (i, (key, zh, en)) in WALLPAPERS.into_iter().enumerate() {
            let id = format!("wallpaper:{key}");
            let label = if self.b.lang.wide() { en } else { zh };
            let active = !external && current == key;
            self.b.hit(cell(i), &id, label, json!(key));
            self.b.name(&id, label, access::Kind::Choice);
            if let Some(hit) = self.b.hits.last_mut().filter(|h| h.id == id) {
                hit.checked = active;
            }
            self.wallpaper_tile(cell(i), &id, Some(key), active);
        }

        // Import and replace share one stable target, including during async decode.
        let tile = cell(WALLPAPERS.len());
        let id = "prop:scene:Import";
        let label = if external {
            "更换图片|Replace image"
        } else {
            "＋ 导入图片|＋ Import image"
        };
        self.b.hit(tile, id, label, Value::Null);
        self.b.name(id, label, access::Kind::Button);
        self.wallpaper_tile(tile, id, external.then_some("asset/scene"), external);
        let k = self.b.k;
        let (cx, cy, half, color) = if external {
            let (cx, cy) = (tile.right() - 7.5, tile.bottom() - 7.5);
            k.circle(cx, cy, 6., self.b.t.selected, 1.);
            (cx, cy, 3., self.b.t.on_accent)
        } else {
            (tile.x(), tile.y(), 6., self.b.t.text)
        };
        k.line(cx - half, cy, cx + half, cy, 1.6, color, 1.);
        k.line(cx, cy - half, cx, cy + half, 1.6, color, 1.);
        self.y = y + slots.div_ceil(columns) as f32 * pitch;
        let next = tile.right() + GAP;
        let link = if x + self.w - next >= 106. {
            R(next, tile.y() - 13., 106., 26.)
        } else {
            let row = R(x, self.y, self.w.min(106.), 26.);
            self.y += 32.;
            row
        };
        self.b.button(link, "wallpaper_site", "512 Pixels ↗", 0,
            "在浏览器中打开 512 Pixels 壁纸合集|Browse macOS wallpapers on 512 Pixels", Value::Null);
    }

    fn wallpaper_tile(&mut self, r: R, id: &str, image: Option<&str>, active: bool) {
        let (over, press, _) = self.b.anim(id, None);
        let (k, t) = (self.b.k, &self.b.t);
        k.surface(r, 6., Some(t.control), None, 1.);
        if let Some(pic) = image.and_then(|key| self.ui.images.get(key)) {
            let aspect = pic.aspect();
            let width = r.2.max(r.3 * aspect);
            k.clip(r);
            pic.show(k, r.center(width, width / aspect));
            k.pop();
            k.mask_outside(r, 6., t.panel);
        }
        k.surface(r, 6., Some(0xffffff), None, 0.12 * over);
        k.surface(r, 6., Some(0), None, 0.15 * press);
        if active || self.b.focus == id {
            k.surface(
                r.pad(-2.),
                8.,
                None,
                Some(t.selected),
                if active { 1. } else { 0.5 },
            );
        }
    }
}
