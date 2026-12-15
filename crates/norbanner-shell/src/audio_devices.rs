//! The sound devices: the speakers and microphones Windows can use, which
//! one is the default, switching it, and the microphone's level for a test.
//!
//! Switching uses `IPolicyConfig`, the interface Windows' own sound
//! settings use. It is undocumented but has kept the same shape since
//! Windows 7, and sound switchers (EarTrumpet, SoundSwitch) rely on it.

use std::{
    ffi::c_void,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread,
    time::Duration,
};

use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::{
            AUDCLNT_SHAREMODE_SHARED, DEVICE_STATE_ACTIVE, EDataFlow, IAudioCaptureClient,
            IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX,
            WAVEFORMATEXTENSIBLE, eCapture, eConsole, eRender,
        },
        System::Com::{
            CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
            STGM_READ, StructuredStorage::PropVariantToStringAlloc,
        },
    },
    core::{GUID, HRESULT, Interface, PCWSTR},
};

/// Speakers (output) or microphones (input).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Output,
    Input,
}

impl Flow {
    fn data_flow(self) -> EDataFlow {
        match self {
            Self::Output => eRender,
            Self::Input => eCapture,
        }
    }
}

/// A device Windows can use now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// Windows' endpoint id, for [`set_default`].
    pub id: String,
    /// As Windows names it ("Speakers (USB Audio)").
    pub name: String,
    pub default: bool,
}

fn init_com() {
    // SAFETY: Joins (or starts) the multithreaded apartment; a thread that
    // is already in one gets an error that changes nothing.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

/// The device enumerator, for the spectrum's loopback capture.
pub(crate) fn device_enumerator() -> Option<IMMDeviceEnumerator> {
    enumerator()
}

/// How a mix format stores a sample, for the spectrum.
pub(crate) fn sample_of(format: &WAVEFORMATEX) -> Sample {
    sample_kind(format)
}

/// Averages the channels of `count` interleaved samples at `data` into
/// `out`, as −1–1.
///
/// # Safety
/// `data` must hold `count` samples of kind `sample`.
pub(crate) unsafe fn mix_down(
    sample: Sample,
    data: *const u8,
    count: usize,
    channels: usize,
    out: &mut Vec<f32>,
) {
    let channels = channels.max(1);
    let mut push = |values: &mut dyn Iterator<Item = f32>| {
        let mut sum = 0.0;
        for (i, v) in values.enumerate() {
            sum += v;
            if (i + 1) % channels == 0 {
                out.push(sum / channels as f32);
                sum = 0.0;
            }
        }
    };
    // SAFETY: The caller vouches for `count` samples of this kind.
    unsafe {
        match sample {
            Sample::Float => {
                push(
                    &mut std::slice::from_raw_parts(data.cast::<f32>(), count)
                        .iter()
                        .copied(),
                );
            }
            Sample::Int16 => push(
                &mut std::slice::from_raw_parts(data.cast::<i16>(), count)
                    .iter()
                    .map(|s| f32::from(*s) / 32768.0),
            ),
            Sample::Int32 => push(
                &mut std::slice::from_raw_parts(data.cast::<i32>(), count)
                    .iter()
                    .map(|s| *s as f32 / 2_147_483_648.0),
            ),
            Sample::Unknown => {}
        }
    }
}

fn enumerator() -> Option<IMMDeviceEnumerator> {
    init_com();
    // SAFETY: Creates the system's device enumerator.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() }
}

/// The endpoint id of `device`.
fn id_of(device: &IMMDevice) -> Option<String> {
    // SAFETY: The string is allocated by COM and freed here once copied.
    unsafe {
        let raw = device.GetId().ok()?;
        let id = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const c_void));
        id
    }
}

fn name_of(device: &IMMDevice) -> Option<String> {
    // SAFETY: Read-only property store; the string is freed once copied.
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let raw = PropVariantToStringAlloc(&value).ok()?;
        let name = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const c_void));
        name
    }
}

/// The working devices of one kind, the default first.
#[must_use]
pub fn list(flow: Flow) -> Vec<Device> {
    let Some(enumerator) = enumerator() else {
        return Vec::new();
    };
    // SAFETY: COM calls on live objects created here.
    unsafe {
        let default = enumerator
            .GetDefaultAudioEndpoint(flow.data_flow(), eConsole)
            .ok()
            .and_then(|device| id_of(&device));
        let Ok(collection) = enumerator.EnumAudioEndpoints(flow.data_flow(), DEVICE_STATE_ACTIVE)
        else {
            return Vec::new();
        };
        let count = collection.GetCount().unwrap_or(0);
        let mut devices: Vec<Device> = (0..count)
            .filter_map(|i| {
                let device = collection.Item(i).ok()?;
                let id = id_of(&device)?;
                let name = name_of(&device).unwrap_or_else(|| id.clone());
                Some(Device {
                    default: default.as_deref() == Some(id.as_str()),
                    id,
                    name,
                })
            })
            .collect();
        devices.sort_by_key(|device| !device.default);
        devices
    }
}

const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
/// `IPolicyConfig::SetDefaultEndpoint`: after IUnknown's three methods and
/// ten others (formats, periods, share mode, properties).
const SET_DEFAULT_ENDPOINT: usize = 13;

/// Makes the device `id` Windows' default for every use (apps, media and
/// calls). Returns whether Windows took it.
pub fn set_default(id: &str) -> bool {
    init_com();
    let wide: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
    // SAFETY: Creates the policy object and calls SetDefaultEndpoint through
    // its vtable with the signature Windows declares for it
    // (`HRESULT (this, LPCWSTR id, ERole role)`); the interface pointer is
    // released once, by `IUnknown`'s drop.
    unsafe {
        let Ok(unknown) =
            CoCreateInstance::<_, windows::core::IUnknown>(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL)
        else {
            return false;
        };
        let mut raw: *mut c_void = std::ptr::null_mut();
        if unknown.query(&IID_POLICY_CONFIG, &raw mut raw).is_err() || raw.is_null() {
            return false;
        }
        let policy = windows::core::IUnknown::from_raw(raw);
        let vtable = *(policy.as_raw() as *const *const usize);
        let set: extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT =
            std::mem::transmute(*vtable.add(SET_DEFAULT_ENDPOINT));
        let mut ok = true;
        // eConsole, eMultimedia, eCommunications.
        for role in 0..3 {
            ok &= set(policy.as_raw(), PCWSTR(wide.as_ptr()), role).is_ok();
        }
        ok
    }
}

/// A running microphone test: the default microphone is recorded (nothing
/// is kept or sent) only to measure how loud it is.
pub struct MicTest {
    level: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
}

impl MicTest {
    /// Starts listening to the default microphone.
    #[must_use]
    pub fn start() -> Self {
        let level = Arc::new(AtomicU32::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        {
            let (level, stop) = (level.clone(), stop.clone());
            let _ = thread::Builder::new()
                .name("norbanner-mic-test".into())
                .spawn(move || {
                    if listen(&level, &stop).is_none() {
                        level.store(0, Ordering::Relaxed);
                    }
                });
        }
        Self { level, stop }
    }

    /// How loud the microphone is now, 0–1 (a fast peak meter that decays).
    #[must_use]
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }
}

impl Drop for MicTest {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Records from the default microphone until `stop`, keeping the peak level
/// in `level`.
fn listen(level: &AtomicU32, stop: &AtomicBool) -> Option<()> {
    let enumerator = enumerator()?;
    // SAFETY: Shared-mode capture on objects created here; each packet is
    // read within its GetBuffer/ReleaseBuffer pair and its length comes from
    // Windows; the mix format is freed once read.
    unsafe {
        let device = enumerator
            .GetDefaultAudioEndpoint(eCapture, eConsole)
            .ok()?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None).ok()?;
        let format = client.GetMixFormat().ok()?;
        let sample = sample_kind(&*format);
        let channels = usize::from((*format).nChannels.max(1));
        let initialized = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            0,
            1_000_000, // 100 ms, in 100 ns units.
            0,
            format,
            None,
        );
        CoTaskMemFree(Some(format as *const c_void));
        initialized.ok()?;
        let capture: IAudioCaptureClient = client.GetService().ok()?;
        client.Start().ok()?;
        let mut peak = 0.0_f32;
        while !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(20));
            let mut loudest = 0.0_f32;
            loop {
                let packet = capture.GetNextPacketSize().unwrap_or(0);
                if packet == 0 {
                    break;
                }
                let mut data = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                if capture
                    .GetBuffer(&raw mut data, &raw mut frames, &raw mut flags, None, None)
                    .is_err()
                {
                    break;
                }
                // AUDCLNT_BUFFERFLAGS_SILENT: the data is to be read as silence.
                if flags & 0x2 == 0 && !data.is_null() {
                    let count = frames as usize * channels;
                    loudest = loudest.max(match sample {
                        Sample::Float => {
                            let samples = std::slice::from_raw_parts(data.cast::<f32>(), count);
                            samples.iter().fold(0.0, |m, s| m.max(s.abs()))
                        }
                        Sample::Int16 => {
                            let samples = std::slice::from_raw_parts(data.cast::<i16>(), count);
                            samples
                                .iter()
                                .fold(0.0, |m, s| m.max(f32::from(*s).abs() / 32768.0))
                        }
                        Sample::Int32 => {
                            let samples = std::slice::from_raw_parts(data.cast::<i32>(), count);
                            samples
                                .iter()
                                .fold(0.0, |m, s| m.max((*s as f32).abs() / 2_147_483_648.0))
                        }
                        Sample::Unknown => 0.0,
                    });
                }
                let _ = capture.ReleaseBuffer(frames);
            }
            // Rises at once, falls back gently.
            peak = loudest.max(peak * 0.85).clamp(0.0, 1.0);
            level.store(peak.to_bits(), Ordering::Relaxed);
        }
        let _ = client.Stop();
    }
    Some(())
}

#[derive(Clone, Copy)]
pub(crate) enum Sample {
    Float,
    Int16,
    Int32,
    Unknown,
}

/// How the mix format stores a sample.
fn sample_kind(format: &WAVEFORMATEX) -> Sample {
    const WAVE_FORMAT_PCM: u16 = 1;
    const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
    const WAVE_FORMAT_EXTENSIBLE: u16 = 0xfffe;
    const FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
    let float = match format.wFormatTag {
        WAVE_FORMAT_IEEE_FLOAT => true,
        WAVE_FORMAT_PCM => false,
        WAVE_FORMAT_EXTENSIBLE => {
            // SAFETY: An extensible format is a WAVEFORMATEXTENSIBLE.
            let extensible = unsafe { &*std::ptr::from_ref(format).cast::<WAVEFORMATEXTENSIBLE>() };
            let sub = extensible.SubFormat;
            sub == FLOAT
        }
        _ => return Sample::Unknown,
    };
    match (float, format.wBitsPerSample) {
        (true, 32) => Sample::Float,
        (false, 16) => Sample::Int16,
        (false, 32) => Sample::Int32,
        _ => Sample::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lists the machine's devices (run with `--ignored --nocapture`).
    #[test]
    #[ignore = "needs sound devices"]
    fn lists_devices() {
        for flow in [Flow::Output, Flow::Input] {
            for device in list(flow) {
                println!(
                    "{flow:?} {} {}",
                    if device.default { "*" } else { " " },
                    device.name
                );
            }
        }
    }

    /// Sets the current default output as the default again: proves the
    /// switch works without changing anything (run with `--ignored`).
    #[test]
    #[ignore = "needs sound devices"]
    fn sets_the_default_it_already_has() {
        if let Some(current) = list(Flow::Output).into_iter().find(|d| d.default) {
            assert!(set_default(&current.id));
            assert!(
                list(Flow::Output)
                    .iter()
                    .any(|d| d.default && d.id == current.id)
            );
        }
    }

    /// Hears the microphone for two seconds (run with `--ignored
    /// --nocapture` and speak).
    #[test]
    #[ignore = "needs a microphone"]
    fn hears_the_microphone() {
        let test = MicTest::start();
        let mut loudest = 0.0_f32;
        for _ in 0..40 {
            thread::sleep(Duration::from_millis(50));
            loudest = loudest.max(test.level());
        }
        println!("loudest {loudest:.3}");
    }
}
