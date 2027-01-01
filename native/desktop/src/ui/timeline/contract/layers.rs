//! Independent reference values from TimelineDrawing.LayerStyle,
//! TimelineAppearance.DrawTrimTab and TimelineDrawing.OnRender.
use super::*;

fn project() -> (Ui, Canvas) {
    let (mut ui, c) = make();
    let session = {
        let mut lock = ui.host.editor.lock().unwrap();
        let e = lock.as_mut().unwrap();
        let mut d = e.history.current().to_document();
        d["Audio"] =
            json!([{"Path":"fixture.wav","Start":1.,"In":0.,"Out":3.,"Speed":1.,"Volume":1.}]);
        e.commit(mio_core::model::Model::parse(d).unwrap());
        e.session()
    };
    ui.install(session, false);
    ui.screen.clock = 10.;
    c.render(&mut ui, AREA);
    (ui, c)
}
fn mix(a: u32, b: u32, amount: f32) -> u32 {
    [0, 8, 16]
        .into_iter()
        .map(|s| {
            let x = ((a >> s) & 255) as f32;
            let y = ((b >> s) & 255) as f32;
            ((x + (y - x) * amount).round() as u32) << s
        })
        .sum()
}
fn check(label: &str, actual: u32, expected: u32, epsilon: u32) {
    for shift in [0, 8, 16] {
        let a = (actual >> shift) & 255;
        let b = (expected >> shift) & 255;
        assert!(
            a.abs_diff(b) <= epsilon,
            "{label} got {actual:06x}, want {expected:06x}"
        );
    }
}
fn color(k: usize, u: f32) -> u32 {
    let (a, z) = [
        (0x3767f3, 0x1034ac),
        (0x603ff9, 0x492de4),
        (0x3774bc, 0x2a62ae),
        (0xc24470, 0xab3061),
        (0x27897b, 0x1b665b),
    ][k];
    if k != 0 {
        mix(a, z, u)
    } else if u < 0.5 {
        mix(a, 0x1845d8, u * 2.)
    } else {
        mix(0x1845d8, z, u * 2. - 1.)
    }
}

// Use a controlled frame delta and the same motion ownership as Ui::draw.
fn step(ui: &mut Ui, c: &Canvas, dt: f32) -> Pixels {
    c.draw(ui, |ui, b| {
        b.dt = if ui.effects { dt } else { 1. };
        std::mem::swap(&mut ui.motion, b.motion);
        for entry in b.motion.values_mut() { entry.used = false }
        b.k.rect(AREA, b.t.base, 1., 0.);
        ui.timeline(b, R(-8., 0., AREA.2 + 16., AREA.3));
        ui.animation = b.more;
        b.motion.retain(|_, v| v.used);
        std::mem::swap(&mut ui.motion, b.motion);
    });
    c.pixels()
}

#[test]
fn zoom_clips_keep_full_height_and_labels_with_or_without_selection() {
    let (mut ui, c) = make();
    ui.effects = true;
    let zoom = point(&ui, "clip:1:0");
    for selected in [false, true, false] {
        ui.screen.timeline.selection = if selected { vec![(1, 0)] } else { vec![] };
        let pixels = step(&mut ui, &c, 0.016);
        assert_eq!(point(&ui, "clip:1:0"), zoom);
        let column = R(zoom.0 + 18., zoom.1, 1., zoom.3);
        assert!(pixels.count(column, |color| color & 255 > 175) >= zoom.3 as usize - 1);
        // Sample the title and zoom value separately, away from the outline and grips.
        for y in [zoom.y() - 8., zoom.y() + 8.] {
            let label = R(zoom.x() - 18., y - 6., 48., 12.);
            assert!(pixels.count(label, |color| color >> 16 > 155) > 15);
        }
        if selected && let Some(root) = std::env::var_os("MIO_HUD_PROOF") {
            let raw = unsafe {
                std::slice::from_raw_parts(pixels.data.as_ptr().cast(), pixels.data.len() * 4)
            };
            crate::verify::observe::save(&std::path::PathBuf::from(root).join("zoom-full.png"),
                raw, AREA.2 as usize, AREA.3 as usize, pixels.width * 4).unwrap();
        }
    }
    ui.shutdown();
}

#[test]
fn warp_hover_fades_one_clip_and_never_eases_drag_or_hit_bounds() {
    let (mut ui, c) = make();
    ui.effects = true;
    ui.screen.timeline.selection.clear();
    let clip = point(&ui, "clip:0:0");
    let sample = |p: &Pixels| p.rgb(clip.0 + 6., clip.y()) >> 16;
    let base = sample(&step(&mut ui, &c, 0.05));
    ui.hover(clip.x(), clip.y());
    let mid = sample(&step(&mut ui, &c, 0.05));
    assert!(ui.animation);
    let full = sample(&step(&mut ui, &c, 0.12));
    assert!(base < mid && mid < full);
    assert!(!ui.animation);
    ui.hover(-1., -1.);
    step(&mut ui, &c, 0.016);
    let out = sample(&step(&mut ui, &c, 0.08));
    assert!(base < out && out < full);
    assert_eq!(sample(&step(&mut ui, &c, 0.08)), base);
    assert!(!ui.animation);
    for id in ["clip:0:0", "clip:0:1", "clip:0:2", "clip:0:0"] {
        let r = point(&ui, id);
        ui.hover(r.0 + 4., r.y());
        step(&mut ui, &c, 0.012);
        assert_eq!(ui.motion.keys().filter(|k| k.starts_with("clip:")).count(), 1);
        assert_eq!(ui.hit(r.0 + 4., r.y()).unwrap().r, r);
    }
    ui.down(clip.x(), clip.y(), false, false);
    ui.hover(px(5.), clip.y());
    step(&mut ui, &c, 0.001);
    // Capture locks the overlay at its visible endpoint without scheduling a tween.
    assert_eq!(ui.motion["clip:0:0"].phase().0, 1.);
    assert!(!ui.animation);
    assert_eq!(point(&ui, "clip:0:0"), clip);
    ui.abort();
    ui.shutdown();
}

#[test]
fn warp_row_grip_and_frame_entry_reach_idle_and_respect_reduced_motion() {
    let (mut ui, c) = make();
    ui.effects = true;
    let grip = point(&ui, "row_size:0:0");
    // The resize stripe is hidden until hover. Sample inside the narrow
    // handle irrespective of which scanline contains its rounded centre.
    let blue = |p: &Pixels| {
        (-3..=2).map(|dy| p.rgb(grip.x(), grip.y() + dy as f32) & 255).max().unwrap()
    };
    let base = blue(&step(&mut ui, &c, 0.04));
    assert_eq!(base, Theme::new(ui.light()).base & 255);
    ui.hover(grip.x(), grip.y());
    let mid = blue(&step(&mut ui, &c, 0.04));
    assert!(base < mid && mid < 255 && ui.animation);
    assert_eq!(point(&ui, "row_size:0:0"), grip);
    ui.effects = false;
    assert_eq!(blue(&step(&mut ui, &c, 0.001)), 255);
    assert!(!ui.animation);
    let clock = point(&ui, "frame_entry");
    let before = step(&mut ui, &c, 0.01).rgb(clock.x(), clock.y());
    ui.hover(clock.x(), clock.y());
    let after = step(&mut ui, &c, 0.01);
    assert_ne!(before, after.rgb(clock.x(), clock.y()));
    assert_eq!(blue(&after), base);
    assert_eq!(point(&ui, "frame_entry"), clock);
    assert!(!ui.animation);
    ui.shutdown();
}

#[test]
fn five_lane_gradient_tab_order_notch_range_and_hover_match_frozen_paints() {
    let (mut ui, c) = project();
    let base = c.pixels();
    for k in 0..5 {
        let id = format!("clip:{k}:0");
        let r = point(&ui, &id);
        let ramp = |y: f32| color(k, (y.floor() + 0.5 - r.1) / r.3);
        for y in [r.1 + 2., r.y(), r.bottom() - 3.] {
            check(&id, base.rgb(r.0 + 10., y), ramp(y), 2);
        }
        for chosen in [false, true] {
            ui.screen.timeline.selection = if chosen { vec![(k, 0)] } else { vec![] };
            ui.screen.timeline.range = [Some(0.), Some(11.)];
            for left in [true, false] {
                let x = if left { r.0 + 6. } else { r.right() - 6. };
                ui.hover(x, r.y());
                assert_eq!(ui.pt.hover, id);
                c.render(&mut ui, AREA);
                let p = c.pixels();
                let y = r.y().floor();
                let inset = (r.3 * 0.16).clamp(4.5, 6.);
                for cx in [r.0 + inset, r.right() - inset] {
                    // Both ends appear over the selection range even when the
                    // pointer is only at one end. No permanent end caps.
                    check(&id, base.rgb(cx, y), ramp(y), 2);
                    check(&id, p.rgb(cx, y), 0xffffff, 3);
                }
                for x in [r.0 + 2., r.right() - 2.] {
                    check(&id, p.rgb(x, y), mix(ramp(y), 0x579bff, 30. / 255.), 3);
                }
            }
        }
        ui.screen.timeline.selection.clear();
        ui.screen.timeline.range = [None, None];
    }
    ui.pt.focus = "clip:4:0".into();
    ui.key(13);
    assert_eq!(ui.screen.timeline.selection, [(4, 0)]);
    assert_eq!(ui.proof()["right"], "mix");
    assert!(ui.screen.music_properties);
    near(ui.time(), 1.);
    ui.shutdown();
}

#[test]
fn marquee_warp_four_layer_types_ctrl_reverse_and_scrolled_pinned_video() {
    let (mut ui, c) = project();
    let zoom = point(&ui, "clip:1:0");
    let audio = point(&ui, "clip:4:0");
    let top = point(&ui, "clip:0:0");
    let start = (px(5.), zoom.y());
    let end = (px(0.25), audio.y());
    let expected = [(1, 0), (1, 1), (2, 0), (3, 0), (3, 1), (4, 0)];
    let rev = ui.rev();
    for (a, z, ctrl) in [(start, end, true), (end, start, false)] {
        ui.screen.timeline.selection = vec![(2, 1)];
        ui.mouse_modifiers(if ctrl { 8 } else { 0 });
        c.render(&mut ui, AREA);
        let before = c.pixels();
        ui.down(a.0, a.1, false, false);
        ui.hover(z.0, z.1);
        let area = ui.pt.gesture.as_ref().unwrap().marquee.unwrap();
        assert_eq!(area, R(end.0, start.1, start.0 - end.0, end.1 - start.1));
        c.render(&mut ui, AREA);
        let after = c.pixels();
        // The fill overlaps empty stretches of several lanes. Check both
        // sides of the 1-DIP border and the pinned row outside the marquee.
        let x = px(4.5);
        for y in [zoom.bottom() - 4., point(&ui, "clip:2:0").y(), audio.1 + 4.] {
            let reference = mix(before.rgb(x, y), 0x4886ff, 40. / 255.);
            check("marquee", after.rgb(x, y), reference, 2);
        }
        let y = point(&ui, "clip:2:0").y();
        let x = start.0;
        check(
            "outer edge",
            after.rgb(x, y),
            mix(before.rgb(x, y), 0x579bff, 0.5),
            3,
        );
        check("uncovered", after.rgb(x + 2., y), before.rgb(x + 2., y), 0);
        check("pin", after.rgb(x, top.y()), before.rgb(x, top.y()), 0);
        ui.up(z.0, z.1);
        let ids = &ui.screen.timeline.selection;
        assert_eq!(ids.len(), expected.len() + usize::from(ctrl), "{ids:?}");
        for i in expected {
            assert!(ids.contains(&i), "{ids:?}")
        }
        assert_eq!(ids.contains(&(2, 1)), ctrl);
        assert_eq!(ui.rev(), rev);
    }
    ui.mouse_modifiers(0);
    ui.screen.timeline.selection.clear();
    ui.screen.timeline.vertical = 72.;
    let cropped = R(0., 0., AREA.2, 294.);
    c.render(&mut ui, cropped);
    assert_eq!(point(&ui, "clip:0:0"), top);
    let y = point(&ui, "clip:4:0").y();
    ui.down(px(5.), y, false, false);
    ui.hover(px(0.2), top.y());
    let ids = &ui.screen.timeline.selection;
    assert!(
        ids.contains(&(4, 0)) && ids.contains(&(2, 0)) && ids.contains(&(1, 1)),
        "{ids:?}"
    );
    assert!(
        !ids.contains(&(1, 0)) && !ids.iter().any(|id| id.0 == 0),
        "{ids:?}"
    );
    ui.abort();
    assert!(ui.screen.timeline.selection.is_empty());
    near(ui.time(), 10.);
    ui.shutdown()
}

#[test]
fn label_reveals_retrace_the_drag_without_animation_state() {
    let c = Canvas::new(512, 424);
    let models = [
        json!({"speed":1.25}),
        json!({"label":"1.8× · 自动"}),
        json!({"label":"放大画面，查看每一个细节"}),
        json!({"label":"玻璃放大"}),
        json!({"label":"Studio · Piano.wav"}),
    ];
    let draw = |space: f32, k: usize, dt: f32| {
        c.frame(2., false, false, |b| {
            b.dt = dt;
            let r = R(10., 10., space + 20., 38.);
            labels::clip_label(b, k, 0, &models[k], r, 4., false, 1.);
            assert!(!b.more && b.motion.is_empty());
        })
    };
    for (k, min) in [(0, "1.25×"), (1, "1.8×"), (2, ""), (3, ""), (4, "")] {
        let end = if k < 2 { c.ink.text_width(min, 12., false) } else { 25. };
        let peak = |p: &Pixels| p.data.iter().map(|v| v >> 24).max().unwrap();
        assert_eq!(peak(&draw(10., k, 0.016)), 0);
        let mid = draw(end - 6., k, 0.016);
        let full = draw(end, k, 0.016);
        assert!((65..210).contains(&peak(&mid)), "lane {k} alpha {}", peak(&mid));
        assert!(peak(&full) > 220);
        assert!(mid.data == draw(end - 6., k, 0.003).data);
        if k < 2 {
            assert!(full.data == draw(end, k, 1.).data);
            assert_eq!(peak(&draw(end - 6., k, 1.)), 0);
        }
    }
    // The rate stays opaque while its neighbors change, including in a
    // compact, backed clip above a filmstrip. No state is left on reversal.
    for (lane, backing) in [(0, true), (1, false)] {
        let render = |w: f32| {
            c.frame(1.5, false, true, |b| {
                b.dt = 0.016;
                labels::clip_label(b, lane, 0, &models[lane], R(8., 8., w, 30.), 4., backing, 1.);
            })
        };
        for w in [85., 108., 122., 139., 153.] {
            let p = render(w);
            assert!(p.count(R(8., 8., w, 30.), |rgb| rgb >> 16 > 205) > 10);
            let _ = render(w + 24.);
            assert!(p.data == render(w).data);
        }
    }
    let Some(folder) = std::env::var_os("MIO_LABEL_FRAMES") else { return };
    for frame in 0..=160 {
        let progress = (frame as f32 / 160. * std::f32::consts::PI).sin().powi(2);
        let width = 210. - 184. * progress;
        let pixels = c.frame(2., false, false, |b| {
            b.dt = 1. / 50.;
            b.k.rect(R(0., 0., 256., 212.), 0x111113, 1., 0.);
            let mut y = 10.;
            for (k, model) in models.iter().enumerate() {
                let height = [34., 40., 28., 28., 30.][k];
                let r = R(16., y, width, height);
                b.k.rect(R(10., y - 1., 236., height + 2.), 0x1b1b1e, 1., 7.);
                b.k.clip_paint(r, k, false, 1.);
                labels::clip_label(b, k, 0, model, r, 4., false, 1.);
                b.k.clip_paint(r, k, true, 1.);
                b.k.clip_tabs(r, r, true, Some("right"), 1.);
                y += height + 8.;
            }
        });
        let raw = unsafe { std::slice::from_raw_parts(pixels.data.as_ptr().cast(), pixels.data.len() * 4) };
        let path = std::path::PathBuf::from(&folder).join(format!("labels-{frame:03}.png"));
        crate::verify::observe::save(&path, raw, 512, 424, 2048).unwrap();
    }
}

#[test]
fn dwrite_caption_mark_music_trim_and_video_zoom_metadata_priority() {
    let (mut ui, c) = make();
    let mut id = 0;
    for en in [true, false] {
        for d in [1., 1.25, 1.5, 2.] {
            for k in 2..=4 {
                id += 1;
                let source = format!("{id} 双语|文\r\n本🎬\u{2028}{}", "Example ".repeat(50));
                let flat = format!("{id} 双语|文 本🎬 {}", "Example ".repeat(50));
                let model = if k == 3 {
                    json!({"label":"文字","text":source})
                } else {
                    json!({"label":source})
                };
                let area = R(15., 18., 110., 27.);
                for dt in [1., 1./60.] {
                    let p = c.frame(d, false, en, |b| {
                        b.dt = dt;
                        labels::clip_label(b, k, 0, &model, area, 1., false, 1.)
                    });
                    if dt==1. { assert!(c.ink.centered_label_trimmed(&flat)); }
                    let mut count = 0;
                    for (n, px) in p.data.iter().enumerate() {
                        if *px == 0 { continue; }
                        count += 1;
                        let x = (n % p.width) as f32 / d;
                        let y = (n / p.width) as f32 / d;
                        assert!((24.5..115.5).contains(&x) && (21.5..41.5).contains(&y));
                    }
                    assert!(count > 60);
                }
            }
        }
    }
    let model = json!({"speed":0.75,"label":"1.8× · 自动"});
    for (k, value, detail, illustration, name) in [
        (
            0,
            "0.75×",
            "4s   ·   0.75×",
            "4s   \u{ec49} 0.75×",
            "\u{e8b2}  Clip 1",
        ),
        (
            1,
            "1.8×",
            "1.8×   ·   Auto",
            "\u{e721} 1.8×   \u{e962} Auto",
            "Zoom 1",
        ),
    ] {
        for label in [value, detail, illustration] {
            let width = c.ink.text_width(label, 12., false);
            let area = R(16., 16., width + 20., 34.);
            let p = c.frame(1., false, true, |b| {
                labels::clip_label(b, k, 0, &model, area, 4., false, 1.)
            });
            let expected = c.ink_frame(1., |ink| {
                let row = area.center(width, 18.);
                if label != illustration {
                    ink.text(label, row, 12., false, 1, 0xffffff, 1.).unwrap();
                    return;
                }
                // The font still provides the advance. The illustrated row
                // uses native symbols, including both icons on a zoom clip.
                let parts: &[(&str, &str)] = if k == 0 {
                    &[("4s", ""), ("\u{ec49}", "speed"), ("0.75×", "")]
                } else {
                    &[("\u{e721}", "searchShelf"), ("1.8×", ""), ("\u{e962}", "mouse"), ("Auto", "")]
                };
                for &(word, icon) in parts {
                    let end = label.find(word).unwrap() + word.len();
                    let right = row.0 + ink.text_width(&label[..end], 12., false);
                    let w = ink.text_width(word, 12., false);
                    let cell = R(right - w - 1., row.1, w + 2., row.3);
                    if icon.is_empty() {
                        ink.text(word, cell, 12., false, 1, 0xffffff, 1.).unwrap();
                    } else {
                        ink.icon(icon, cell, 14., 0xffffff, 1.);
                    }
                }
            });
            assert!(p.data == expected.data, "{label}");
            if label != illustration {
                assert!(!c.ink.centered_label_trimmed(label));
            } else {
                for text in [value, if k == 0 { "4s" } else { "Auto" }] {
                    assert!(!c.ink.centered_label_trimmed(text));
                }
            }
        }
        for (w, h) in [(30., 42.), (500., 15.)] {
            let p = c.frame(1., false, true, |b| {
                labels::clip_label(b, k, 0, &model, R(16., 16., w, h), 4., false, 1.)
            });
            assert!(p.data.iter().all(|px| *px == 0));
        }
        let tall = R(8., 8., 320., 36.);
        let p = c.frame(2., false, true, |b| {
            labels::clip_label(b, k, 0, &model, tall, 4., false, 1.)
        });
        if k == 0 {
            for word in ["Clip", "1"] {
                assert!(!c.ink.centered_label_trimmed(word));
            }
            let w = c.ink.text_width(name, 11.5, false);
            let icon = R(tall.x() - w * 0.5, tall.y() - 16., 12., 16.);
            assert!(p.count(icon, |px| px > 0) > 45);
        } else {
            assert!(!c.ink.centered_label_trimmed(name));
        }
        assert!(p.count(R(8., 8., 320., 17.), |px| px > 0) > 150);
        assert!(p.count(R(8., 27., 320., 17.), |px| px > 0) > 150);
        if k == 1 {
            let badge = R(
                (tall.x() - c.ink.text_width(name, 11.5, false) * 0.5 - 8.).round_ties_even(),
                tall.y() - 13.5,
                11.,
                11.,
            );
            let in_icon = p.count(badge.pad(2.), |px| px & 255 > 64);
            assert!(in_icon > 40 && in_icon < 130, "{in_icon}");
            p.near(badge.0 + 4., badge.1 + 4., 0xdbd6ff, 255);
            p.near(badge.0 + 8., badge.1 + 8., 0, 0);
        }
    }
    ui.shutdown();
}
