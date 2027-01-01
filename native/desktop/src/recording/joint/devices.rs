//! Only explicitly armed takes in the opt-in audio case may request meters.
//! The child validates both IDs together, independently of the parent's mode.
use super::*;
use mio_capture::screen::{GENERATED_LOOPBACK, GENERATED_MIC};

static ARMED: AtomicBool = AtomicBool::new(false);

pub(super) fn arm(yes: bool) {
    assert!(active() && with_audio());
    assert_ne!(ARMED.swap(yes, Ordering::AcqRel), yes);
}

pub(super) fn armed() -> bool {
    active() && with_audio() && ARMED.load(Ordering::Acquire)
}

pub(super) fn pair(mic: Option<&str>, speakers: Option<&str>) -> Result<bool> {
    match (mic, speakers) {
        (None, None) => Ok(false),
        (Some(GENERATED_MIC), Some(GENERATED_LOOPBACK)) => Ok(true),
        _ => Err("Unknown or incomplete generated audio pair".into()),
    }
}

fn fixture(kind: Kind) -> Result<(&'static str, &'static str, f32)> {
    if !armed() { return Err("Generated meters are disabled".into()); }
    match kind {
        Kind::Speakers => Ok((GENERATED_LOOPBACK, "Generated loopback", 0.25)),
        Kind::Microphone => Ok((GENERATED_MIC, "Generated microphone", 0.5)),
        Kind::Camera => Err("Camera disabled in the generated recorder".into()),
    }
}

pub(in crate::recording) fn list(kind: Kind) -> Result<Value> {
    let (id, name, _) = fixture(kind)?;
    let item = Device { id: id.into(), name: name.into() };
    Ok(json!({"list":[item], "default": id}))
}

struct Signal(f32);
impl device::Endpoint for Signal {
    fn active(&self) -> Result<bool> { Ok(true) }
    fn muted(&self) -> Result<bool> { Ok(false) }
    fn drain_packet(&mut self) -> Result<bool> { Ok(false) }
    fn peak(&self) -> Result<f32> { Ok(self.0) }
}

pub(in crate::recording) fn meter(hub: &Hub, kind: Kind, id: Option<String>) -> Result<()> {
    let (expected, _, peak) = fixture(kind)?;
    if id.as_deref().is_some_and(|v| v != expected) {
        return Err("Unknown generated meter".into());
    }
    hub.switch_meter(kind, id, move |kind, _| Meter::launch(kind, move || Ok(Signal(peak))))
}

pub(super) fn ready(ui: &crate::ui::Ui, kind: Kind) -> bool {
    let key = match kind {
        Kind::Microphone => "microphone",
        Kind::Speakers => "speakers",
        Kind::Camera => unreachable!(),
    };
    let (_, name, peak) = fixture(kind).unwrap();
    let sample = capture_levels(&ui.host.recorder);
    ui.hits.iter().any(|h| h.id == key && h.tip == name)
        && sample[key]["state"] == "ready" && sample[key]["peak"].as_f64() == Some(peak as f64)
}
