use mio_core::{
    clock::{Clip, Timeline},
    editing::*,
    history::History,
    model::Model,
};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
fn data() -> Value {
    let path = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("operations.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}
fn model() -> Model {
    Model::parse(data()["p"].clone()).unwrap()
}
const LANES: [Lane; 5] = [
    Lane::Video,
    Lane::Zoom,
    Lane::Caption,
    Lane::Mark,
    Lane::Sound,
];
fn items(v: &Value) -> Vec<Item> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|i| {
            Item(
                LANES[i["Lane"].as_u64().unwrap() as usize],
                i["Index"].as_u64().unwrap() as usize,
            )
        })
        .collect()
}
fn compare(a: &Value, b: &Value, k: &str, n: usize) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            assert_eq!(x.len(), y.len(), "case {n} {k} {a} vs {b}");
            for (key, elem) in x {
                compare(elem, &y[key], key, n)
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            assert_eq!(x.len(), y.len(), "case {n} {k}");
            for (u, v) in x.iter().zip(y) {
                compare(u, v, k, n)
            }
        }
        (Value::Number(x), Value::Number(y)) => {
            let (a, b) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            if ["X", "Y", "Width", "Height", "Padding"].contains(&k) {
                assert_eq!(a as f32, b as f32, "case {n} {k}")
            } else {
                assert!((a - b).abs() < 1e-11, "case {n} {k} {a} vs {b}")
            }
        }
        _ => assert_eq!(a, b, "case {n} {k}"),
    }
}
fn replay(before: &Model, next: &Model) {
    let mut h = History::new(before.clone());
    let saved = h.current().clone();
    h.commit(next.clone(), None, Duration::ZERO);
    let edited = h.current().clone();
    h.undo();
    assert!(Arc::ptr_eq(&saved, h.current()));
    h.redo();
    assert!(Arc::ptr_eq(&edited, h.current()));
    let again = Model::decode(&serde_json::to_vec(&next.to_document()).unwrap()).unwrap();
    for i in [7, 2, 0, 8, 4, 5, 1, 6, 3] {
        let t = next.timeline.duration() * i as f64 / 8.;
        assert_eq!(again.timeline.locate(t), next.timeline.locate(t));
    }
    assert_eq!(again.to_document(), next.to_document());
}
#[test]
fn selections() {
    let d = data();
    let src = Arc::new(Model::parse(d["p"].clone()).unwrap());
    let snapshot = src.to_document();
    let dst = Model::parse(d["dst"].clone()).unwrap();
    for (i, test) in d["results"].as_array().unwrap().iter().enumerate() {
        let ids = items(&test["ids"]);
        let t = test["t"].as_f64().unwrap();
        let op = test["op"].as_str().unwrap();
        let base = if op == "cross" { &dst } else { &*src };
        let (actual, added) = match op {
            "split" => src.split_at(&ids, t).unwrap(),
            "delete" => (src.delete_items(&ids).unwrap(), vec![]),
            "duplicate" => (src.duplicate_item(ids[0]).unwrap(), vec![]),
            "speed" => (src.speed(ids[0].1, t).unwrap(), vec![]),
            "drag" => (
                src.drag(
                    &ids,
                    [Grip::Body, Grip::Left, Grip::Right][test["grip"].as_u64().unwrap() as usize],
                    t,
                )
                .unwrap(),
                vec![],
            ),
            "reorder" => src.move_items(&ids, t as usize).unwrap(),
            "paste" | "cross" => Clipboard {
                source: src.clone(),
                selected: ids,
            }
            .paste(base, t)
            .unwrap(),
            _ => panic!("unknown case"),
        };
        if !test["added"].is_null() {
            assert_eq!(added, items(&test["added"]), "case {i} {op}")
        }
        compare(&actual.to_document(), &test["result"], op, i);
        replay(base, &actual);
    }
    assert_eq!(d["results"].as_array().unwrap().len(), 359);
    assert_eq!(src.to_document(), snapshot);
    let short = src.remove_ranges(&[(0., 13.99)], 0.).unwrap().0;
    let group = Clipboard {
        source: src.clone(),
        selected: vec![Item(Lane::Caption, 0), Item(Lane::Sound, 0)],
    };
    assert_eq!(group.paste(&short, 0.).unwrap(), (short, vec![]));
    let copy = src.duplicate(1).unwrap();
    assert_eq!(
        copy.timeline
            .events(&[9.0], |t| *t)
            .map(|e| e.0)
            .collect::<Vec<_>>(),
        [4.5, 8.5]
    );
    assert_eq!(
        src.drag(&[Item(Lane::Video, 1)], Grip::Left, f64::NAN)
            .unwrap(),
        *src
    );
}
#[test]
fn rows() {
    let d = data();
    let mut m = Model::parse(d["p"].clone()).unwrap();
    let rows = m.rows();
    let expected = d["rows"].as_array().unwrap();
    assert_eq!(rows.len(), expected.len());
    for (row, r) in rows.iter().zip(expected) {
        assert_eq!(row.lane as usize, r["Lane"].as_u64().unwrap() as usize);
        let list = r["Items"].as_array().unwrap();
        assert_eq!(list.len(), row.spans.len());
        for (item, want) in row.spans.iter().zip(list) {
            assert_eq!(item.id.1, want["Id"]["Index"].as_u64().unwrap() as usize);
            assert_eq!(item.start, want["Start"].as_f64().unwrap());
            assert_eq!(item.end, want["End"].as_f64().unwrap());
        }
    }
    m.visual = Default::default();
    m.music = Default::default();
    assert_eq!(m.rows().len(), 2);
    assert_eq!(m.rows()[1].lane, Lane::Zoom);
    assert!(m.rows()[1].spans.is_empty());
    let mut raw = m.to_document();
    raw["Captions"] = json!(
        (0..5000)
            .map(|i| {
                let t = i as f64 * 0.002;
                json!({"Start":t,"End":t+0.008,"Text":"aa"})
            })
            .collect::<Vec<_>>()
    );
    let new = Model::parse(raw).unwrap();
    let packed = new.rows();
    assert_eq!(packed.len(), 6);
    assert_eq!(
        packed[2..].iter().map(|r| r.spans.len()).sum::<usize>(),
        5000
    );
    for r in &packed[2..] {
        assert!(r.spans.windows(2).all(|w| w[0].end <= w[1].start + 1e-8))
    }
}
#[test]
fn pauses() {
    let m = model();
    let invalid = &[
        (f64::NAN, 2.),
        (4., f64::INFINITY),
        (5., 5.),
        (7., 6.),
        (15., 16.),
        (-3., 0.),
    ];
    assert_eq!(m.remove_ranges(invalid, 3.).unwrap(), (m.clone(), 3.));
    assert_eq!(
        m.remove_ranges(&[(0., 3.), (2., 10.), (10., 14.)], 3.)
            .unwrap(),
        (m.clone(), 3.)
    );
    let (tiny, t) = m.remove_ranges(&[(0., 4.), (4.004, 14.)], 9.).unwrap();
    assert!((t - 0.004).abs() < 1e-10);
    assert_eq!(tiny.timeline.clips().len(), 1);
    assert_eq!(tiny.delete_items(&[Item(Lane::Video, 0)]).unwrap(), tiny);
    assert_eq!(tiny.timeline.clips()[0].input, 8.);
    assert!((tiny.timeline.clips()[0].out - 8.008).abs() < 1e-10);
    let (edited, head) = m
        .remove_ranges(&[(9., 10.), (5., 7.), (2., 3.)], 7.5)
        .unwrap();
    assert_eq!(head, 4.5);
    assert!(Arc::ptr_eq(&edited.music, &m.music));
    let cue = edited.visual[1]
        .iter()
        .find(|c| c.detail["Text"] == "words")
        .unwrap();
    assert_eq!(
        cue.detail["Beats"],
        json!([{"Offset":0,"Fraction":0.0},{"Offset":4,"Fraction":1./6.},{"Offset":8,"Fraction":0.5},{"Offset":10,"Fraction":5./6.}])
    );
    replay(&m, &edited);
    let (gone, _) = m
        .remove_ranges(&[(-1., 10.4), (12., 99.)], f64::NAN)
        .unwrap();
    assert!(
        gone.visual[1]
            .iter()
            .find(|c| c.detail["Text"] == "words")
            .unwrap()
            .detail["Beats"]
            .is_null()
    );
    let mut repeated = m.clone();
    repeated.timeline = Timeline::new(
        (0..12000)
            .map(|i| Clip {
                input: (i % 8) as f64,
                out: (i % 8) as f64 + 0.5,
                speed: if i % 2 == 0 { 1. } else { 2. },
            })
            .collect(),
        25.,
    )
    .unwrap();
    let pauses: Vec<_> = (0..12000)
        .rev()
        .map(|i| {
            let t = repeated.timeline.start_of(i);
            (t + 0.0625, t + 0.125)
        })
        .collect();
    let next = repeated.remove_ranges(&pauses, 30.).unwrap().0;
    assert_eq!(next.timeline.clips().len(), 24000);
    assert_eq!(
        next.timeline.duration(),
        repeated.timeline.duration() - 750.
    );
    for i in (0..12000).rev() {
        let t = repeated.timeline.start_of(i as isize);
        let start = t - i as f64 * 0.0625;
        assert_eq!(
            next.timeline.locate(start),
            (i * 2, repeated.timeline.clips()[i].input)
        );
        assert_eq!(
            next.timeline.locate(start + 0.0625).1,
            repeated.timeline.locate(t + 0.125).1
        );
    }
    replay(&repeated, &next);
}
#[test]
fn exact_fractional_joins() {
    let mut doc = model().to_document();
    doc["SourceDuration"] = 100003.into();
    doc["Annotations"] = json!([{"Start":4998.65,"End":4999.42,"Kind":"arrow"}]);
    doc["Clips"] = json!(vec![
        Clip {
            input: 100000.,
            out: 100003.,
            speed: 3.
        };
        5000
    ]);
    let source = Model::parse(doc).unwrap();
    let pauses: Vec<_> = (0..5000)
        .map(|i| (i as f64 + 0.55, i as f64 + 1.))
        .collect();
    let (next, at) = source.remove_ranges(&pauses, 4998.72).unwrap();
    assert_eq!(at, next.timeline.start_of(4999));
    assert_eq!(at, next.visual[2][0].start);
    assert_eq!(next.timeline.locate(at), (4999, 100000.));
    replay(&source, &next);
}

#[test]
fn layout_roundtrip() {
    let original = model();
    let mut target = original.clone();
    let fields = |m: &Model| -> Vec<[f32; 4]> {
        m.visual[2]
            .iter()
            .map(|c| {
                ["X", "Y", "Width", "Height"].map(|key| c.detail[key].as_f64().unwrap() as f32)
            })
            .collect()
    };
    let initial = fields(&original);
    for i in 0..60 {
        let aspect = [16. / 9., 9. / 16., 1., 21. / 9., 4. / 5.][i % 5];
        target = target
            .with_layout(aspect, 0.002 + i as f32 * 0.007)
            .unwrap();
        assert!(std::ptr::eq(
            original.timeline.clips(),
            target.timeline.clips()
        ));
        let retained = Model::decode(&serde_json::to_vec(&target.to_document()).unwrap()).unwrap();
        assert_eq!(fields(&target), fields(&retained));
        let reset = retained.with_layout(0., 0.067).unwrap();
        assert_eq!(fields(&reset), initial);
        assert!(
            reset.visual[2]
                .iter()
                .all(|c| c.detail.get("OriginalFrame").is_none())
        );
    }
    let mut changed = target.to_document();
    changed["Annotations"][0]["X"] = 0.47.into();
    let edited = Model::parse(changed).unwrap();
    let restored = edited.with_layout(0., 0.067).unwrap();
    assert_eq!(
        restored.visual[2][0].detail["OriginalFrame"]["X"]
            .as_f64()
            .unwrap() as f32,
        0.47
    );
    let mut legacy = original.with_layout(1., 0.067).unwrap().to_document();
    legacy["Annotations"][0]["OriginalFrame"]
        .as_object_mut()
        .unwrap()
        .remove("Padding");
    assert_eq!(
        fields(
            &Model::parse(legacy)
                .unwrap()
                .with_layout(0., 0.067)
                .unwrap()
        ),
        initial
    );
}
#[test]
fn every_frame_after_reorder() {
    let source = model();
    for (ids, slot, order) in [
        (vec![2, 0], 3, [1, 0, 2]),
        (vec![2, 0], 0, [0, 2, 1]),
        (vec![1], 1, [0, 1, 2]),
        (vec![0], 3, [1, 2, 0]),
    ] {
        let (result, _) = source
            .move_items(
                &ids.iter()
                    .map(|&id| Item(Lane::Video, id))
                    .collect::<Vec<_>>(),
                slot,
            )
            .unwrap();
        for n in 0..840 {
            let time = n as f64 / 60.;
            let clip = result.timeline.locate(time).0;
            let old = source.timeline.start_of(order[clip])
                + (time - result.timeline.start_of(clip as isize));
            assert!((result.timeline.locate(time).1 - source.timeline.locate(old).1).abs() < 1e-12);
            for l in 0..3 {
                let matches = |m: &Model, t: f64| {
                    m.visual[l]
                        .iter()
                        .filter(|c| c.start <= t && t < c.end)
                        .map(|c| c.detail.clone())
                        .collect::<Vec<_>>()
                };
                assert_eq!(matches(&source, old), matches(&result, time));
            }
        }
    }
}
