use super::*;
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct2D::Common::D2D1_COLOR_F,
            Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0},
            Direct3D11::*,
            Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
        },
    },
    core::Interface,
};

fn near(v: f32, expected: f32) {
    assert!((v - expected).abs() < 0.0001, "{v} != {expected}")
}

#[test]
fn warp_export_meter_pending_motion_reduced_motion_and_determinate_pixels()
-> windows::core::Result<()> {
    near(pending_offset(0.), 0.);
    near(pending_offset(0.6), 0.5);
    near(pending_offset(1.2), 1.);
    near(pending_offset(1.8), 0.5);
    near(pending_offset(2.4), 0.);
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
            Width: 256,
            Height: 432,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            MipLevels: 1,
            ArraySize: 1,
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
        let mut motion = HashMap::new();
        let mut b = Board {
            k: &ink,
            t: Theme::new(false),
            pointer: [0.; 2],
            dt: 0.,
            lang: Default::default(),
            focus: "",
            hot: "",
            pressed: "",
            hits: vec![],
            motion: &mut motion,
            more: false,
            clip: None,
            opacity: 1.,
        };

        ink.rt.BeginDraw();
        ink.rt.Clear(Some(&D2D1_COLOR_F::default()));
        let cases = [
            ("running", 0., false, true, 0., [true, false, false]),
            ("running", 0., false, true, 0.6, [false, true, false]),
            ("starting", 0., false, true, 1.2, [false, false, true]),
            ("running", 0.75, true, true, 1.8, [false, true, false]),
            ("running", 0., false, false, 0., [false, true, false]),
            ("running", 0., false, false, 0.8, [false, true, false]),
            ("running", 0.31, false, true, 0.4, [true, false, false]),
            ("done", 0.8, false, true, 0.4, [true, true, true]),
            ("cancelled", 0.3, false, true, 0.4, [true, false, false]),
        ];
        for (i, (state, p, stop, motion, t, _)) in cases.iter().copied().enumerate() {
            b.more = false;
            export_progress(
                &mut b,
                R(12., i as f32 * 48., 220., 30.),
                &json!({"state":state,"progress":p}),
                stop,
                motion,
                t,
            );
            assert_eq!(b.more, i < 4);
        }
        ink.rt.EndDraw(None, None)?;
        context.CopyResource(&staging, &texture);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let mut data = Vec::new();
        for y in 0..432 {
            data.extend_from_slice(std::slice::from_raw_parts(
                map.pData.cast::<u8>().add(y * map.RowPitch as usize),
                1024,
            ));
        }
        context.Unmap(&staging, 0);
        for (i, (_, _, _, _, _, expected)) in cases.iter().enumerate() {
            let blue = |x: usize| {
                let k = ((i * 48 + 3) * 256 + x) * 4;
                data[k] > 170 && data[k + 2] < 150
            };
            assert_eq!([48, 122, 198].map(blue), *expected, "progress row {i}");
            if i == 6 {
                assert!(blue(77) && !blue(83))
            }
        }
        let spinner = |row: usize| {
            // Only the spinner around y=33. The following track starts at y=47.
            (22..44)
                .flat_map(|y| {
                    let k = (row * 48 + y) * 1024 + 12 * 4;
                    data[k..k + 80].iter().copied()
                })
                .collect::<Vec<_>>()
        };
        assert!(spinner(0) != spinner(1));
        assert!(spinner(4) == spinner(5));
        Ok(())
    }
}
