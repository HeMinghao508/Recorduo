//! Endpoint identity and explicit (never startup-time) enumeration.
use super::{Cancel, Result};
use serde::{Deserialize, Serialize};
use std::{
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver},
    },
    thread,
    time::Duration,
};
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub name: String,
    pub id: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Microphone,
    Speakers,
    Camera,
}
#[derive(Clone, Debug, Default)]
pub struct Devices {
    pub list: Vec<Device>,
    pub default: Option<String>,
}
impl Devices {
    pub fn select(&self, id: Option<&str>) -> Result<Option<&Device>> {
        let Some(id) = id else {
            return Ok(None);
        };
        let key = if id.is_empty() {
            self.default.as_deref().ok_or("没有默认端点")?
        } else {
            id
        };
        self.list
            .iter()
            .find(|d| d.id == key)
            .map(Some)
            .ok_or_else(|| "所选设备不可用".into())
    }
    pub fn camera_index(&self, camera: &Device) -> Result<usize> {
        self.list
            .iter()
            .filter(|d| d.name == camera.name)
            .position(|d| d.id == camera.id)
            .ok_or_else(|| "所选摄像头不可用".into())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MeterState {
    Starting,
    Ready,
    Muted,
    Unavailable,
}
#[derive(Debug, Clone, Copy, Serialize)]
pub struct MeterSample {
    pub state: MeterState,
    pub peak: f32,
}
const OFF: MeterSample = MeterSample {
    state: MeterState::Unavailable,
    peak: 0.,
};
/// Each endpoint is constructed, sampled and dropped on a single worker.
pub trait Endpoint {
    fn drain_packet(&mut self) -> Result<bool>;
    fn active(&self) -> Result<bool>;
    fn muted(&self) -> Result<bool>;
    fn peak(&self) -> Result<f32>;
}
pub struct Meter {
    state: Arc<Mutex<MeterSample>>,
    stop: Cancel,
    done: Receiver<()>,
}
impl Meter {
    pub fn launch<E: Endpoint + 'static>(
        kind: Kind,
        open: impl FnOnce() -> Result<E> + Send + 'static,
    ) -> Result<Self> {
        if kind == Kind::Camera {
            return Err("摄像头没有音频峰值监视".into());
        }
        let stop = Cancel::default();
        let state = Arc::new(Mutex::new(MeterSample {
            state: MeterState::Starting,
            peak: 0.,
        }));
        let (tx, done) = mpsc::sync_channel(1);
        let cancel = stop.clone();
        let output = state.clone();
        thread::Builder::new()
            .name("audio-level".into())
            .spawn(move || {
                let sample = || -> Result<()> {
                    cancel.check()?;
                    let mut endpoint = open()?;
                    let mut tick = 0u32;
                    let mut muted = false;
                    loop {
                        cancel.check()?;
                        if kind == Kind::Microphone {
                            while !cancel.cancelled() && endpoint.drain_packet()? {}
                        }
                        cancel.check()?;
                        if tick.is_multiple_of(8) {
                            if !endpoint.active()? {
                                return Ok(());
                            }
                            muted = endpoint.muted()?;
                        }
                        tick = tick.wrapping_add(1);
                        let value = if muted { 0. } else { endpoint.peak()? };
                        *output.lock().unwrap() = MeterSample {
                            state: if muted {
                                MeterState::Muted
                            } else {
                                MeterState::Ready
                            },
                            peak: if value.is_finite() {
                                value.clamp(0., 1.)
                            } else {
                                0.
                            },
                        };
                        cancel.delay(Duration::from_millis(20))?;
                    }
                };
                let _ = sample();
                *output.lock().unwrap() = OFF;
                let _ = tx.send(());
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { state, stop, done })
    }
    pub fn sample(&self) -> MeterSample {
        if self.stop.cancelled() {
            OFF
        } else {
            *self.state.lock().unwrap()
        }
    }
    pub fn stop(&self) {
        self.stop.cancel();
        let _ = self.done.recv_timeout(Duration::from_millis(400));
    }
    #[cfg(windows)]
    pub fn start(kind: Kind, id: String) -> Result<Self> {
        Self::launch(kind, move || native::Level::open(kind, &id))
    }
}
impl Drop for Meter {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

#[cfg(windows)]
pub use native::enumerate;
#[cfg(windows)]
pub(crate) mod native {
    use super::*;
    use windows::{
        Win32::{
            Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
            Media::{
                Audio::{
                    Endpoints::{IAudioEndpointVolume, IAudioMeterInformation},
                    *,
                },
                MediaFoundation::*,
            },
            System::Com::{
                StructuredStorage::{PropVariantClear, PropVariantToStringAlloc},
                *,
            },
        },
        core::{GUID, HSTRING, Interface, PWSTR},
    };
    pub(crate) struct Com;
    impl Com {
        pub(crate) fn init() -> Result<Self> {
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
                .ok()
                .map_err(|e| e.to_string())?;
            Ok(Self)
        }
    }
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }
    struct Media;
    impl Drop for Media {
        fn drop(&mut self) {
            unsafe {
                let _ = MFShutdown();
            }
        }
    }
    fn text(p: PWSTR) -> Result<String> {
        if p.is_null() {
            return Err("空设备标识".into());
        }
        let value = unsafe { p.to_string() }.map_err(|e| e.to_string());
        unsafe { CoTaskMemFree(Some(p.0.cast())) };
        value
    }
    fn audio() -> Result<IMMDeviceEnumerator> {
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
            .map_err(|e| e.to_string())
    }
    fn flow(kind: Kind) -> Result<EDataFlow> {
        match kind {
            Kind::Microphone => Ok(eCapture),
            Kind::Speakers => Ok(eRender),
            Kind::Camera => Err("端点类型不符".into()),
        }
    }
    pub(crate) fn endpoint(kind: Kind, id: &str) -> Result<IMMDevice> {
        let api = audio()?;
        let kind = flow(kind)?;
        if id.contains('\0') {
            return Err("设备标识无效".into());
        }
        unsafe {
            let endpoint = if id.is_empty() {
                api.GetDefaultAudioEndpoint(kind, eMultimedia)
            } else {
                api.GetDevice(&HSTRING::from(id))
            }
            .map_err(|e| e.to_string())?;
            let direction: IMMEndpoint = endpoint.cast().map_err(|e| e.to_string())?;
            if direction.GetDataFlow() != Ok(kind) || endpoint.GetState() != Ok(DEVICE_STATE_ACTIVE)
            {
                return Err("端点方向不符或设备未激活".into());
            }
            Ok(endpoint)
        }
    }
    fn describe(endpoint: &IMMDevice) -> Result<Device> {
        unsafe {
            let id = text(endpoint.GetId().map_err(|e| e.to_string())?)?;
            let store = endpoint
                .OpenPropertyStore(STGM_READ)
                .map_err(|e| e.to_string())?;
            let mut value = store
                .GetValue(&PKEY_Device_FriendlyName)
                .map_err(|e| e.to_string())?;
            let name = PropVariantToStringAlloc(&value);
            let _ = PropVariantClear(&mut value);
            Ok(Device {
                id,
                name: text(name.map_err(|e| e.to_string())?)?,
            })
        }
    }
    fn camera_property(source: &IMFActivate, key: &GUID) -> Result<String> {
        let mut value = PWSTR::null();
        let mut n = 0;
        unsafe { source.GetAllocatedString(key, &mut value, &mut n) }.map_err(|e| e.to_string())?;
        text(value)
    }
    fn cameras() -> Result<Devices> {
        unsafe {
            MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).map_err(|e| e.to_string())?;
            let _mf = Media;
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 1).map_err(|e| e.to_string())?;
            let attrs = attrs.ok_or("无法创建设备查询")?;
            attrs
                .SetGUID(
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
                )
                .map_err(|e| e.to_string())?;
            let mut raw = std::ptr::null_mut();
            let mut n = 0;
            MFEnumDeviceSources(&attrs, &mut raw, &mut n).map_err(|e| e.to_string())?;
            let mut list = vec![];
            if !raw.is_null() {
                for item in std::slice::from_raw_parts_mut(raw, n as usize) {
                    if let Some(device) = item.take()
                        && let (Ok(name), Ok(id)) = (
                            camera_property(&device, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME),
                            camera_property(
                                &device,
                                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                            ),
                        )
                    {
                        list.push(Device { name, id });
                    }
                }
                CoTaskMemFree(Some(raw.cast()));
            }
            Ok(Devices {
                list,
                default: None,
            })
        }
    }
    /// Run on a worker, only when the picker explicitly requests this class.
    pub fn enumerate(kind: Kind) -> Result<Devices> {
        let _com = Com::init()?;
        if kind == Kind::Camera {
            return cameras();
        }
        let direction = flow(kind)?;
        let api = audio()?;
        unsafe {
            let items = api
                .EnumAudioEndpoints(direction, DEVICE_STATE_ACTIVE)
                .map_err(|e| e.to_string())?;
            let mut list = vec![];
            for i in 0..items.GetCount().map_err(|e| e.to_string())? {
                if let Ok(item) = items.Item(i)
                    && let Ok(device) = describe(&item)
                {
                    list.push(device);
                }
            }
            let default = api
                .GetDefaultAudioEndpoint(direction, eMultimedia)
                .ok()
                .and_then(|d| d.GetId().ok())
                .and_then(|id| text(id).ok());
            Ok(Devices { list, default })
        }
    }
    pub(super) struct Level {
        packets: Option<IAudioCaptureClient>,
        client: Option<IAudioClient>,
        meter: IAudioMeterInformation,
        volume: IAudioEndpointVolume,
        device: IMMDevice,
        _com: Com,
    }
    impl Level {
        pub(super) fn open(kind: Kind, id: &str) -> Result<Self> {
            let com = Com::init()?;
            let device = endpoint(kind, id)?;
            unsafe {
                let meter = device
                    .Activate(CLSCTX_ALL, None)
                    .map_err(|e| e.to_string())?;
                let volume = device
                    .Activate(CLSCTX_ALL, None)
                    .map_err(|e| e.to_string())?;
                let (client, packets) = if kind == Kind::Microphone {
                    let audio: IAudioClient = device
                        .Activate(CLSCTX_ALL, None)
                        .map_err(|e| e.to_string())?;
                    let format = audio.GetMixFormat().map_err(|e| e.to_string())?;
                    let result =
                        audio.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 1_000_000, 0, format, None);
                    CoTaskMemFree(Some(format.cast()));
                    result.map_err(|e| e.to_string())?;
                    let packets = audio.GetService().map_err(|e| e.to_string())?;
                    audio.Start().map_err(|e| e.to_string())?;
                    (Some(audio), Some(packets))
                } else {
                    (None, None)
                };
                Ok(Self {
                    packets,
                    client,
                    meter,
                    volume,
                    device,
                    _com: com,
                })
            }
        }
    }
    impl Drop for Level {
        fn drop(&mut self) {
            if let Some(audio) = &self.client {
                unsafe {
                    let _ = audio.Stop();
                }
            }
        }
    }
    impl Endpoint for Level {
        fn drain_packet(&mut self) -> Result<bool> {
            let Some(client) = &self.packets else {
                return Ok(false);
            };
            unsafe {
                if client.GetNextPacketSize().map_err(|e| e.to_string())? == 0 {
                    return Ok(false);
                }
                let (mut raw, mut count, mut flags) = (std::ptr::null_mut(), 0, 0);
                client
                    .GetBuffer(&mut raw, &mut count, &mut flags, None, None)
                    .map_err(|e| e.to_string())?;
                client.ReleaseBuffer(count).map_err(|e| e.to_string())?;
                Ok(true)
            }
        }
        fn active(&self) -> Result<bool> {
            unsafe { self.device.GetState() }
                .map(|v| v == DEVICE_STATE_ACTIVE)
                .map_err(|e| e.to_string())
        }
        fn muted(&self) -> Result<bool> {
            unsafe { self.volume.GetMute() }
                .map(|v| v.as_bool())
                .map_err(|e| e.to_string())
        }
        fn peak(&self) -> Result<f32> {
            unsafe { self.meter.GetPeakValue() }.map_err(|e| e.to_string())
        }
    }
}
