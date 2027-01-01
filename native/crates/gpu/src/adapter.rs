//! Shared selection for preview, rendering and interface. Never assume dedicated VRAM.
pub(crate) mod preview;
pub use preview::{with_preview_device,release_idle_preview_device,has_idle_preview_device};
pub fn preferred() -> Result<Selected> {
    select(&std::env::var("MIO_NATIVE_GPU").unwrap_or_else(|_| "auto".into()))
}
use windows::{
    Win32::{
        Foundation::{E_FAIL, HMODULE},
        Graphics::{Direct3D::*, Direct3D11::*, Dxgi::*},
    },
    core::{Error, Interface, Result},
};

pub type Selected = (
    ID3D11Device,
    ID3D11DeviceContext,
    IDXGIAdapter3,
    DXGI_ADAPTER_DESC1,
);
pub fn name(d: &DXGI_ADAPTER_DESC1) -> String {
    String::from_utf16_lossy(
        &d.Description[..d.Description.iter().position(|&c| c == 0).unwrap_or(128)],
    )
}
fn make(a: Option<&IDXGIAdapter1>) -> Result<Selected> {
    let (mut d, mut c) = (None, None);
    unsafe {
        D3D11CreateDevice(
            a.map(|v| &**v),
            if a.is_some() {
                D3D_DRIVER_TYPE_UNKNOWN
            } else {
                D3D_DRIVER_TYPE_WARP
            },
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut d),
            None,
            Some(&mut c),
        )?;
        let dev = d.unwrap();
        let adapter: IDXGIAdapter3 = dev.cast::<IDXGIDevice>()?.GetAdapter()?.cast()?;
        let desc = adapter.GetDesc1()?;
        if let Some(a) = a {
            let wanted = a.GetDesc1()?.AdapterLuid;
            if (wanted.LowPart, wanted.HighPart)
                != (desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart)
            {
                return Err(Error::new(E_FAIL, "adapter mismatch"));
            }
        }
        Ok((dev, c.unwrap(), adapter, desc))
    }
}
// Pin the failed physical adapter, never its possibly reordered DXGI index.
thread_local! {static LAST:std::cell::Cell<Option<(u32,i32)>>=const{std::cell::Cell::new(None)};
static AVOID:std::cell::Cell<Option<(u32,i32)>>=const{std::cell::Cell::new(None)};
static RECOVERY:std::cell::Cell<usize>=const{std::cell::Cell::new(0)};}
pub fn recover(tier: usize) {
    if tier!=0{preview::invalidate()}
    if tier == 2 {
        AVOID.set(LAST.get())
    }
    RECOVERY.set(tier)
}
/// Limit fallback selection to construction of one renderer. The next
/// independent project is free to try the machine's preferred card again.
pub fn with_recovery<T>(tier:usize, create:impl FnOnce()->T)->T {
    struct Restore(usize,Option<(u32,i32)>);
    impl Drop for Restore {
        fn drop(&mut self){RECOVERY.set(self.0);AVOID.set(self.1)}
    }
    let _restore=Restore(RECOVERY.get(),AVOID.get());
    recover(tier);
    create()
}
pub fn select(policy: &str) -> Result<Selected> {
    let recovery = RECOVERY.get();
    let policy = if recovery >= 3 {
        "warp"
    } else if recovery == 2 {
        "other"
    } else {
        policy
    };
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
    let newer = factory.cast::<IDXGIFactory6>().ok();
    let pref = if policy == "power" {
        DXGI_GPU_PREFERENCE_MINIMUM_POWER
    } else {
        DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE
    };
    let mut cards = vec![];
    for i in 0..32 {
        let r: Result<IDXGIAdapter1> = unsafe {
            match &newer {
                Some(f) => f.EnumAdapterByGpuPreference(i, pref),
                None => factory.EnumAdapters1(i),
            }
        };
        let a = match r {
            Ok(a) => a,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(e) => {
                eprintln!("enum {i}: {e:?}");
                break;
            }
        };
        let Ok(d) = (unsafe { a.GetDesc1() }) else {
            continue;
        };
        if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        eprintln!(
            "adapter {} vendor={:04x} dedicated={}MiB shared={}MiB output={}",
            name(&d),
            d.VendorId,
            d.DedicatedVideoMemory >> 20,
            d.SharedSystemMemory >> 20,
            unsafe { a.EnumOutputs(0) }.is_ok()
        );
        cards.push((a, d));
    }
    for (a, d) in &cards {
        let use_it = match policy {
            "auto" | "power" => true,
            "other" => AVOID.get() != Some((d.AdapterLuid.LowPart, d.AdapterLuid.HighPart)),
            "intel" => d.VendorId == 0x8086,
            "nvidia" => d.VendorId == 0x10de,
            "amd" => d.VendorId == 0x1002,
            "warp" => false,
            _ => return Err(Error::new(E_FAIL, "unknown GPU policy")),
        };
        if !use_it {
            continue;
        }
        match make(Some(a)) {
            Ok(v) => {
                LAST.set(Some((v.3.AdapterLuid.LowPart, v.3.AdapterLuid.HighPart)));
                eprintln!("preview device {} tier={recovery}", name(&v.3));
                return Ok(v);
            }
            Err(e) => eprintln!("D3D11CreateDevice {}: {e:?}", name(d)),
        }
    }
    if matches!(policy, "intel" | "nvidia" | "amd") {
        return Err(Error::new(E_FAIL, "requested test device unavailable"));
    }
    eprintln!("using D3D11 WARP tier={recovery}");
    make(None)
}
