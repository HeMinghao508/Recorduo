use super::*;
const W: u32 = 192;
const H: u32 = 108;
fn image(d: &ID3D11Device, stage: bool, s: u32) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: W * s,
        Height: H * s,
        ArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: if stage {
            D3D11_USAGE_STAGING
        } else {
            D3D11_USAGE_DEFAULT
        },
        BindFlags: if stage {
            0
        } else {
            D3D11_BIND_RENDER_TARGET.0 as u32
        },
        CPUAccessFlags: if stage {
            D3D11_CPU_ACCESS_READ.0 as u32
        } else {
            0
        },
        ..Default::default()
    };
    let mut tex = None;
    unsafe {
        d.CreateTexture2D(&desc, None, Some(&mut tex))?;
    }
    require(tex)
}
#[test]
fn synthetic_viewfinder_on_offscreen_d3d11_target() -> Result<()> {
    let device = display_device()?;
    for scale in [1, 2] {
        let target = image(&device, false, scale)?;
        let read = image(&device, true, scale)?;
        let pass = Pass::new(&device, &target)?;
        let c = unsafe { device.GetImmediateContext()? };
        let blank = [96, 96, 96, 255];
        let render = |g: Guides| -> Result<Vec<[u8; 4]>> {
            let bytes = blank.repeat((W * H * scale * scale) as usize);
            unsafe {
                c.UpdateSubresource(&target, 0, None, bytes.as_ptr().cast(), W * scale * 4, 0);
            }
            pass.paint(&c, W * scale, H * scale, &g);
            let mut data = vec![];
            // Read our test texture only. No desktop capture and no real windows.
            unsafe {
                c.CopyResource(&read, &target);
                let mut map = D3D11_MAPPED_SUBRESOURCE::default();
                c.Map(&read, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
                for y in 0..H {
                    let row = map
                        .pData
                        .cast::<u8>()
                        .add((y * scale * map.RowPitch) as usize);
                    for x in 0..W {
                        data.push(*row.add((x * scale * 4) as usize).cast::<[u8; 4]>())
                    }
                }
                c.Unmap(&read, 0);
            }
            Ok(data)
        };
        let at = |x: usize, y: usize| y * W as usize + x;
        let mut g = Guides {
            display: [W as f32, H as f32],
            dark: true,
            ..Default::default()
        };
        assert!(render(g)?.iter().all(|p| p == &blank));
        let rect = [16., 15., 176., 93.];
        g.frame = Some(rect);
        let l = render(g)?;
        assert!(l[0][0] < 60);
        assert!(l[at(16, 50)][0] > 210);
        assert_eq!(l[at(96, 54)], [255; 4]);
        assert_eq!(l[at(70, 50)], blank);
        g.frame = None;
        g.safe = Some(rect);
        let a = render(g)?;
        assert_eq!(a[0], blank);
        assert!(a[at(96, 54)][0] > blank[0]);
        for i in 0..14 {
            // The top straight starts at x=24 after the corner radius.
            // At both pixel scales every period must contain 5 lit DIPs, then 4 dark.
            let x = 24 + 9 * i;
            let on = (0..5).map(|j| a[at(x + j, 15)][0]).min().unwrap();
            let off = (5..9).map(|j| a[at(x + j, 15)][0]).max().unwrap();
            assert!(on > off + 55, "scale={scale} cycle={i} on={on} off={off}");
        }
        g.safe = None;
        for kind in [Outline::Box, Outline::Spot, Outline::Loupe, Outline::Line] {
            g.outline = Some((kind, rect));
            let a = render(g)?;
            assert_eq!(a[at(16, 15)], [255; 4]);
            assert_eq!(a[at(176, 93)], [255; 4]);
            assert_eq!(a[at(96, 54)], blank);
            assert_eq!(a[at(16, 54)] == blank, kind == Outline::Line);
            assert_eq!(a[at(96, 15)] == blank, kind == Outline::Line);
        }
        // Side handles use each axis independently in DIPs at every pixel scale.
        // Spot has no dashed edge that could hide a missing midpoint.
        for (width, height) in [(31.99, 32.), (32., 31.99)] {
            g.outline = Some((Outline::Spot, [16., 15., 16. + width, 15. + height]));
            let a = render(g)?;
            let horizontal = if width >= 32. { [255; 4] } else { blank };
            let vertical = if height >= 32. { [255; 4] } else { blank };
            assert_eq!(a[at(32, 15)], horizontal);
            assert_eq!(a[at(32, 47)], horizontal);
            assert_eq!(a[at(16, 31)], vertical);
            assert_eq!(a[at(48, 31)], vertical);
        }
    }
    Ok(())
}
