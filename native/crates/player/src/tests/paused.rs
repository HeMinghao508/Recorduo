//! U052. Isolate the pointer's own motion shutter from camera motion,
//! repeat a paused request, then resume with the preference still off.
use super::*;

#[test]
fn cursor_paused_blur_toggle_and_resume() {
    let dir = path("MIO_FFMPEG_DIR");
    let home = dir.parent().unwrap();
    let mut doc = tour().to_document();
    for field in ["Zooms", "Captions", "Annotations"] {
        doc[field] = serde_json::json!([]);
    }
    doc["Webcam"] = serde_json::Value::Null;
    doc["Cursor"]["Blur"] = serde_json::json!(1.5);
    let model = Arc::new(Model::parse(doc.clone()).unwrap());
    let p = pointer(&model).unwrap();
    let codecs = Codecs::open(&dir).unwrap();
    let target = Output::Preview(640);
    let (spec, _) = target.spec(&model).unwrap();
    let mut original = Bridge::reference(home, &model, spec, Stop::default()).unwrap();
    let mut live = Engine::new(
        home,
        model.clone(),
        &p,
        codecs.clone(),
        target,
        Stop::default(),
    )
    .unwrap();
    doc["Cursor"]["Blur"] = serde_json::json!(0.);
    let zero = Arc::new(Model::parse(doc).unwrap());
    let mut manual = Engine::new(home, zero, &p, codecs, target, Stop::default()).unwrap();
    let pitch = spec.width as usize * 4;
    let native = |engine: &mut Engine, t: f64, play, blur| {
        engine.prepare(t, play, blur).unwrap();
        assert!(engine.native_scene().is_some());
        let mut pixels = vec![0; spec.bytes()];
        engine.inspect(&mut pixels, pitch).unwrap();
        pixels
    };
    let mut pixels = 0;
    let mut changes = 0;
    let mut old_changes = 0;
    let mut comparisons = 0;
    let mut delta = 0i64;
    let mut peak = 0;
    for t in [0.14, 0.5, 1.2, 2.5, 4.0, 5.82, 1.2] {
        let mut still = vec![0; spec.bytes()];
        let mut moving = still.clone();
        original.draw(&[], t, false, false, &mut still).unwrap();
        original.draw(&[], t, true, false, &mut moving).unwrap();
        let on = native(&mut live, t, false, true);
        let uploads = live.native_scene().unwrap().gpu().transfers().frame_uploads;
        let off = native(&mut live, t, false, false);
        assert_eq!(
            uploads,
            live.native_scene().unwrap().gpu().transfers().frame_uploads,
            "Toggling paused blur uploaded the same source again at {t}"
        );
        let forced = native(&mut manual, t, false, true);
        let resumed = native(&mut live, t, true, false);
        let paused = native(&mut live, t, false, false);
        assert!(
            off == forced,
            "Paused cursor differs from Cursor.Blur=0 at {t}"
        );
        assert!(on == resumed, "Resume kept the paused cursor at {t}");
        assert!(off == paused, "Paused result changed after playback at {t}");
        pixels += off.len();
        for i in 0..off.len() {
            let old = moving[i] as i32 - still[i] as i32;
            let new = on[i] as i32 - off[i] as i32;
            changes += usize::from(new != 0);
            old_changes += usize::from(old != 0);
            if old != 0 || new != 0 {
                let error = (new - old).abs();
                delta += error as i64;
                peak = peak.max(error);
                comparisons += 1;
            }
        }
    }
    println!(
        "Paused pointer {pixels} bytes per state. Changed channels old {old_changes} native {changes}. Differential MAE {} max {peak}",
        delta as f64 / comparisons as f64
    );
    assert!(old_changes > 100 && changes > 100);
    assert!(peak <= 2, "Cursor blur changed by more than two levels");
    assert!(delta * 2 < comparisons);
}
