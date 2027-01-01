mod readback;
mod rtx;
mod upscale;
pub use readback::StagingFrame;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::{
    Win32::{
        Foundation::{E_FAIL},
        Graphics::{
            Direct3D::{
                Fxc::D3DCompile, ID3DBlob,
            },
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
    core::{Error, PCSTR, Result, s},
};

use crate::{ExposurePass, FrameSize, invalid};

static WORKERS: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
mod lifecycle;

struct Reservation;
impl Reservation {
    fn claim() -> Result<Self> {
        if WORKERS
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                (count < 2).then_some(count + 1)
            })
            .is_err()
        {
            return Err(Error::new(E_FAIL, "Both D3D11 shutter workers are in use"));
        }
        Ok(Self)
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        WORKERS.fetch_sub(1, Ordering::Relaxed);
    }
}

fn created<T>(object: Option<T>) -> Result<T> {
    object.ok_or_else(|| Error::new(E_FAIL, "D3D11 returned an empty object"))
}

fn blob_bytes(blob: &ID3DBlob) -> &[u8] {
    // SAFETY: the returned slice borrows the immutable compiler blob.
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}

fn compile(device: &ID3D11Device) -> Result<ID3D11ComputeShader> {
    compile_entry(device, include_bytes!("shutter.hlsl"), s!("main"))
}
fn compile_entry(
    device: &ID3D11Device,
    program: &[u8],
    entry: PCSTR,
) -> Result<ID3D11ComputeShader> {
    let bytes = shader_bytes(program, entry)?;
    unsafe {
        let mut shader = None;
        device.CreateComputeShader(bytes, None, Some(&mut shader))?;
        created(shader)
    }
}

pub(crate) fn warm_sr() {
    for name in [s!("srInput"), s!("srHidden"), s!("srOutput")] {
        let _ = shader_bytes(include_bytes!("device/upscale.hlsl"), name);
    }
    let _ = shader_bytes(include_bytes!("device/rtx/merge.hlsl"), s!("rtxMerge"));
}

fn shader_bytes(program: &[u8], entry: PCSTR) -> Result<&'static [u8]> {
    // Fixed key set: scene, optical layers, overlays and shutter. Cache compiled
    // bytecode only. Device-local shader objects are always recreated.
    use std::sync::OnceLock;
    const ENTRIES: &[&[u8]] = &[
        b"main", b"compose", b"artwork", b"blurX", b"blurY", b"stamp", b"integrate",
        b"lens", b"sweep", b"spot", b"click", b"regionPass", b"unpack", b"unpackNv12",
        b"defocus", b"packLuma", b"packChroma", b"cameraPass", b"rtxMerge",
        b"srInput", b"srHidden", b"srOutput",
    ];
    static CACHE: [OnceLock<Result<Vec<u8>>>; ENTRIES.len()] = [const { OnceLock::new() }; ENTRIES.len()];
    let name = unsafe { entry.as_bytes() };
    let key = ENTRIES.iter().position(|&n| n == name).ok_or_else(|| invalid("Unknown shader entry"))?;
    let bytes = CACHE[key]
        .get_or_init(|| {
            let (mut code, mut messages) = (None, None);
            // SAFETY: built-in source and entry points, no include callback or macros.
            unsafe {
                D3DCompile(
                    program.as_ptr().cast(),
                    program.len(),
                    PCSTR::null(),
                    None,
                    None,
                    entry,
                    s!("cs_5_0"),
                    0,
                    0,
                    &mut code,
                    Some(&mut messages),
                )
                .map_err(|err| match messages {
                    Some(blob) => Error::new(
                        err.code(),
                        String::from_utf8_lossy(blob_bytes(&blob)).trim_end_matches('\0'),
                    ),
                    None => err,
                })?;

                Ok(blob_bytes(&created(code)?).to_vec())
            }
        })
        .as_ref()
        .map_err(Clone::clone)?;
    Ok(bytes)
}

fn texture(
    device: &ID3D11Device,
    width: usize,
    height: usize,
    format: DXGI_FORMAT,
    bind: D3D11_BIND_FLAG,
) -> Result<ID3D11Texture2D> {
    let staging = bind.0 == 0;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width as u32,
        Height: height as u32,
        ArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: if staging {
            D3D11_USAGE_STAGING
        } else {
            D3D11_USAGE_DEFAULT
        },
        BindFlags: bind.0 as u32,
        CPUAccessFlags: if staging {
            D3D11_CPU_ACCESS_READ.0 as u32
        } else {
            0
        },
        ..Default::default()
    };
    let mut image = None;
    // SAFETY: the descriptor and output pointer live through creation.
    unsafe {
        device.CreateTexture2D(&desc, None, Some(&mut image))?;
    }
    created(image)
}

#[derive(Clone)]
struct Surface {
    image: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    uav: ID3D11UnorderedAccessView,
}

impl Surface {
    fn new(device: &ID3D11Device, size: FrameSize) -> Result<Self> {
        Self::with_format(device, size, DXGI_FORMAT_R8G8B8A8_UINT)
    }
    fn with_format(device: &ID3D11Device, size: FrameSize, format: DXGI_FORMAT) -> Result<Self> {
        // Preserve the byte order of the original BGRA raster. Each lane is
        // filtered independently, without an implicit sRGB or UNORM transform.
        let image = texture(
            device,
            size.width,
            size.height,
            format,
            D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS,
        )?;
        let (mut srv, mut uav) = (None, None);
        unsafe {
            device.CreateShaderResourceView(&image, None, Some(&mut srv))?;
            device.CreateUnorderedAccessView(&image, None, Some(&mut uav))?;
        }
        Ok(Self {
            image,
            srv: created(srv)?,
            uav: created(uav)?,
        })
    }
}

struct Pool {
    size: FrameSize,
    surfaces: [Surface; 2],
    current: usize,
    coordinates: Vec<u32>,
    lookup: ID3D11Texture2D,
    map_view: ID3D11ShaderResourceView,
    readback: Option<ID3D11Texture2D>,
}

impl Pool {
    fn new(device: &ID3D11Device, adapter: &IDXGIAdapter3, size: FrameSize) -> Result<Self> {
        let mut memory = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut memory)? };
        let lookup_bytes = size.edge() as u64 * 16;
        if !size.fits_budget(
            memory.Budget,
            memory.CurrentUsage.saturating_add(lookup_bytes),
        ) {
            return Err(Error::new(
                E_FAIL,
                "Insufficient D3D11 local video memory budget",
            ));
        }
        let lookup = texture(
            device,
            size.edge(),
            2,
            DXGI_FORMAT_R32G32_UINT,
            D3D11_BIND_SHADER_RESOURCE,
        )?;
        let mut view = None;
        unsafe {
            device.CreateShaderResourceView(&lookup, None, Some(&mut view))?;
        }
        Ok(Self {
            size,
            surfaces: [Surface::new(device, size)?, Surface::new(device, size)?],
            current: 0,
            coordinates: vec![0; 4 * size.edge()],
            lookup,
            map_view: created(view)?,
            readback: None,
        })
    }
}

#[derive(Debug, Copy, Clone, Default, PartialEq, Eq)]
pub struct Transfers {
    pub frame_uploads: u64,
    /// Source and inset payload, excluding driver padding, masks and uniforms.
    pub frame_upload_bytes: u64,
    /// Subset sent for the camera. Count the original untrimmed payload separately.
    pub inset_upload_bytes: u64,
    pub inset_full_bytes: u64,
    pub inset_allocations: u64,
    pub readback_bytes: u64,
    pub map_uploads: u64,
    pub dispatches: u64,
    pub readbacks: u64,
}

/// One sequential worker owns the private immediate context. All commands
/// that mutate resources require exclusive access through &mut self.
pub struct GpuShutter {
    #[cfg(test)]
    faults: lifecycle::Faults,
    pool: Option<Pool>,
    shader: ID3D11ComputeShader,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    adapter: IDXGIAdapter3,
    name: String,
    transfers: Transfers,
    _worker: Reservation,
}

impl GpuShutter {
    pub fn new() -> Result<Self> {
        if std::env::var_os("MIO_CPU_SHUTTER").as_deref() == Some(std::ffi::OsStr::new("1")) {
            return Err(Error::new(
                E_FAIL,
                "D3D11 shutter disabled by MIO_CPU_SHUTTER",
            ));
        }
        let worker = Reservation::claim()?;
        let (device, context, adapter, desc) = crate::adapter::preview::acquire()?;
        let end = desc
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.Description.len());
        Ok(Self {
            #[cfg(test)]
            faults: lifecycle::Faults::default(),
            pool: None,
            shader: compile(&device)?,
            context,
            device,
            adapter,
            name: String::from_utf16_lossy(&desc.Description[..end]),
            transfers: Transfers::default(),
            _worker: worker,
        })
    }

    pub fn adapter_name(&self) -> &str {
        &self.name
    }
    fn check_device(&self) -> Result<()> {
        #[cfg(test)]
        if self.faults.removed {
            return Err(Error::new(
                DXGI_ERROR_DEVICE_REMOVED,
                "Simulated D3D11 removal",
            ));
        }
        unsafe { self.device.GetDeviceRemovedReason() }
    }
    pub fn local_memory(&self) -> Result<(u64, u64)> {
        #[cfg(test)]
        if let Some(info) = self.faults.memory {
            return Ok(info);
        }
        let mut memory = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        unsafe {
            self.adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut memory)?
        };
        Ok((memory.CurrentUsage, memory.Budget))
    }
    pub fn transfers(&self) -> Transfers {
        self.transfers
    }
    /// Submit the prepared frame before the render worker sleeps. There is no
    /// fence, CPU copy or mapping on the playback path.
    pub fn submit(&self) {
        // SAFETY: the context stays on its owning render thread.
        unsafe { self.context.Flush() }
    }
    pub fn current_view(&self) -> Option<&ID3D11ShaderResourceView> {
        self.pool
            .as_ref()
            .map(|pool| &pool.surfaces[pool.current].srv)
    }
    pub fn current_texture(&self) -> Option<&ID3D11Texture2D> {
        self.pool
            .as_ref()
            .map(|pool| &pool.surfaces[pool.current].image)
    }

    pub fn upload_bgra(&mut self, size: FrameSize, frame: &[u8], pitch: usize) -> Result<()> {
        size.validate(frame.len(), pitch)?;
        if self.pool.as_ref().map(|p| p.size) != Some(size) {
            self.release_textures();
            self.pool = Some(Pool::new(&self.device, &self.adapter, size)?);
        }
        let pool = self.pool.as_mut().unwrap();
        pool.current = 0;
        // SAFETY: UpdateSubresource has copied all rows on return. The input
        // pitch and the last logical row were checked against frame.len().
        unsafe {
            self.context.UpdateSubresource(
                &pool.surfaces[0].image,
                0,
                None,
                frame.as_ptr().cast(),
                pitch as u32,
                0,
            );
        }
        self.check_device()?;
        self.transfers.frame_uploads += 1;
        self.transfers.frame_upload_bytes += (size.width * size.height * 4) as u64;
        Ok(())
    }

    /// Can be called repeatedly on the same resident frame. Only the small
    /// two-row coordinate map crosses the CPU/GPU boundary between passes.
    pub fn dispatch(&mut self, passes: &[ExposurePass]) -> Result<()> {
        self.dispatch_grid(passes, None)
    }
    /// A moving inset retains its texture capacity. Only complete workgroups
    /// may address a smaller grid, so no thread can sample an inactive row.
    fn dispatch_grid(&mut self, passes: &[ExposurePass], live: Option<FrameSize>) -> Result<()> {
        let pool = self
            .pool
            .as_mut()
            .ok_or_else(|| invalid("Missing shutter input"))?;
        if passes.is_empty() {
            return Err(invalid("Empty shutter plan"));
        }
        let size = live.unwrap_or(pool.size);
        if size != pool.size
            && (size.width > pool.size.width
                || size.height > pool.size.height
                || size.width % 16 != 0
                || size.height % 16 != 0)
        {
            return Err(invalid("Invalid active shutter extent"));
        }
        for pass in passes {
            pass.validate(size)?;
        }
        let c = &self.context;
        let region = D3D11_BOX {
            right: size.edge() as u32,
            bottom: 2,
            back: 1,
            ..Default::default()
        };
        for pass in passes {
            pass.coordinates(size, &mut pool.coordinates[..size.edge() * 4])?;
            let src = &pool.surfaces[pool.current];
            let dst = &pool.surfaces[pool.current ^ 1];
            // SAFETY: resources belong to this context's device. Both lookup
            // rows remain live through the upload and are edge*8 bytes each.
            // Release SRV/UAV bindings before swapping their roles.
            unsafe {
                c.UpdateSubresource(
                    &pool.lookup,
                    0,
                    if size == pool.size {
                        None
                    } else {
                        Some(&region)
                    },
                    pool.coordinates.as_ptr().cast(),
                    (size.edge() * 8) as u32,
                    0,
                );
                c.CSSetShader(&self.shader, None);
                c.CSSetShaderResources(
                    0,
                    Some(&[Some(src.srv.clone()), Some(pool.map_view.clone())]),
                );
                c.CSSetUnorderedAccessViews(0, 1, Some(&Some(dst.uav.clone())), None);
                c.Dispatch(
                    (size.width as u32).div_ceil(16),
                    (size.height as u32).div_ceil(16),
                    1,
                );
                c.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
                c.CSSetShaderResources(0, Some(&[None, None]));
            }
            pool.current ^= 1;
            self.transfers.map_uploads += 1;
            self.transfers.dispatches += 1;
        }
        self.check_device()
    }

    /// Optional synchronous readback for tests and CPU consumers. The staging
    /// texture is allocated lazily. Output padding remains untouched.
    pub fn read_bgra(&mut self, out: &mut [u8], pitch: usize) -> Result<()> {
        if let Some(pool) = &self.pool
            && pool.readback.is_none()
        {
            canvas::check_budget(self, (pool.size.width * pool.size.height * 4) as u64)?;
        }
        let pool = self
            .pool
            .as_mut()
            .ok_or_else(|| invalid("Missing shutter input"))?;
        let size = pool.size;
        size.validate(out.len(), pitch)?;
        if pool.readback.is_none() {
            pool.readback = Some(texture(
                &self.device,
                size.width,
                size.height,
                DXGI_FORMAT_R8G8B8A8_UINT,
                D3D11_BIND_FLAG(0),
            )?);
        }
        let readback = pool.readback.as_ref().unwrap();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: identical single-mip resources. Map guarantees a readable
        // RowPitch for each row until Unmap. No pointers escape this block.
        unsafe {
            self.context
                .CopyResource(readback, &pool.surfaces[pool.current].image);
            self.context
                .Map(readback, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for y in 0..size.height {
                let src = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                let dst = out.as_mut_ptr().add(y * pitch);
                std::ptr::copy_nonoverlapping(src, dst, size.row_bytes());
            }
            self.context.Unmap(readback, 0);
        }
        self.transfers.readbacks += 1;
        self.transfers.readback_bytes += (size.width * size.height * 4) as u64;
        Ok(())
    }

    pub fn release_textures(&mut self) {
        if self.pool.is_some() {
            unsafe {
                self.context.ClearState();
            }
            self.pool = None;
            unsafe {
                self.context.Flush();
            }
        }
    }
}

impl Drop for GpuShutter {
    fn drop(&mut self) {
        self.release_textures();
        crate::adapter::preview::retire(&self.device,&self.context,&self.adapter);
    }
}

mod canvas;
mod pack;
pub use canvas::{Bgra, Border, CanvasStats, CanvasStyle, Fill, GpuCanvas, WebcamPose, WebcamShadow};
pub use pack::Nv12Target;

mod overlay;
pub use overlay::{Placement, Sprite, Stamp, Strip};

mod effects;
pub use effects::{Aperture, Detail, Optic};
