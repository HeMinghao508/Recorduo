use super::*;
use windows::Win32::{
    Foundation::HMODULE,
    Graphics::{
        Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0},
        Direct3D11::*,
        Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
    },
};

#[test]
fn film_anchor_survives_partial_viewport_and_doubled_speed() {
    let source = [2., 2. / 100., 12.];
    let rect = R(0., 0., 400., 56.);
    let all = tiles(rect, rect, 56., 100., source, 24);
    let part = tiles(
        R(-195., 0., 400., 56.),
        R(0., 0., 150., 56.),
        56.,
        100.,
        source,
        24,
    );
    assert_eq!(part.len(), 3);
    for (i, p) in part.iter().enumerate() {
        let Piece::Tile(dest, frame) = p else {
            panic!()
        };
        let Piece::Tile(full, expected) = all[i + 1] else {
            panic!()
        };
        assert_eq!(*frame, expected);
        assert_eq!(dest.0, full.0 - 195.);
        // Source covers 8 s, project covers 4 s at 100 DIP/s.
        let left = (dest.0 + 195.) as f64 / 100.;
        assert_eq!(*frame, ((2. + left * 2.) / 12. * 24.) as usize);
    }
}

#[test]
fn distant_origin_preserves_individual_visible_tiles() {
    let rect = R(-2_000_000_000., 0., 4_000_000_000., 60.);
    let visible = R(0., 0., 250., 60.);
    let parts = tiles(rect, visible, 60., 50., [0., 600_000. / 4e9, 600_000.], 32);
    assert_eq!(parts.len(), 5);
    for (k, part) in parts.iter().enumerate() {
        let Piece::Tile(dest, _) = part else { panic!() };
        assert_eq!(dest.0, 50. * k as f32);
    }
}

#[test]
fn warp_static_replay_and_forced_fallback_match_direct_pixels() -> Result<()> {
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
        let (device, context) = (device.unwrap(), context.unwrap());
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 192,
            Height: 96,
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
        let (mut texture, mut staging) = (None, None);
        device.CreateTexture2D(&desc, None, Some(&mut texture))?;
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
        let (texture, staging) = (texture.unwrap(), staging.unwrap());
        let ink = Ink::new(texture.cast()?)?;
        let atlas = [Picture::new((
            2,
            2,
            vec![
                0xff, 0x75, 0x11, 0xff, 0xa5, 0x22, 0x88, 0xff, 0x2a, 0xf1, 0x91, 0xff, 0x3f, 0x51,
                0xa9, 0xff,
            ],
        ))];
        let mut cache = Strips::default();
        let mut builds = 0;
        let mut baseline = vec![];
        for pass in 0..6 {
            let revision = if pass == 5 { 2 } else { 1 };
            let dpi = if pass >= 3 { 144. } else { 120. };
            ink.rt.SetDpi(dpi, dpi);
            ink.rt.BeginDraw();
            ink.rt.Clear(Some(&D2D1_COLOR_F::default()));
            cache.begin(&ink, revision);
            if pass == 2 || pass == 3 {
                cache.direct = pass == 2
            }
            let rect = R(5.5, 3., 110., 38.);
            let source = [0., 8. / 110., 8.];
            let key = Key::Film {
                rect,
                visible: rect,
                height: 38.,
                width: 36.,
                source,
                id: 1,
                len: 1,
            };
            ink.clip(rect);
            cache.draw(&ink, &atlas, key, || {
                builds += 1;
                tiles(rect, rect, 38., 36., source, 1)
            });
            ink.pop();
            let key = Key::Wave {
                rect,
                range: [0., 1.],
                times: [0.; 2],
                tracks: [(1, 2400, 1.); 2],
                color: 0x87dcff,
            };
            cache.draw(&ink, &[], key, || {
                builds += 1;
                (0..57)
                    .map(|x| {
                        Piece::Bar(
                            R(3.25 + 2. * x as f32, 42.25, 1.4, 1. + (x % 15) as f32),
                            0x87dcff,
                        )
                    })
                    .collect()
            });
            cache.finish();
            ink.rt.EndDraw(None, None)?;
            assert_eq!(builds, [2, 2, 2, 4, 4, 6][pass]);
            if pass == 1 || pass == 4 {
                eprintln!(
                    "U075 WARP lists={}, reused strips={}, commands={}",
                    cache.items.iter().filter(|x| x.list.is_some()).count(),
                    cache.count,
                    cache.cost
                );
                assert!(cache.direct || cache.items[0].list.is_some());
                assert!(cache.items[1].list.is_none());
            }
            context.CopyResource(&staging, &texture);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let data = (0..96)
                .flat_map(|y| {
                    std::slice::from_raw_parts(
                        map.pData.cast::<u8>().add(y * map.RowPitch as usize),
                        192 * 4,
                    )
                    .iter()
                    .copied()
                })
                .collect::<Vec<_>>();
            context.Unmap(&staging, 0);
            if pass == 0 || pass == 3 {
                assert!(data.iter().filter(|&&b| b != 0).count() > 4000);
                baseline = data;
            } else {
                let split = if dpi == 120. { 52 } else { 62 };
                for (name, y0, y1) in [("film", 0, split), ("wave", split, 96)] {
                    let range = y0 * 192 * 4..y1 * 192 * 4;
                    let delta = baseline[range.clone()]
                        .iter()
                        .zip(&data[range])
                        .map(|(&a, &b)| a.abs_diff(b));
                    eprintln!(
                        "U075 pass {pass} {name} different={} max_channel_delta={}",
                        delta.clone().filter(|&d| d > 0).count(),
                        delta.max().unwrap_or(0)
                    );
                }
                assert_eq!(
                    baseline.iter().zip(&data).filter(|(a, b)| a != b).count(),
                    0,
                    "pass {pass}"
                );
            }
        }
        Ok(())
    }
}
