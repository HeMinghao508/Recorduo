//! GPU editor chrome. Only the swap buffer is writable here, never a
//! compositor texture, encoder input, or model. Resources are lazy and owned
//! by the presenter's render thread.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outline {
    Box,
    Line,
    Loupe,
    Spot,
}
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Guides {
    pub display: [f32; 2],
    pub dark: bool,
    // Left, top, right, bottom in DIPs. Line uses start.X, start.Y, end.X, end.Y.
    pub frame: Option<[f32; 4]>,
    pub safe: Option<[f32; 4]>,
    pub outline: Option<(Outline, [f32; 4])>,
}

pub(super) struct Pass {
    draw: Blit,
    buffer: ID3D11Buffer,
    blend: ID3D11BlendState,
}
impl Pass {
    pub(super) fn new(d: &ID3D11Device, target: &ID3D11Texture2D) -> Result<Self> {
        let (mut vs, mut ps, mut rtv, mut buffer, mut blend) = (None, None, None, None, None);
        let config = D3D11_BLEND_DESC {
            RenderTarget: [D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            }; 8],
            ..Default::default()
        };
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: 64,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            Usage: D3D11_USAGE_DEFAULT,
            ..Default::default()
        };
        // SAFETY: all shader bytecode, descriptions and outputs live through
        // creation. The RTV and buffer are bound only by this device's context.
        unsafe {
            d.CreateVertexShader(&compile(s!("vertex"), s!("vs_5_0"))?, None, Some(&mut vs))?;
            d.CreatePixelShader(
                &shader(include_bytes!("guides.hlsl"), s!("guides"), s!("ps_5_0"))?,
                None,
                Some(&mut ps),
            )?;
            d.CreateRenderTargetView(target, None, Some(&mut rtv))?;
            d.CreateBuffer(&desc, None, Some(&mut buffer))?;
            d.CreateBlendState(&config, Some(&mut blend))?;
        }
        Ok(Self {
            draw: Blit {
                vs: require(vs)?,
                ps: require(ps)?,
                target: require(rtv)?,
            },
            buffer: require(buffer)?,
            blend: require(blend)?,
        })
    }
    pub(super) fn paint(&self, c: &ID3D11DeviceContext, width: u32, height: u32, g: &Guides) {
        let (kind, shape) = match g.outline {
            None => (0., [0.; 4]),
            Some((outline, r)) => (
                match outline {
                    Outline::Box => 1.,
                    Outline::Line => 2.,
                    Outline::Loupe => 3.,
                    Outline::Spot => 4.,
                },
                r,
            ),
        };
        let data: [[f32; 4]; 4] = [
            [
                g.display[0] / width as f32,
                g.display[1] / height as f32,
                kind,
                g.dark as u8 as f32,
            ],
            g.frame.unwrap_or_default(),
            g.safe.unwrap_or_default(),
            shape,
        ];
        // SAFETY: constant buffer is exactly 64 bytes and UpdateSubresource
        // copies it before returning. Restore default blending and unbind
        // resources for subsequent frames on the shared compositor context.
        unsafe {
            c.UpdateSubresource(&self.buffer, 0, None, data.as_ptr().cast(), 0, 0);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: width as f32,
                Height: height as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            c.OMSetRenderTargets(Some(&[Some(self.draw.target.clone())]), None);
            c.OMSetBlendState(&self.blend, None, u32::MAX);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.draw.vs, None);
            c.PSSetShader(&self.draw.ps, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.buffer.clone())]));
            c.Draw(3, 0);
            c.PSSetConstantBuffers(0, Some(&[None]));
            c.OMSetBlendState(None, None, u32::MAX);
            c.OMSetRenderTargets(None, None);
        }
    }
}

#[cfg(test)]
mod tests;
