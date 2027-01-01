use super::*;

#[test]
fn manual_cues_prompt_edit_multiline_split_merge_and_delete() {
    let mut p = Panel::new(|_| {});
    p.show("caption");
    for (time, text) in [
        (15., "Later"),
        (12., "Next"),
        (11., "Test\nrow"),
        (11., "Tie"),
    ] {
        p.ui.screen.clock = time;
        p.apply("add_caption");
        assert!(p.ui.multiline());
        let args = &p.ui.pop.form["value"];
        assert_eq!(args["index"], -1);
        assert_eq!(num(&args["start"]), time);
        assert_eq!(num(&args["end"]), time + 2.5);
        p.ui.pop.input = text.into();
        p.apply("ok");
        assert_eq!(p.ui.time(), time);
        assert_eq!(p.ui.item(), (2, p.ui.screen.caption_list.total - 1));
    }
    p.apply("reveal_caption:2");
    p.apply("caption:2");
    assert_eq!(p.ui.pop.input, "Test\nrow");
    assert_eq!(
        p.ui.pop.form["value"],
        json!({"index":2,"start":11.0,"end":13.5})
    );
    p.ui.pop.input = "New\nrow".into();
    p.apply("ok");
    assert_eq!(p.ui.item(), (2, 2));
    assert!(!p.has("cue:split"));
    p.apply("cue:merge");
    assert_eq!(p.ui.item(), (2, 1));
    let cue = p.ui.span(2, 1).unwrap();
    assert_eq!(cue["label"], "New\nrow Next");
    assert_eq!(num(&cue["end"]), 14.5);
    assert_eq!(p.ui.screen.caption_list.total, 3);
    p.ui.screen.clock = 13.;
    p.paint();
    p.apply("cue:split");
    assert_eq!(p.ui.screen.caption_list.total, 4);
    p.apply("cue:remove");
    assert_eq!(p.ui.screen.caption_list.total, 3);
    assert!(!p.has("cue:remove"));
    p.ui.run_action("undo", Value::Null);
    p.drain();
    assert_eq!(p.ui.screen.caption_list.total, 4);
}

#[test]
fn reversed_137_cues_are_all_editable_in_stable_time_order() {
    let mut p = Panel::new(|e| {
        revise(e, |d| {
            d["Captions"] = Value::Array(
                (0..137)
                    .map(|i| {
                        let t = (136 - i) / 2;
                        json!({"Start":t,"End":t+1,"Text":format!("Cue {i}")})
                    })
                    .collect(),
            );
        });
    });
    unsafe { p.ink.rt.SetDpi(144., 144.) }
    p.ui.dpi = 1.5;
    p.ui.w = W as f32 / 1.5;
    p.ui.h = H as f32 / 1.5;
    p.ui.screen.timeline.zoom = 32.;
    p.show("caption");
    let list = &p.ui.screen.caption_list;
    assert_eq!(list.total, 137);
    assert_eq!(list.latest, 68.);
    assert_eq!(list.ordered.len(), 137);
    let mut expected = (0..137).collect::<Vec<usize>>();
    expected.sort_by_key(|i| (136 - i) / 2);
    let ids = list
        .ordered
        .iter()
        .map(|&n| num(&p.ui.screen.doc["layers"][n]["index"]) as usize)
        .collect::<Vec<_>>();
    assert_eq!(ids, expected);
    let mut seen = std::collections::BTreeSet::new();
    let mut left = None;
    let max = p.ui.screen.left.max;
    assert!(max > 2000.);
    for j in 0..=10 {
        if j > 0 {
            p.ui.wheel(-(max + 1.) / 640., 150., 150., 0);
        }
        p.paint();
        for h in &p.ui.hits {
            if let Some(s) = h.id.strip_prefix("reveal_caption:") {
                let text = p.hit(&format!("caption:{s}")).r;
                assert_eq!(h.r.0, *left.get_or_insert(h.r.0));
                assert!(h.r.right() <= text.0 && (h.r.y() - text.y()).abs() < 0.01);
                seen.insert(s.parse::<usize>().unwrap());
            }
        }
    }
    assert_eq!(seen, ids.iter().copied().collect());
    let last = ids[136];
    p.apply(&format!("caption:{last}"));
    assert_eq!(p.ui.pop.input, format!("Cue {last}"));
    p.ui.pop.input = "Last cue".into();
    p.apply("ok");
    assert_eq!(p.ui.span(2, last).unwrap()["label"], "Last cue");
    assert_eq!(p.ui.item(), (2, last));
    assert_eq!(p.ui.time(), 68.);
}

#[test]
fn recognition_cues_can_be_edited_directly_without_changing_times() {
    let lines = ["今天", "我们来试试自动字幕", "点一下右侧的字幕正文，就能直接修改识别结果。"];
    let mut p = Panel::new(|e| {
        revise(e, |doc| {
            doc["Captions"] = Value::Array(lines.iter().enumerate().map(|(i, text)| {
                let start = [1., 14., 72.][i];
                json!({"Start":start, "End":start+2., "Text":text,
                    "Beats":[{"Start":start,"End":start+2.,"Text":text}]})
            }).collect());
        })
    });
    p.show("caption");
    assert!(!p.has("recognition"));
    assert!(!p.ui.busy && p.has("speech_model") && p.has("speech:download"));
    if let Some(root) = std::env::var_os("MIO_HUD_PROOF").map(PathBuf::from)
        && root.is_dir()
    {
        let top = p.ui.screen.left.area.1.floor() as usize;
        let bottom = (p.hit("caption:2").r.bottom() + 12.).min(H as f32).ceil() as usize;
        for name in ["caption-panel.png", "caption-models.png"] {
            if name == "caption-models.png" {
                p.apply("speech_model");
                assert!(!p.ui.pop.menu.is_empty());
            }
            let pixels = p.pixels();
            crate::verify::observe::save(
                &root.join(name), &pixels[top * W * 4..], 320, bottom - top, W * 4,
            ).unwrap();
        }
        p.ui.dismiss_menu();
        p.paint();
    }
    for (i, text) in lines.into_iter().enumerate() {
        let start = [1., 14., 72.][i];
        p.apply(&format!("caption:{i}"));
        assert_eq!(p.ui.pop.input, text);
        assert_eq!(p.ui.item(), (2, i));
        let replacement = format!("Edited {i}");
        p.ui.pop.input = replacement.clone();
        p.apply("ok");
        let cue = p.ui.span(2, i).unwrap();
        assert_eq!(cue["label"], replacement);
        assert_eq!((num(&cue["start"]), num(&cue["end"])), (start, start + 2.));
        assert_eq!(p.ui.screen.caption_list.total, 3);
    }
}

#[test]
fn caption_cards_apply_one_step_and_keep_regular_cues() {
    let mut p = Panel::new(|e| {
        e.change_caption(-1, 1., 3., "one cue".into()).unwrap();
        revise(e, |d| d["CaptionStyle"] = json!({
            "Slide":true, "WordSlide":true, "Card":{"Size":75}, "Size":42,
            "Color":"#ffffff", "Y":0.88, "Background":0.68
        }));
    });
    p.show("caption");
    let first = p.hit("option:caption:Style:classic");
    assert!(first.checked);
    assert_eq!(p.ui.hits.iter().filter(|h| h.id.starts_with("option:caption:Style:")).count(), 3);
    let mut previous = first.r;
    for id in ["clean", "paper"] {
        let tile = p.hit(&format!("option:caption:Style:{id}")).r;
        assert_eq!((tile.1, tile.3), (first.r.1, first.r.3));
        assert!((tile.2 - first.r.2).abs() < 0.01);
        assert!(tile.0 >= previous.right() - 0.01);
        previous = tile;
    }
    assert!(!p.ui.images.contains_key("asset/caption/dusk"));
    let controls = ["Size", "Y", "Background"];
    if let Some(root) = std::env::var_os("MIO_HUD_PROOF").map(std::path::PathBuf::from)
        && root.is_dir()
    {
        let top = (first.r.1 - 35.).max(0.).floor() as usize;
        let last = controls.iter().map(|key| p.hit(&format!("slide:caption:{key}")).r.bottom())
            .fold(first.r.bottom(), f32::max);
        let bottom = (last + 6.).min(H as f32).ceil() as usize;
        let pixels = p.pixels();
        crate::verify::observe::save(
            &root.join("caption-styles.png"), &pixels[top * W * 4..], 320, bottom - top, W * 4,
        ).unwrap();
    }
    for removed in [
        "prop:caption:Slide", "prop:caption:WordSlide", "prop:caption:RevealWords",
        "option:caption:Color:", "option:caption:BackgroundColor:",
        "color:caption:", "hexfield:caption:", "auto_caption_color",
    ] {
        assert!(!p.ui.hits.iter().any(|h| h.id.starts_with(removed)), "{removed}");
    }
    for key in controls {
        let slider = format!("slide:caption:{key}");
        let r = p.hit(&slider).r;
        let old = num(&p.hit(&slider).meta[3]);
        let x = r.0 + r.2 * if key == "Size" { 0.65 } else { 0.35 };
        p.ui.down(r.x(), r.y(), false, false);
        p.ui.hover(x, r.y());
        p.ui.up(x, r.y());
        p.drain();
        p.paint();
        let new = num(&p.hit(&slider).meta[3]);
        assert_ne!(new, old, "{key}");
        assert_eq!(new, num(&p.ui.screen.left.values[key]));
    }
    let adjusted = p.ui.screen.left.values.clone();
    for id in ["clean", "paper", "classic"] {
        let key = format!("option:caption:Style:{id}");
        let revision = p.ui.rev();
        p.apply(&key);
        assert_eq!(p.ui.rev(), revision + 1);
        assert!(p.hit(&key).checked);
        assert_eq!(p.ui.screen.left.values["Style"], id);
        for field in ["Size", "Y"] {
            assert_eq!(p.ui.screen.left.values[field], adjusted[field], "{id}: {field}");
        }
        assert_eq!(p.ui.screen.caption_list.total, 1);
    }
    p.ui.run_action("undo", Value::Null);
    p.drain();
    p.paint();
    assert!(p.hit("option:caption:Style:paper").checked);
    for field in ["Size", "Y"] {
        assert_eq!(p.ui.screen.left.values[field], adjusted[field]);
    }
    assert_eq!(p.ui.span(2, 0).unwrap()["label"], "one cue");
    assert!(p.has("reveal_caption:0") && p.has("caption:0"));
    assert_eq!(p.hit("add_caption").r.y(), p.hit("caption_files").r.y());
    assert!(!p.has("import_subtitles") && !p.has("srt") && !p.has("vtt"));
    p.apply("caption_files");
    let files: Vec<_> = p.ui.pop.menu.iter().map(|(_, id, _)| id.as_str()).collect();
    assert_eq!(files, ["import_subtitles", "srt", "vtt"]);
    p.click("menu:2");
    assert_eq!(p.expect_job("export_subtitles").args["vtt"], true);
}
