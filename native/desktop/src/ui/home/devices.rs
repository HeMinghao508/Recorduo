//! A remembered device stays dormant at startup. Explicit recording actions
//! reconnect the same endpoints through the normal preview queue.
use super::*;

pub(super) const KEYS: [&str; 3] = ["microphone", "speakers", "camera"];

#[derive(Clone, Copy)]
pub(in crate::ui) enum Prepare {
    Preview,
    Record(Instant),
}

fn endpoint(key: &str) -> bool {
    KEYS.contains(&key)
}

fn switch_job(key: &str) -> &'static str {
    if key == "camera" { "capture_camera" } else { "capture_meter" }
}

// Device names can repeat. Never substitute a different endpoint for a
// missing remembered ID, even if the user has changed the system default.
fn preferred<'a>(catalog: &'a Value, last: &Value) -> Result<&'a Value, &'static str> {
    let list = array(&catalog["list"]);
    if list.is_empty() {
        return Err("未检测到可用设备，请检查连接。|No device available. Check the connection.");
    }
    let id = if last.is_object() {
        last["id"].as_str()
    } else if let Some(default) = catalog["default"].as_str() {
        Some(default)
    } else if list.len() == 1 {
        list[0]["id"].as_str()
    } else {
        return Err("请从菜单选择要启用的设备。|Choose a device from the menu.");
    };
    id.filter(|id| !id.is_empty())
        .and_then(|id| list.iter().find(|d| d["id"] == id))
        .ok_or("之前的设备不可用，请重新选择。|Device unavailable. Choose another device.")
}

impl Lobby {
    pub(in crate::ui) fn remember_devices(&mut self, devices: &Value) {
        self.standby = Value::Null;
        for key in KEYS {
            if let Some(id) = devices[key].as_str().filter(|s| !s.is_empty() && s.len() <= 4096) {
                self.standby[key] = json!({"id":id});
                self.remembered[key] = self.standby[key].clone();
            }
        }
    }
    pub(super) fn configured(&self, key: &str) -> &Value {
        if self.chosen[key].is_object() { &self.chosen[key] } else { &self.standby[key] }
    }
    pub(super) fn next_standby(&self) -> Option<&'static str> {
        KEYS.into_iter().find(|key| self.standby[*key].is_object())
    }
    // The menu lookup and the subsequent switch are distinct worker jobs.
    // An old lookup or a background stop cannot undo a newer selection.
    fn begin_device_job(&mut self, key: &str) -> u64 {
        let serial = self.devices["serial"].as_u64().unwrap_or_default().wrapping_add(1);
        self.devices["serial"] = serial.into();
        self.devices["pending"][key] = serial.into();
        serial
    }
    pub(in crate::ui) fn accept_device_job(&mut self, args: &Value) -> bool {
        let key = strv(&args["kind"]);
        if !endpoint(key) || !args["request"].is_u64() || self.devices["pending"][key] != args["request"] {
            return false;
        }
        self.devices["pending"][key] = Value::Null;
        true
    }
}

impl Ui {
    pub(in crate::ui) fn restore_choices(&mut self, args: &Value, choices: &Value) {
        if self.editing() || self.hud() || self.lobby.started { return; }
        if let Some(previous) = choices.get("previous") {
            // Null means a previously selected target is gone. Keep recording
            // disabled until a source is explicitly picked.
            self.lobby.sources.clear();
            self.lobby.source = if previous.is_object() {
                self.lobby.sources.push(previous.clone());
                0
            } else { usize::MAX };
        }
        self.refresh_sources(&choices["targets"]);
        if let Some(devices) = choices.get("devices").filter(|v| v.is_object())
            && args["serial"] == self.lobby.devices["serial"]
        {
            self.lobby.remember_devices(devices);
            if args["preview"] == true && self.lobby.sources.get(self.lobby.source).is_some() {
                self.lobby.prepare = Some(Prepare::Preview);
            }
        }
        if self.lobby.source == usize::MAX && choices.get("previous").is_some() {
            self.toast("上次的录制来源不可用，请重新选择|Previous source unavailable. Select another source.");
        }
    }

    // Device jobs are serialized. Only an explicit Record press can continue
    // into a take, and only once all meters and the camera have become ready.
    pub(super) fn prepare_devices(&mut self) {
        let Some(intent) = self.lobby.prepare else { return };
        if self.busy { return; }
        if !self.device_controls_active() || self.library_visible() || !self.pop.menu.is_empty()
            || self.lobby.sources.get(self.lobby.source).is_none() || self.window_pressed() {
            self.lobby.prepare = None;
            return;
        }
        if !self.home_visible() {
            if matches!(intent, Prepare::Record(_)) { self.lobby.prepare = None; }
            return;
        }
        if let Prepare::Record(start) = intent && start.elapsed() >= Duration::from_secs(12) {
            self.lobby.prepare = None;
            self.toast("设备未就绪，请检查后重试|Device not ready. Check the connection and try again.");
            return;
        }
        if let Some(key) = self.lobby.next_standby() {
            if !self.queue_device(key,"capture_devices",json!({"toggle":true,"restore":true})) {
                self.lobby.prepare = None;
            }
            return;
        }
        let start = matches!(intent, Prepare::Record(_));
        if start && self.capture_options().is_err() { return; }
        self.lobby.prepare = None;
        if start { self.record(); }
    }
    fn device_controls_active(&self) -> bool {
        !self.exit
            && !self.busy
            && !self.hud()
            && !self.lobby.started
            && !self.editing()
            && self.pop.dialog.is_empty()
    }
    fn queue_device(&mut self, key: &str, op: &str, mut args: Value) -> bool {
        if !endpoint(key) || !self.device_controls_active() {
            return false;
        }
        args["kind"] = key.into();
        args["request"] = self.lobby.begin_device_job(key).into();
        self.enqueue(op, args);
        if !self.busy {
            self.lobby.devices["pending"][key] = Value::Null;
        }
        self.busy
    }
    // Only a manual switch owns both a target and a pending request. Menu
    // lookups, standby restoration and recording keep the normal busy lock.
    pub(in crate::ui) fn manual_device_pending(&self) -> bool {
        self.busy && self.compact_home() && !self.exit && !self.lobby.started && self.pop.menu.is_empty()
            && KEYS.iter().enumerate().any(|(i, &key)| {
                self.lobby.wanted[i].is_some() && self.lobby.devices["pending"][key].is_u64()
            })
    }
    pub(in crate::ui) fn request_devices(&mut self, key: &str, toggle: bool) {
        let Some(i) = KEYS.iter().position(|&k| k == key) else { return };
        if !(self.device_controls_active() || toggle && self.manual_device_pending()) {
            return;
        }
        self.lobby.prepare = None;
        if !toggle {
            self.queue_device(key, "capture_devices", json!({"toggle":false}));
            return;
        }
        // Flip the displayed state, even while the worker has cleared the
        // previous feed or the next toolbar frame has not yet been painted.
        let on = self.lobby.wanted[i].unwrap_or_else(|| self.lobby.configured(key).is_object());
        self.lobby.wanted[i] = Some(!on);
        self.dirty = true;
        self.apply_device_toggles(i);
    }
    fn apply_device_toggles(&mut self, first: usize) {
        if self.busy { return; }
        if !self.device_controls_active() {
            self.lobby.wanted = [None; 3];
            return;
        }
        // Reconcile the just-finished device first, so a cancelled camera
        // start is stopped before its floating preview can be shown.
        for offset in 0..KEYS.len() {
            let i = (first + offset) % KEYS.len();
            let Some(on) = self.lobby.wanted[i] else { continue };
            let key = KEYS[i];
            if on != self.lobby.configured(key).is_object() {
                if on {
                    self.queue_device(key, "capture_devices", json!({"toggle":true}));
                } else if self.lobby.standby[key].is_object() {
                    self.lobby.standby[key] = Value::Null;
                } else {
                    self.switch_device(key, Value::Null);
                }
                if self.busy { return; }
            }
            // Already matched, standby disabled, or enqueue failed.
            self.lobby.wanted[i] = None;
        }
    }
    pub(in crate::ui) fn finish_device_job(&mut self, op: &str, args: &Value, result: Result<Value, String>) {
        let key = strv(&args["kind"]);
        let Some(i) = KEYS.iter().position(|&k| k == key) else { return };
        let listing = op == "capture_devices";
        let manual = self.lobby.wanted[i].is_some();
        match result {
            // A second click during enumeration cancels the connection,
            // including any stale error or fallback menu for this request.
            _ if listing && self.lobby.wanted[i] == Some(false) => {}
            Ok(catalog) if listing => {
                self.devices_listed(args, catalog);
                if self.busy { return; } // The selected endpoint is connecting.
                self.lobby.wanted[i] = None;
            }
            Ok(_) => self.device_done(args, true),
            Err(error) => {
                self.error(&error);
                self.lobby.wanted[i] = None;
                if listing {
                    self.lobby.prepare = None;
                    self.lobby.devices[key] = Value::Null;
                    if args["toggle"] != true { self.device_menu(key); }
                } else {
                    self.device_done(args, false);
                }
            }
        }
        if manual { self.apply_device_toggles(i); }
    }
    pub(in crate::ui) fn devices_listed(&mut self, args: &Value, catalog: Value) {
        if !self.device_controls_active() || (args["restore"] == true && self.lobby.prepare.is_none()) {
            self.lobby.prepare = None;
            return;
        }
        let key = strv(&args["kind"]);
        self.lobby.devices[key] = catalog;
        if args["toggle"] != true {
            self.device_menu(key);
            return;
        }
        match preferred(&self.lobby.devices[key], &self.lobby.remembered[key]) {
            Ok(device) => self.switch_device(key, device.clone()),
            Err(reason) => {
                self.lobby.prepare = None;
                self.toast(reason);
                let more = KEYS.iter().enumerate().any(|(i, &k)| k != key && self.lobby.wanted[i].is_some());
                if !more && !array(&self.lobby.devices[key]["list"]).is_empty() {
                    self.device_menu(key);
                }
            }
        }
    }
    pub(in crate::ui) fn switch_device(&mut self, key: &str, device: Value) {
        if !device.is_null() && strv(&device["id"]).is_empty() {
            self.toast("设备不可用，请重新选择。|Device unavailable. Choose another device.");
            return;
        }
        let args = json!({"id":device["id"], "device":device});
        if self.queue_device(key, switch_job(key), args) {
            // Stop polling the old feed before the worker replaces it. In
            // particular, the floating window must not reopen during close.
            self.clear_device(key);
        } else {
            self.lobby.prepare = None;
        }
    }
    pub(super) fn clear_device(&mut self, key: &str) {
        self.lobby.chosen[key] = Value::Null;
        if key == "camera" {
            self.release_overlay();
        } else {
            self.lobby.levels[key] = Value::Null;
            let index = usize::from(key == "microphone");
            self.lobby.meters[index].fill(0.);
            self.lobby.previous_meters[index].fill(0.);
            self.lobby.last_meter = None;
        }
    }
    pub(super) fn stop_device(&mut self, key: &str) {
        let Some(i) = KEYS.iter().position(|&k| k == key) else { return };
        self.lobby.wanted[i] = None;
        let pending = self.lobby.devices["pending"][key].take().is_u64();
        if pending {
            // The cancelled reply is ignored and cannot advance this batch.
            self.lobby.wanted = [None; 3];
            self.busy = false;
        }
        if pending || self.lobby.chosen[key].is_object() {
            self.submit(switch_job(key), json!({"kind":key}), false);
        }
        self.clear_device(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_clicks_coalesce_per_device_and_only_manual_jobs_allow_repeats() {
        let mut ui = crate::ui::tests::raster::isolated("device-toggles");
        let shelf = ui.jobs.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        ui.finish(shelf);
        ui.start_toolbar();
        ui.hits = KEYS.iter().enumerate().map(|(i, key)| Hit {
            id: format!("toggle_device:{key}"), r: R(202. + 40. * i as f32, 9., 36., 36.),
            ..Default::default()
        }).collect();
        let click = |ui: &mut Ui, x| {
            ui.down(x, 27., false, false);
            ui.up(x, 27.);
        };
        let catalog = || Ok(json!({"list":[{"id":"sample","name":"Sample"}]}));
        click(&mut ui, 220.);
        click(&mut ui, 300.);
        click(&mut ui, 220.);
        assert_eq!(ui.lobby.wanted, [Some(false), None, Some(true)]);
        assert!(ui.busy && ui.manual_device_pending());
        ui.down(260., 27., false, true);
        assert_eq!(ui.lobby.devices["serial"], 1);
        ui.finish_device_fixture("capture_devices", "microphone", catalog());
        assert!(ui.lobby.chosen["microphone"].is_null());
        ui.finish_device_fixture("capture_devices", "camera", catalog());
        // The camera is already opening. Close it immediately on completion.
        click(&mut ui, 300.);
        click(&mut ui, 260.);
        ui.finish_device_fixture("capture_camera", "camera", Ok(Value::Null));
        assert!(ui.lobby.chosen["camera"].is_null() && ui.busy);
        ui.finish_device_fixture("capture_camera", "camera", Ok(Value::Null));
        ui.finish_device_fixture("capture_devices", "speakers", catalog());
        ui.finish_device_fixture("capture_meter", "speakers", Ok(Value::Null));
        assert!(!ui.busy && ui.lobby.wanted == [None; 3]);
        assert_eq!(ui.lobby.chosen["speakers"]["id"], "sample");

        click(&mut ui, 260.);
        click(&mut ui, 260.);
        ui.finish_device_fixture("capture_meter", "speakers", Ok(Value::Null));
        ui.finish_device_fixture("capture_devices", "speakers", Err("offline".into()));
        assert!(!ui.busy && ui.lobby.wanted == [None; 3]);
        ui.request_devices("camera", false);
        click(&mut ui, 260.);
        assert!(ui.busy && ui.lobby.wanted == [None; 3]);
        ui.stop_devices();
        ui.finish_device_fixture("capture_devices", "camera", catalog());
        assert!(!ui.busy && ui.pop.menu.is_empty());
        ui.shutdown();
    }

    #[test]
    fn device_toggle_uses_identity_and_never_substitutes_missing_endpoints() {
        let a = json!({"id":"one","name":"Same"});
        let b = json!({"id":"two","name":"Same"});
        let mut catalog = json!({"list":[b,a],"default":"two"});
        assert_eq!(preferred(&catalog, &Value::Null).unwrap(), &b);
        assert_eq!(preferred(&catalog, &a).unwrap(), &a);
        catalog["list"] = json!([b]);
        assert!(preferred(&catalog, &a).is_err());
        catalog["default"] = Value::Null;
        assert_eq!(preferred(&catalog, &Value::Null).unwrap(), &b);
        catalog["list"] = json!([b, a]);
        assert!(preferred(&catalog, &Value::Null).is_err());
        assert!(preferred(&json!({"list":[]}), &Value::Null).is_err());
        assert!(preferred(&json!({"list":[{"id":""}]}), &Value::Null).is_err());
    }

    #[test]
    fn device_jobs_ignore_stale_enumeration_and_background_shutdown() {
        let mut l = Lobby::default();
        for key in ["camera", "microphone", "speakers"] {
            let old = json!({"kind":key,"request":l.begin_device_job(key)});
            let current = json!({"kind":key,"request":l.begin_device_job(key)});
            assert!(!l.accept_device_job(&old));
            assert!(!l.accept_device_job(&json!({"kind":key})));
            assert!(l.accept_device_job(&current));
            assert!(!l.accept_device_job(&current));
        }
    }
}
