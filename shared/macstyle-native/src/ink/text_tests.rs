use super::*;
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0},
            Direct3D11::*,
            Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
        },
    },
    core::Interface,
};

struct Surface {
    ink: Ink,
    rt: ID3D11Texture2D,
    staging: ID3D11Texture2D,
    context: ID3D11DeviceContext,
}
impl Surface {
    fn new() -> Result<Self> {
        unsafe {
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.unwrap();
            let desc = D3D11_TEXTURE2D_DESC {
                Width: 384,
                Height: 144,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as _,
                ..Default::default()
            };
            let (mut rt, mut staging) = (None, None);
            device.CreateTexture2D(&desc, None, Some(&mut rt))?;
            device.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as _,
                    ..desc
                },
                None,
                Some(&mut staging),
            )?;
            let rt = rt.unwrap();
            Ok(Self {
                ink: Ink::new(rt.cast()?)?,
                rt,
                staging: staging.unwrap(),
                context: context.unwrap(),
            })
        }
    }
    fn occupied(&self) -> Result<Vec<(usize, usize)>> {
        let mut out = vec![];
        unsafe {
            self.context.CopyResource(&self.staging, &self.rt);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            for y in 0..144 {
                let row = std::slice::from_raw_parts(
                    map.pData.cast::<u8>().add(y * map.RowPitch as usize),
                    384 * 4,
                );
                for x in 0..384 {
                    if row[4 * x + 3] > 0 {
                        out.push((x, y));
                    }
                }
            }
            self.context.Unmap(&self.staging, 0);
        }
        Ok(out)
    }
}

fn family(layout: &IDWriteTextLayout, index: u32) -> Result<String> {
    let mut buf = [0u16; 128];
    unsafe { layout.GetFontFamilyName(index, &mut buf, None)? }
    Ok(String::from_utf16_lossy(
        buf.split(|&n| n == 0).next().unwrap(),
    ))
}

#[test]
fn timeline_fluent_and_mdl2_font_fallbacks_keep_icon_utf16_ranges() -> Result<()> {
    let surface = Surface::new()?;
    let ink = &surface.ink;
    let mut fonts = None;
    unsafe { ink.write.GetSystemFontCollection(&mut fonts, false)? }
    let fonts = fonts.unwrap();
    let missing = "MacStyle Unavailable Icon Family";
    let names = families(&ink.write);
    let mut installed_faces = 0;
    for face in ICON_FAMILIES {
        let Some(name) = installed(&fonts, &[missing, face], '\u{e710}') else {
            continue;
        };
        assert_eq!(name.to_string_lossy(), face);
        installed_faces += 1;
    }
    assert!(installed_faces > 0);
    let unique: std::collections::HashSet<_> = CONTROL_ICONS.iter().collect();
    assert_eq!(unique.len(), CONTROL_ICONS.len());
    for &c in CONTROL_ICONS {
        let text = format!("A🎬{c}中B");
        let label = layout(ink, &text, R(0., 0., 200., 30.), 48, true, 0)?;
        let expected = installed(&fonts, &ICON_FAMILIES, c).unwrap();
        assert_eq!(family(&label, 3)?, expected.to_string_lossy());
        assert_eq!(family(&label, 5)?, names.latin.to_string_lossy());
        unsafe {
            ink.rt.BeginDraw();
            ink.rt.Clear(Some(&Default::default()));
            ink.text(
                &c.to_string(),
                R(0., 0., 32., 32.),
                14.,
                false,
                1,
                0xffffff,
                1.,
            )?;
            ink.rt.EndDraw(None, None)?;
        }
        assert!(surface.occupied()?.len() > 3, "empty icon {c:?}");
    }
    eprintln!(
        "U006 installed icon faces={installed_faces}, glyphs={}",
        CONTROL_ICONS.len()
    );
    Ok(())
}

#[test]
fn installed_families_and_utf16_han_runs_preserve_latin_and_emoji() -> Result<()> {
    let s = Surface::new()?;
    let ink = &s.ink;
    let names = families(&ink.write);
    let mut fonts = None;
    unsafe { ink.write.GetSystemFontCollection(&mut fonts, false)? }
    let fonts = fonts.unwrap();
    let missing = "MacStyle Unavailable Family For Test";
    assert!(installed(&fonts, &[missing], 'A').is_none());
    let latin = names.latin.to_string_lossy();
    assert_eq!(
        installed(&fonts, &[missing, &latin], 'A').unwrap(),
        names.latin
    );
    if installed(&fonts, &LATIN[..1], 'A').is_some() {
        assert_eq!(latin, LATIN[0])
    }
    if installed(&fonts, &HAN[..1], '中').is_some() {
        assert_eq!(names.han.as_ref().unwrap().to_string_lossy(), HAN[0])
    }
    eprintln!(
        "U006 English={latin}; Chinese={:?}",
        names.han.as_ref().map(|n| n.to_string_lossy())
    );
    for bold in [false, true] {
        let label = layout(ink, "M🎬中文，𠀀Z", R(0., 0., 200., 30.), 52, bold, 0)?;
        for pos in [0, 1, 8] {
            assert_eq!(family(&label, pos)?, latin)
        }
        for pos in [3, 4, 5, 6] {
            let mut locale = [0u16; 32];
            unsafe { label.GetLocaleName(pos, &mut locale, None)? }
            let locale = String::from_utf16_lossy(locale.split(|&c| c == 0).next().unwrap());
            assert!(locale.eq_ignore_ascii_case("zh-CN"), "locale={locale}");
            if let Some(han) = &names.han {
                assert_eq!(family(&label, pos)?, han.to_string_lossy())
            }
        }
    }
    Ok(())
}

#[test]
fn warp_character_ellipsis_keeps_mixed_labels_in_physical_bounds_and_reuses_layouts() -> Result<()>
{
    let surface = Surface::new()?;
    let ink = &surface.ink;
    let value = "自定义剪辑 Track 93 · 中文素材，混合标题 ".repeat(32);
    let box_dip = R(7.35, 4.6, 125.85, 29.4);
    for dpi in [96., 120., 129.6, 144., 168., 192.] {
        let r = snap(box_dip, dpi, dpi);
        let edges = r.abs().map(|v| v * dpi / 96.);
        assert!(edges.iter().all(|&v| (v - v.round()).abs() < 0.0001));
        unsafe {
            ink.rt.SetDpi(dpi, dpi);
            ink.rt.BeginDraw();
            ink.rt.Clear(Some(&D2D1_COLOR_F::default()));
        }
        ink.text(&value, box_dip, 13., false, 0, 0xffffff, 1.)?;
        let key = (value.clone(), 52, r.2.to_bits(), r.3.to_bits(), false, 0);
        let cached = ink.texts.borrow()[&key].clone();
        ink.text(&value, box_dip, 13., false, 0, 0xffffff, 1.)?;
        assert_eq!(cached, ink.texts.borrow()[&key]);
        unsafe {
            ink.rt.EndDraw(None, None)?;
            let mut metrics = [DWRITE_LINE_METRICS::default()];
            let mut count = 0;
            cached.GetLineMetrics(Some(&mut metrics), &mut count)?;
            assert_eq!(count, 1);
            assert!(metrics[0].isTrimmed.as_bool());
            assert_eq!(cached.GetWordWrapping(), DWRITE_WORD_WRAPPING_NO_WRAP);
            let mut trim = DWRITE_TRIMMING::default();
            let mut sign = None;
            cached.GetTrimming(&mut trim, &mut sign)?;
            assert_eq!(trim.granularity, DWRITE_TRIMMING_GRANULARITY_CHARACTER);
            assert!(sign.is_some());
        }
        let visible = surface.occupied()?;
        assert!(visible.len() > 120);
        let [l, t, r, b] = edges.map(|v| v.round() as usize);
        assert!(
            visible
                .iter()
                .all(|&(x, y)| (l..r).contains(&x) && (t..b).contains(&y))
        );
        eprintln!("U006 dpi={dpi} pixels={} clipped=0", visible.len());
    }
    let short = layout(ink, "字幕 S", R(0., 0., 110., 20.), 48, false, 1)?;
    let mut lines = [DWRITE_LINE_METRICS::default()];
    unsafe { short.GetLineMetrics(Some(&mut lines), &mut 0)? }
    assert!(!lines[0].isTrimmed.as_bool());
    Ok(())
}

#[test]
fn warp_tooltip_wraps_preserves_explicit_breaks_and_flips_at_edges() -> Result<()> {
    let surface = Surface::new()?;
    let ink = &surface.ink;
    let colors = [0x242424, 0x343434, 0xf1f1f1];
    for (tip, min_lines) in [
        ("一\r\nTwo\n三\nFour", 4),
        (
            "字幕和快捷键  A very long tool tip for a narrow viewport with mixed languages and a shortcut",
            2,
        ),
    ] {
        for xy in [[-1., -2.], [383., 143.]] {
            unsafe {
                ink.rt.BeginDraw();
                ink.rt.Clear(Some(&D2D1_COLOR_F::default()));
            }
            let r = ink.tooltip(tip, xy, [384., 144.], colors, 1.)?.unwrap();
            unsafe {
                ink.rt.EndDraw(None, None)?;
            }
            assert!(
                r.0 >= 5. && r.1 >= 5. && r.right() <= 379. && r.bottom() <= 139.,
                "{r:?}"
            );
            if xy[1] > 140. {
                assert!(r.bottom() <= xy[1] - 8.);
            }
            let cache = ink.texts.borrow();
            let label = &cache[&(
                tip.to_string(),
                52,
                354f32.to_bits(),
                120f32.to_bits(),
                false,
                TIP,
            )];
            let mut m = DWRITE_TEXT_METRICS::default();
            unsafe {
                label.GetMetrics(&mut m)?;
            }
            assert!(m.lineCount >= min_lines, "{m:?}");
            let visible = surface.occupied()?;
            assert!(visible.len() > 250);
            assert!(
                visible
                    .iter()
                    .all(|&(x, y)| x >= 4 && x < 380 && y >= 4 && y < 140)
            );
        }
    }
    assert_eq!(ink.texts.borrow().len(), 2);
    assert!(ink.tooltip("x", [0., 0.], [6., 8.], colors, 1.)?.is_none());
    Ok(())
}

#[test]
fn rolling_digit_blur_expands_ink_and_stays_local_at_fractional_dpi() -> Result<()> {
    let target = Surface::new()?;
    let ink = &target.ink;
    for dpi in [96., 144.] {
        let render = |blur: f32| -> Result<Vec<(usize, usize)>> {
            unsafe {
                ink.rt.SetDpi(dpi, dpi);
                ink.rt.BeginDraw();
                ink.rt.Clear(None);
                ink.clip(R(40., 12., 60., 68.));
                ink.digit(8, [70., 46.], [0.; 2], 28., true, 0xffffff, 1., blur);
                ink.pop();
                ink.rt.EndDraw(None, None)?;
            }
            target.occupied()
        };
        let a = render(0.)?;
        let b = render(1.)?;
        assert!(
            a.len() > 60 && b.len() > a.len(),
            "expected local Gaussian coverage at {dpi} DPI, {} vs {}",
            a.len(),
            b.len()
        );
        assert!(
            b.iter()
                .all(|&(x, y)| x >= 40 && x < 150 && y >= 12 && y < 120)
        );
        assert_eq!(a, render(0.)?);
    }
    Ok(())
}
