use super::*;

fn right_click_fit(ui: &mut Ui) {
    let fit = point(ui, "fit");
    assert!(fit.1 < 42.);
    ui.down(fit.x(), fit.y(), false, true);
    ui.up(fit.x(), fit.y());
    assert!(ui.pop.locked);
    assert_eq!(ui.pop.source_id, "fit");
    assert_eq!(ui.pop.anchor, fit);
    assert_eq!(ui.pop.checked, Some(usize::from(ui.screen.timeline.mini)));
}

#[test]
fn warp_audio_gains_mutes_film_replay_device_and_wave_hit() {
    let (mut ui, c) = make();
    let t = &mut ui.screen.timeline;
    t.index = json!({"film":33,"recorded":[{"id":1,"mic":false,"gain":1.},{"id":2,"mic":true,"gain":4.}]});
    t.waves.insert(1, vec![0.36; 2400]);
    t.waves.insert(2, vec![0.16; 2400]);
    t.atlas = (0..24)
        .map(|i| Picture::new((16, 9, [20u8, 45, 165 + i, 255].repeat(16 * 9))))
        .collect();
    c.render(&mut ui, AREA);
    let clip = point(&ui, "clip:0:0");
    let x = clip.0 + 15.;
    let merged = R(x, clip.bottom() - 28., 64., 28.);
    let p = c.pixels();
    assert_eq!(p.rgb(x, clip.1 + 8.), 0xa52d14);
    // The film continues right through the waveform, with no audio plate.
    assert_eq!(p.rgb(x, clip.bottom() - 3.), 0xa52d14);
    assert_eq!(ui.hit(x, merged.y()).unwrap().id, "clip:0:0");
    assert_ne!(p.rgb(clip.0 + 2., clip.1 + 8.), 0xa52d14);
    // A constant input leaves the test film visible throughout the continuous fill.
    let over_film = blend_rgb(0xa52d14, 0xffffff, 0.65);
    assert_eq!(rgb_count(&p, R(x, clip.bottom() - 15., 64., 5.), over_film, 2), 320);
    let white = |p: &Pixels, r| p.count(r, |c| {
        c >> 16 >= 209 && (c >> 8) & 255 >= 149 && c & 255 >= 137
    });
    assert!(white(&p, merged) > 500);
    assert!(white(&p, R(x, clip.bottom() - 22., 64., 2.)) > 30);
    assert!(white(&p, R(x, clip.bottom() - 6., 64., 2.)) > 30);
    let built = ui.screen.timeline.strips.builds;
    assert_eq!(built, 6);
    ui.screen.clock = 2.;
    ui.screen.timeline.selection = vec![(1, 0)];
    c.render(&mut ui, AREA);
    assert_eq!(ui.screen.timeline.strips.builds, built);
    assert_eq!(p.rgb(x, clip.1 + 8.), c.pixels().rgb(x, clip.1 + 8.));
    ui.screen.playing = true;
    assert!(!ui.hits.iter().any(|h| h.id == "expand_audio"));
    if ui.hits.iter().any(|h| h.id == "mini") {
        click(&mut ui, "mini");
    } else {
        right_click_fit(&mut ui);
    }
    assert_eq!(ui.pop.menu.len(), 4);
    ui.key(35);
    assert_eq!(ui.pop.menu[ui.pop.selected].1, "expand_audio");
    ui.key(13);
    assert!(ui.pop.menu.is_empty());
    assert!(ui.playing());
    assert_eq!(ui.screen.timeline.selection, [(1, 0)]);
    near(ui.time(), 2.);
    ui.screen.playing = false;
    assert!(ui.screen.timeline.expanded);
    let other = Canvas::new(W, H);
    other.render(&mut ui, AREA);
    assert_eq!(ui.screen.timeline.strips.builds, built + 9);
    let expanded = point(&ui, "clip:0:0");
    assert_eq!(expanded.3, clip.3 + 52.);
    let sys = R(x, expanded.bottom() - 64., 64., 32.);
    let mic = R(x, expanded.bottom() - 32., 64., 32.);
    let p = other.pixels();
    // The lower four pixels are outside the bars and can contain the
    // white selection outline after the click below.
    let bars = |row: R| R(row.0, row.1, row.2, row.3 - 4.);
    assert!(white(&p, bars(sys)) > 250);
    let high = white(&p, bars(mic));
    assert!(high > 400, "{high}");
    for row in [sys, mic] {
        assert_eq!(p.rgb(x, row.bottom() - 3.), 0xa52d14);
        assert_eq!(ui.hit(x, row.y()).unwrap().id, "clip:0:0");
        // The expanded waveforms stay in the clip, with an empty handle strip.
        let gutter = R(2., row.1, 10., row.3);
        let background = Theme::new(ui.light()).base;
        assert_eq!(p.count(gutter, |rgb| rgb != background), 0);
        ui.screen.clock = 4.;
        ui.down(x, row.y(), false, false);
        ui.up(x, row.y());
        finish(&mut ui);
        assert_eq!(ui.screen.timeline.selection, [(0, 0)]);
    }
    ui.screen.timeline.index["recorded"][1]["gain"] = json!(1.);
    other.render(&mut ui, AREA);
    let low = white(&other.pixels(), bars(mic));
    assert!(
        high > low * 17 / 10 && high < low * 23 / 10,
        "{low} -> {high}"
    );
    for channel in 0..2 {
        ui.screen.timeline.index["recorded"][channel]["gain"] = json!(0.)
    }
    other.render(&mut ui, AREA);
    let p = other.pixels();
    // Ignore the white mute glyph and selection outline.
    for row in [sys, mic] {
        assert_eq!(white(&p, R(x + 18., row.1, row.2 - 18., row.3 - 4.)), 0);
    }
    assert_eq!(p.rgb(x + 20., mic.y()), 0xa52d14);
    assert_ne!(p.rgb(x, mic.y()), 0xa52d14, "missing mute indicator");
    assert_eq!(ui.screen.timeline.waves.len(), 2);
    ui.screen.doc["clips"][0]["end"] = json!(0.01);
    ui.screen.doc["clips"][1]["start"] = json!(0.01);
    other.render(&mut ui, AREA);
    assert_eq!(point(&ui, "clip:0:0").2, 1.5);
    ui.shutdown();
}
#[test]
fn ghost_feedback_is_after_neighbors_and_both_guide_widths_render() {
    let (mut ui, c) = make();
    let r = point(&ui, "clip:0:0");
    let old = c.pixels();
    ui.down(px(1.), r.y(), false, false);
    ui.hover(px(4.75), r.y());
    c.render(&mut ui, AREA);
    let p = c.pixels();
    assert!((p.rgb(px(1.), r.1 + 11.) & 255) < (old.rgb(px(1.), r.1 + 11.) & 255));
    let guide = ui.pt.gesture.as_ref().unwrap().guide.unwrap();
    assert_eq!(guide, 4.);
    let line = R(px(guide) - 3., 389., 6., 20.);
    let bold = rgb_count(&p, line, 0xffd084, 3);
    assert!(bold >= 40, "{bold}");
    let tip = R(px(4.75) + 13., 45., 64., 16.);
    assert!(p.count(tip, |c| c >> 16 > 200) > 6);
    ui.abort();
    let zoom = point(&ui, "clip:1:2");
    ui.down(px(7.5), zoom.y(), false, false);
    ui.hover(px(6.5), zoom.y());
    c.render(&mut ui, AREA);
    let p = c.pixels();
    let guide = ui.pt.gesture.as_ref().unwrap().guide.unwrap();
    let line = R(px(guide) - 3., 389., 6., 20.);
    let thin = p.count(line, |c| c >> 16 > 160 && (c >> 8) & 255 > 122);
    assert_eq!((thin, bold), (40, 40));
    assert_eq!(
        rgb_count(&p, line, 0xffd084, 3),
        0,
        "narrow guide covers 75% of two adjacent columns"
    );
    ui.abort();
    ui.shutdown();
}
fn color_close(a: u32, b: u32, tolerance: i32) -> bool {
    [0, 8, 16]
        .iter()
        .all(|n| (((a >> n) & 255) as i32 - ((b >> n) & 255) as i32).abs() <= tolerance)
}
fn rgb_count(p: &Pixels, r: R, color: u32, limit: i32) -> usize {
    p.count(r, |c| color_close(c, color, limit))
}
#[test]
fn toolbar_warp_directwrite_clocks_hints_and_track_menu() {
    let (mut ui, c) = make();
    for language in ["zh", "en"] {
        ui.prefs["language"] = json!(language);
        for duration in [12., 3600., 360000.5] {
            for width in [719., 810., 840., 940., 1100., 1260., 1500.] {
                c.draw(&mut ui, |ui, b| {
                    ui.timeline_toolbar(b, R(0., 0., width, 432.), duration - 0.5, duration, 60.);
                });
                let clock_area = point(&ui, "frame_entry");
                assert!(clock_area.2 >= c.ink.text_width(&clock(duration), 12., false));
                assert!(clock_area.2 >= c.ink.text_width(&clock(duration - 0.5), 12., true));
                assert!(!ui.hits.iter().any(|h| matches!(h.id.as_str(),
                    "panel:speech" | "duplicate" | "delete" | "snap")));
                for id in ["add", "suggest", "split"] {
                    let r = point(&ui, id);
                    assert!(
                        r.right() < clock_area.0,
                        "{language} {duration} {width} {id}"
                    );
                    let tip = ui.hits.iter().find(|h| h.id == id).unwrap().tip.clone();
                    assert!(!tip.is_empty() && !tip.contains('|'), "{tip}");
                }
                for id in [
                    "prev",
                    "play",
                    "next",
                    "out",
                    "slide:zoom_time",
                    "in",
                    "fit",
                ] {
                    assert!(point(&ui, id).0 > clock_area.right());
                }
                assert!(point(&ui, "out").0 > width * 0.5 + 59. + clock_area.2);
                let buttons: Vec<_> = ui.hits.iter().filter(|h| h.r.1 < 42.).collect();
                for (i, h) in buttons.iter().enumerate() {
                    for j in &buttons[i + 1..] {
                        assert!(
                            h.r.intersect(j.r).2 <= 0.,
                            "{width} {duration} {} overlaps {}",
                            h.id,
                            j.id
                        )
                    }
                }
            }
        }
        for compact in [true, false] {
            c.render(&mut ui, R(0., 0., 1256., 432.));
            let anchor = point(&ui, "mini");
            assert!(anchor.1 < 42.);
            click(&mut ui, "mini");
            assert_eq!(ui.pop.menu.len(), 3);
            assert_eq!(ui.pop.menu[2].1, "snap");
            for (i, (_, action, value)) in ui.pop.menu.iter().take(2).enumerate() {
                assert_eq!(action, "track_mode");
                assert_eq!(*value, json!(i == 1))
            }
            ui.key(36);
            if compact { ui.key(40); }
            ui.key(13);
            assert_eq!(ui.screen.timeline.mini, compact);
            assert_eq!(
                ui.screen.timeline.row_height(&ui.prefs, 0, 0),
                if compact { 34. } else { 65. }
            );
        }
        for disabled in [true, false] {
            c.render(&mut ui, R(0., 0., 1256., 432.));
            click(&mut ui, "mini");
            ui.key(35);
            ui.key(13);
            assert_eq!(ui.screen.timeline.no_snap, disabled);
        }
        ui.screen.clock = 4.;
        let rev = ui.rev();
        for compact in [true, false] {
            c.render(&mut ui, R(0., 0., 816., 432.));
            assert!(!ui.hits.iter().any(|h| h.id == "mini"));
            let rail = point(&ui, "scrub");
            assert!(!ui.hits.iter().any(|h| h.id == "fit" && h.r.1 >= rail.1));
            let fit = point(&ui, "fit");
            let tip = ui.hit(fit.x(), fit.y()).unwrap().tip;
            assert!(tip.contains(if ui.en() { "Right-click" } else { "右键" }));
            right_click_fit(&mut ui);
            assert_eq!(ui.pop.menu.len(), 3);
            ui.key(36);
            if compact { ui.key(40); }
            let (text, op, value) = &ui.pop.menu[ui.pop.selected];
            assert_eq!(op, "track_mode");
            assert_eq!(*value, json!(compact));
            assert_eq!(
                tr(text, ui.locale()),
                ui.text(if compact {
                    "紧凑轨道|Compact"
                } else {
                    "缩略图|Filmstrip"
                })
            );
            ui.key(13);
            assert!(ui.pop.menu.is_empty());
            assert_eq!(ui.screen.timeline.mini, compact);
            near(ui.time(), 4.);
            assert_eq!(ui.rev(), rev);
        }
    }
    ui.shutdown();
}
#[test]
fn auto_zoom_hint_is_local_to_a_new_recording_until_activated() {
    let (mut ui, canvas) = make();
    let mut session = ui.screen.doc.clone();
    session["canSuggest"] = json!(true);
    session["layers"] = json!([]);
    let check = |ui:&mut Ui, width, expected| {
        canvas.render(ui, R(0., 0., width, 432.));
        let r = point(ui, "suggest");
        assert_eq!(r.2 == 31., width < 800.);
        let pixels = canvas.pixels();
        assert_eq!(pixels.rgb(r.0+4., r.y()), Theme::new(ui.light()).base);
        let count = rgb_count(&pixels, r, 0xff4d49, 8);
        if expected {
            assert!((12..=27).contains(&count), "dot pixels {count}");
            assert_eq!(pixels.rgb(r.right()-4., r.1+4.), 0xff4d49);
        } else {
            assert_eq!(count, 0);
        }
    };
    ui.finish_capture_fixture(Ok(json!({"session":session})));
    check(&mut ui, 1256., true);
    check(&mut ui, 719., true);
    ui.install(session.clone(), true);
    check(&mut ui, 1256., false);
    ui.finish_capture_fixture(Ok(json!({"session":session})));
    check(&mut ui, 1256., true);
    ui.run_action("suggest", Value::Null);
    check(&mut ui, 1256., false);
    ui.shutdown();
}
#[test]
fn warp_toolbar_offer_separator_icon_alignment_and_independent_row_heights() {
    let (mut ui, c) = make();
    for language in ["zh", "en"] {
        ui.prefs["language"] = json!(language);
        for theme in ["dark", "light"] {
            ui.prefs["theme"] = json!(theme);
            let palette=Theme::new(ui.light());
            let (bg,fg)=(palette.base,palette.text);
            ui.screen.doc["canSuggest"] = json!(true);
            let saved = ui.screen.doc["layers"].take();
            ui.screen.doc["layers"] = json!([]);
            c.render(&mut ui, R(0., 0., 1256., 432.));
            let p = c.pixels();
            let r = point(&ui, "suggest");
            assert!(r.2 > 80.);
            assert_eq!(p.rgb(r.0 + 4., r.y()), bg);
            assert_eq!(rgb_count(&p,r,0xff4d49,8),0);
            assert!(rgb_count(&p, R(r.0, r.1, 31., r.3), fg, 35) > 8);
            assert!(rgb_count(&p, R(r.0 + 31., r.1, r.2 - 31., r.3), fg, 35) > 10);
            assert_eq!(p.rgb(r.0 - 9., r.y()), Theme::new(ui.light()).edge);
            let add = point(&ui, "add");
            assert_eq!(r.0 - add.right(), 17.);
            ui.screen.doc["layers"] = saved;
            c.render(&mut ui, R(0., 0., 1256., 432.));
            assert_eq!(point(&ui, "suggest").2, 31.);
            let p = c.pixels();
            let theme = Theme::new(ui.light());
            for id in [
                "prev",
                "play",
                "next",
                "out",
                "in",
                "fit",
                "suggest",
                "split",
            ] {
                let r = point(&ui, id);
                assert_eq!(r.y(), 21.);
                let color = match id {
                    "play" => theme.on_accent,
                    _ => theme.text,
                };
                let center = r.center(17., 17.);
                let count = rgb_count(&p, center, color, 55);
                assert!(count >= 7, "{id} {count}");
                if matches!(id, "prev" | "play" | "next") {
                    let fill = if id == "play" { theme.selected } else { theme.base };
                    assert_eq!(p.rgb(r.x(), r.y() - 10.), fill, "{id}");
                    assert_eq!(p.rgb(r.x(), r.y() - 13.), theme.base, "{id}");
                    assert!(r.3 >= 31.);
                }
            }
            for id in ["add", "mini"] {
                let r = point(&ui, id);
                for (x, w) in [(8., 17.), (r.2 - 20., 12.)] {
                    let n = rgb_count(&p, R(r.0 + x, r.1, w, r.3), theme.muted, 64);
                    assert!(n >= 4, "{id} {x} {n}");
                }
            }
        }
        ui.screen.doc["canSuggest"] = json!(false);
    }
    for width in [816., 1256.] {
        let area = R(0., 0., width, 432.);
        let height = |ui: &Ui| ui.screen.timeline.row_height(&ui.prefs, 0, 0);
        let render = |ui: &mut Ui| c.render(ui, area);
        render(&mut ui);
        let grip = point(&ui, "row_size:0:0");
        ui.down(grip.x(), grip.y(), false, false);
        ui.hover(grip.x(), grip.y() + 17.);
        ui.up(grip.x(), grip.y() + 17.);
        assert_eq!(height(&ui), 82.);
        for compact in [true, false] {
            render(&mut ui);
            if width < 900. {
                assert!(!ui.hits.iter().any(|h| h.id == "mini"));
                right_click_fit(&mut ui);
            } else {
                click(&mut ui, "mini");
            }
            ui.key(36);
            if compact { ui.key(40); }
            ui.key(13);
            render(&mut ui);
            if compact {
                assert_eq!(height(&ui), 34.);
                let grip = point(&ui, "row_size:compact");
                ui.down(grip.x(), grip.y(), false, false);
                ui.hover(grip.x(), grip.y() + 14.);
                assert_eq!(height(&ui), 48.);
                ui.key(27);
                assert_eq!(height(&ui), 34.);
            } else {
                assert_eq!(height(&ui), 82.);
                let grip = point(&ui, "row_size:0:0");
                ui.down(grip.x(), grip.y(), true, false);
                ui.up(grip.x(), grip.y());
                assert_eq!(height(&ui), 65.);
            }
        }
    }
    ui.shutdown();
}
fn pin_pixel(s: &Stroke, dy: usize) -> [u8; 4] {
    let start = (s.head - 8. * s.scale).min(s.left).floor();
    let width = (s.width + 28. * s.scale + 2.).ceil() as u32;
    let mut pixels = vec![0; (width * s.height * 4) as usize];
    let pin = mio_skia::Contour::playhead().unwrap();
    s.paint(&mut pixels, &pin, start, width).unwrap();
    let pos = 4 * (dy * width as usize + (s.head - start) as usize);
    pixels[pos..pos + 4].try_into().unwrap()
}
#[test]
fn skia_heads_dont_overlap_and_warp_ruler_range_and_review_layers() {
    let (mut ui, c) = make();
    let rail = ui.screen.timeline.rail;
    for (theme, hover_color) in [("dark", [85, 85, 85, 85]), ("light", [0, 0, 0, 88])] {
        ui.prefs["theme"] = json!(theme);
        for d in [1., 1.25, 1.5, 2.] {
            ui.dpi = d;
            for (head, hover) in [(0., 0.1), (1., 3.), (6., 5.94), (11.8, 11.9), (12., 11.85)] {
                ui.screen.clock = head;
                ui.hover(px(hover), rail.y());
                let a = ui.stroke().unwrap();
                let b = ui.guide().unwrap();
                assert!(!a.label.is_empty()&&!b.label.is_empty());
                assert!(
                    a.hint_y + 21. <= b.hint_y
                        || a.left + a.width <= b.left
                        || b.left + b.width <= a.left
                );
                assert_eq!(pin_pixel(&a, 160), [255, 155, 87, 255]);
                assert_eq!(pin_pixel(&b, 160), hover_color);
            }
        }
    }
    ui.dpi = 1.;
    ui.prefs["theme"] = json!("dark");
    ui.screen.clock = 0.;
    ui.hover(px(1.), point(&ui, "clip:0:0").y());
    for s in [ui.stroke().unwrap(),ui.guide().unwrap()]{
        assert!(s.label.is_empty()&&s.width==0.&&s.head==s.left);
    }
    ui.hover(-1.,-1.);
    ui.screen.playing=true;
    for head in [0.,1.07,4.02,11.74]{
        ui.screen.clock=head;
        let s=ui.stroke().unwrap();
        assert!(s.label.is_empty()&&s.width==0.&&s.head==s.left);
        assert_eq!(pin_pixel(&s,160),[255,155,87,255]);
    }
    ui.screen.playing=false;
    ui.screen.clock=0.;
    ui.down(px(2.),rail.y(),false,false);
    ui.hover(px(3.),rail.bottom()+5.);
    assert!(!ui.stroke().unwrap().label.is_empty());
    ui.abort();
    ui.screen.clock=0.;
    ui.hover(px(0.) + 2.99, rail.y());
    assert!(ui.guide().is_none());
    ui.screen.timeline.range = [Some(2.), Some(5.)];
    ui.screen.review = json!({"cuts":[[6.,6.5],[9.,11.]],"chosen":[true,false],"selected":0});
    c.render(&mut ui, AREA);
    let p = c.pixels();
    let y = point(&ui, "clip:0:0").1;
    assert_eq!(p.rgb(px(6.25), y + 1.), 0xff7a7a);
    assert_eq!(p.rgb(px(10.), y + 1.), 0x4ddead);
    for x in [px(2.), px(5.)] {
        assert_eq!(p.rgb(x, rail.1 + 23.), 0x579bff)
    }
    assert!(color_close(p.rgb(px(0.), rail.1 + 23.), Theme::new(false).dim, 1));
    let base = Theme::new(ui.light()).base;
    assert_eq!(p.rgb(px(1.5),rail.1+26.),base);
    assert_eq!(p.rgb(12.,rail.bottom()+4.),base);
    // #579BFF at 30/255 then 162/255 over the shared workspace.
    let range = blend_rgb(base, 0x579bff, 1. - (1. - 30./255.) * (1. - 162./255.));
    assert!(rgb_count(&p, R(px(3.), rail.1 + 25., 120., 3.), range, 3) > 80);
    let in_range = p.rgb(px(3.25), y + 7.);
    let outside = p.rgb(px(1.25), y + 7.);
    assert!((in_range & 255) > (outside & 255));
    ui.shutdown();
}
#[test]
fn clip_ramps_tabs_edges_and_hover_only_redraw_grip_changes() {
    let (mut ui, c) = make();
    let clip = point(&ui, "clip:0:0");
    assert_eq!(clip.0, px(0.) + 0.5);
    assert!((clip.2 - 358.4).abs() < 0.001);
    ui.screen.timeline.selection.clear();
    c.render(&mut ui, AREA);
    let p = c.pixels();
    for (id, top, bottom) in [
        ("clip:0:0", 0x3767f3, 0x1034ac),
        ("clip:1:0", 0x603ff9, 0x492de4),
        ("clip:2:0", 0x3774bc, 0x2a62ae),
        ("clip:3:0", 0xc24470, 0xab3061),
    ] {
        let r = point(&ui, id);
        let x = r.0 + 12.;
        assert!(
            color_close(p.rgb(x, r.1 + 2.), top, 6),
            "{id} top {:x}",
            p.rgb(x, r.1 + 2.)
        );
        assert!(
            color_close(p.rgb(x, r.bottom() - 3.), bottom, 6),
            "{id} bottom {:x}",
            p.rgb(x, r.bottom() - 3.)
        );
    }
    ui.hover(clip.x(), clip.y());
    ui.dirty = false;
    ui.hover(clip.x() + 20., clip.y());
    assert!(!ui.dirty && ui.pin_dirty);
    ui.hover(clip.0 + 2., clip.y());
    assert!(ui.dirty);
    c.render(&mut ui, AREA);
    let hot = c.pixels();
    for cx in [clip.0 + 6., clip.right() - 6.] {
        assert!(color_close(hot.rgb(cx, clip.y()), 0xffffff, 2));
        assert_eq!(hot.rgb(cx, clip.1 + 8.), p.rgb(cx, clip.1 + 8.));
    }
    assert_eq!(hot.rgb(clip.0 + 2., clip.y()), p.rgb(clip.0 + 2., clip.y()));
    ui.screen.timeline.selection = vec![(0, 0)];
    ui.hover(clip.x(), clip.y());
    for theme in ["dark", "light"] {
        ui.prefs["theme"] = json!(theme);
        c.render(&mut ui, AREA);
        let pixels = c.pixels();
        let rim = pixels.rgb(clip.x(), clip.1);
        assert!(if theme == "dark" {
            rim >> 16 > 240
        } else {
            rim >> 16 < 50
        });
        assert!(color_close(pixels.rgb(clip.0 + 6., clip.y()), 0xffffff, 2));
        ui.hover(-1., -1.);
        c.render(&mut ui, AREA);
        assert_eq!(c.pixels().rgb(clip.0 + 6., clip.y()), p.rgb(clip.0 + 6., clip.y()));
        ui.hover(clip.x(), clip.y());
    }
    ui.screen.timeline.zoom = 8.;
    ui.screen.timeline.scroll = 1.;
    c.render(&mut ui, AREA);
    let edge = ui.screen.timeline.tracks.0;
    let hit = ui.hit(edge + 2., clip.y()).unwrap();
    assert_eq!(hit.id, "clip:0:0");
    assert_eq!(ui.clip_cursor(Some(&hit), edge + 2.), 3);
    let p = c.pixels();
    assert_eq!(p.rgb(edge + 3., clip.y()), p.rgb(edge + 41., clip.y()));
    ui.shutdown()
}
#[test]
fn zoom_gap_stays_clear_and_inserts_once_on_double_click() {
    let local_keys = crate::ui::tests::raster::LocalKeys::clear();
    let (mut ui, c) = make();
    let first = point(&ui, "row:1:0");
    let second = point(&ui, "row:1:1");
    // Neither the ruler grid nor a hover placeholder should cover empty time.
    let base = Theme::new(ui.light()).base;
    for row in [first, second] {
        let x = px(5.);
        ui.hover(x, row.y());
        assert_eq!(ui.pt.hover, "zoom_gap");
        assert_eq!(ui.hit(x, row.y()).unwrap().tip, ui.text(ZOOM_GAP_TIP));
        c.render(&mut ui, AREA);
        let empty = R(x, row.y() - 6., px(7.) - x - 4., 12.);
        assert_eq!(c.pixels().count(empty, |rgb| rgb != base), 0);
    }
    let rev = ui.rev();
    for modifiers in [4, 8] {
        ui.mouse_modifiers(modifiers);
        ui.screen.clock = 6.;
        ui.down(px(6.), second.y(), true, false);
        ui.up(px(6.), second.y());
        finish(&mut ui);
        assert_eq!(ui.rev(), rev)
    }
    ui.mouse_modifiers(0);
    local_keys.set(&[18]);
    for head in [0., 6.] {
        ui.screen.clock = head;
        ui.down(px(6.), second.y(), true, false);
        ui.up(px(6.), second.y());
        finish(&mut ui);
        assert_eq!(ui.rev(), rev)
    }
    local_keys.set(&[]);
    ui.screen.clock = 0.;
    // The first click seeks. Windows delivers the second press as DBLCLK
    // over the newly positioned playhead.
    ui.down(px(6.), second.y(), false, false);
    ui.up(px(6.), second.y());
    finish(&mut ui);
    near(ui.time(), 6.);
    assert_eq!(ui.rev(), rev);
    ui.down(px(6.), second.y(), true, false);
    ui.up(px(6.), second.y());
    finish(&mut ui);
    assert_eq!(ui.rev(), rev + 1);
    let added = array(&ui.screen.doc["layers"])
        .iter()
        .find(|v| lane(v) == 1 && v["start"] == 6.)
        .unwrap();
    near(num(&added["end"]), 7.);
    ui.shutdown();
}
