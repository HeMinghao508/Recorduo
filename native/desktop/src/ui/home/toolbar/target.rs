//! The selected window owns this badge. No desktop enumeration or icon I/O
//! runs in the paint path, and only one request may be in flight.
use super::*;

type Key = (isize, u32, u32); // HWND, process, physical icon size

#[derive(Default)]
pub(in crate::ui) struct WindowBadge {
    key: Option<Key>,
    image: Option<Picture>,
    pending: bool,
    checked: Option<Instant>,
}

fn key(args: &Value) -> Option<Key> {
    serde_json::from_value(args["key"].clone()).ok()
}

// This worker reads only a foreign window's caption and icon. A title can
// contain punctuation used by the translation table, so keep it as data.
pub(in crate::ui) fn read_window_badge(args: &Value, bytes: &mut Vec<u8>) -> Value {
    let Some((handle, owner, side)) = key(args) else { return Value::Null };
    let hwnd = handle as HWND;
    let mut pid = 0;
    if hwnd.is_null() || owner == 0 || owner == std::process::id()
        || unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } == 0 || pid != owner {
        return Value::Null;
    }
    let len = unsafe { GetWindowTextLengthW(hwnd) }.clamp(0, 32767);
    let mut buf = vec![0; len as usize + 1];
    let count = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1) }.max(0);
    let name = String::from_utf16_lossy(&buf[..count as usize]);
    if args["icon"] == true || (!name.is_empty() && name != strv(&args["name"])) {
        *bytes = window_icon::read(handle, owner, side).unwrap_or_default();
    }
    if unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } == 0 || pid != owner {
        return Value::Null;
    }
    Value::String(name)
}

impl Ui {
    fn window_key(&self) -> Option<Key> {
        let source = &self.lobby.sources.get(self.lobby.source)?["source"];
        if source["kind"] != "window" { return None; }
        let side = (20. * self.dpi).round().clamp(16., 128.) as u32;
        Some((source["handle"].as_i64()? as isize, source["owner"].as_u64()?.try_into().ok()?, side))
    }

    pub(in crate::ui) fn sync_window_badge(&mut self) {
        let current = self.window_key();
        let badge = &mut self.lobby.window_badge;
        if current != badge.key {
            badge.key = current;
            badge.image = None;
            badge.checked = None;
            self.dirty = true;
        }
        let Some(key) = current else { return };
        if badge.pending || badge.checked.is_some_and(|t| t.elapsed() < Duration::from_millis(900)) {
            return;
        }
        let args = json!({
            "key":key, "icon":badge.checked.is_none(),
            "name":self.lobby.sources[self.lobby.source]["name"],
        });
        self.lobby.window_badge.pending = self.try_submit("window_badge", args, false);
    }

    pub(in crate::ui) fn finish_window_badge(&mut self, args: &Value, value: Value, bytes: Vec<u8>) {
        self.lobby.window_badge.pending = false;
        let Some(k) = key(args) else { return };
        if self.window_key() != Some(k) || self.lobby.window_badge.key != Some(k) { return; }
        let l = &mut self.lobby;
        let badge = &mut l.window_badge;
        badge.checked = Some(Instant::now());
        let Some(title) = value.as_str() else {
            // Never switch to a display just because a recording window closed.
            l.source = usize::MAX;
            badge.image = None;
            self.dirty = true;
            return;
        };
        if !title.trim().is_empty() && l.sources[l.source]["name"] != title {
            l.sources[l.source]["name"] = value;
            self.dirty = true;
        }
        if bytes.len() == (k.2 * k.2 * 4) as usize && !bytes.is_empty()
            && badge.image.as_ref().is_none_or(|p| p.pixels() != bytes) {
            badge.image = Some(Picture::new((k.2, k.2, bytes)));
            self.dirty = true;
        }
    }

    #[cfg(test)]
    pub(crate) fn proof_selected_window(&mut self, target: &mio_capture::source::Target) {
        assert!(self.host.smoke);
        self.start_toolbar();
        self.prefs["theme"] = json!("dark");
        self.effects = false;
        let (w,h) = (Self::TOOLBAR_WIDTH as u32 * 2, Self::TOOLBAR_HEIGHT as u32 * 2);
        self.resize(w,h,2.);
        let screen = json!({"name":"Display 1", "source":{"kind":"display"}});
        self.refresh_sources(&json!([screen,target]));
        self.lobby.sources[1]["name"] = json!("Old title");
        self.run_action("device:source",json!(1));
        self.sync_window_badge();
        assert!(self.lobby.window_badge.pending && !self.busy);
        while self.lobby.window_badge.pending {
            self.finish(self.jobs.rx.recv_timeout(Duration::from_secs(2)).unwrap());
        }
        assert_eq!(self.lobby.sources[1]["name"],target.name);
        let icon = self.lobby.window_badge.image.as_ref().expect("class icon");
        assert_eq!(icon.dimensions(),(40,40));
        assert!(icon.pixels().chunks_exact(4).all(|p| p[..3].iter().all(|&c| c <= p[3])));
        let raster = crate::ui::Raster::new(w,h);
        let pixels = raster.ink_frame(2.,|ink| { self.draw(ink,false); });
        assert!(self.hit(92.,27.).unwrap().tip.contains(&target.name));
        if let Some(folder) = std::env::var_os("MIO_TOOLBAR_PROOF") {
            let path=std::path::PathBuf::from(folder).join("toolbar-window.png");
            let raw=unsafe {std::slice::from_raw_parts(pixels.data.as_ptr().cast::<u8>(),pixels.data.len()*4)};
            crate::verify::observe::save(&path,raw,w as usize,h as usize,4*w as usize).unwrap();
        }
        // A late reply must not overwrite the next selection.
        let old = json!({"key":self.window_key().unwrap()});
        self.run_action("device:source",json!(0));
        self.sync_window_badge();
        self.finish_window_badge(&old,json!("Late title"),vec![255;40*40*4]);
        assert!(self.lobby.window_badge.image.is_none());
        assert_eq!(self.lobby.sources[0]["name"],"Display 1");
    }

    pub(super) fn source_button(&self, b: &mut Board, r: R) {
        let l = &self.lobby;
        let target = l.sources.get(l.source);
        let kind = target.map_or("", |v| strv(&v["source"]["kind"]));
        let window = kind == "window";
        let title = target.map(|v| source_title(v, b.lang))
            .unwrap_or_else(|| self.text("选择录制来源|Select source").into());
        let fps = l.shelf["fps"].as_u64().unwrap_or(60);
        let open = !self.pop.menu.is_empty() && self.pop.source_id == "source";
        control(b, r, "source", &format!("{title} · {fps} fps"), Some(open));
        let side = 20. * b.icon_scale("source");
        let image = R(r.0 + 15. - side / 2., r.y() - side / 2., side, side);
        let badge = &l.window_badge;
        let drawn = window && badge.key == self.window_key()
            && badge.image.as_ref().is_some_and(|p| p.draw_alpha(b.k, &b.k.rt, image, b.opacity));
        if !drawn {
            icon(b, match kind { "window" | "region" => kind, _ => "display" }, image, b.t.text, 1.);
        }
        let label = R(r.0 + 31., r.1, r.2 - 37., r.3);
        if let Some(area) = target.filter(|_| kind == "region") {
            b.txt(R(label.0, r.y() - 16., label.2, 14.), "区域|Region", 10.5, false, 0, b.t.muted);
            b.txt(R(label.0, r.y() - 2., label.2, 18.), strv(&area["name"]), 12., true, 0, b.t.text);
            return;
        }
        let name = match target {
            Some(v) if window => strv(&v["name"]).replace(['\t','\r','\n'], " "),
            Some(v) => {
                let name = strv(&v["name"]).split('·').next().unwrap_or("").trim();
                if let Some(number) = name.strip_prefix("Display ") {
                    format!("{} {number}", self.text("屏幕|Screen"))
                } else {
                    name.to_owned()
                }
            }
            None => self.text("选择来源|Choose source").into(),
        };
        let _ = b.k.text(&name, label, 12.5, true, 0, b.t.text, b.opacity);
    }
}
