//! Bluetooth: the paired devices and whether they are connected, finding
//! devices nearby, pairing, unpairing, the radio, and connecting or
//! disconnecting paired audio devices (headphones, speakers).
//!
//! Windows has no call to connect any paired device; audio devices are
//! asked through their driver to reconnect, the way Windows' own panel
//! does. Others (mice, keyboards…) connect by themselves when they wake.
//!
//! Every call blocks (finding devices takes seconds): call them off the UI
//! thread, on a thread with COM initialized (multithreaded).

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use windows::{
    Devices::{
        Enumeration::{
            DeviceInformation, DeviceInformationKind, DeviceInformationUpdate,
            DevicePairingResultStatus, DeviceUnpairingResultStatus, DeviceWatcher,
        },
        Radios::{Radio, RadioKind, RadioState},
    },
    Foundation::{IReference, TypedEventHandler},
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_ContainerId,
        Media::{
            Audio::{
                IConnector, IDeviceTopology, IMMDeviceEnumerator, IPart, MMDeviceEnumerator, eAll,
            },
            KernelStreaming::{
                IKsControl, KSIDENTIFIER, KSPROPERTY_ONESHOT_DISCONNECT,
                KSPROPERTY_ONESHOT_RECONNECT, KSPROPERTY_TYPE_GET, KSPROPSETID_BtAudio,
            },
        },
        System::Com::{
            CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ,
            StructuredStorage::PropVariantToGUID,
        },
    },
    core::{GUID, HSTRING, Interface},
};

/// What a device is, for its icon and its words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Audio,
    Keyboard,
    Mouse,
    Gamepad,
    Phone,
    Computer,
    Watch,
    Other,
}

/// A Bluetooth device, paired or nearby.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// Windows' id for it (to pair or unpair).
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub paired: bool,
    pub connected: bool,
    /// The physical device it belongs to (shared by its classic and LE
    /// halves and its audio endpoints).
    pub container: Option<GUID>,
}

impl Device {
    /// Whether it can be connected or disconnected from here.
    #[must_use]
    pub fn switchable(&self) -> bool {
        self.paired && self.kind == Kind::Audio && self.container.is_some()
    }
}

/// What a look found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// There is a Bluetooth radio.
    pub adapter: bool,
    /// It is on.
    pub on: bool,
    /// Paired devices first (connected ones leading), then the ones found
    /// nearby.
    pub devices: Vec<Device>,
}

const CLASSIC: &str = "{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}";
const LE: &str = "{bb7bb05e-5972-42b5-94fc-76eaa7084d49}";
const IS_CONNECTED: &str = "System.Devices.Aep.IsConnected";
const IS_PRESENT: &str = "System.Devices.Aep.IsPresent";
const CONTAINER: &str = "System.Devices.Aep.ContainerId";
const COD_MAJOR: &str = "System.Devices.Aep.Bluetooth.Cod.Major";
const COD_MINOR: &str = "System.Devices.Aep.Bluetooth.Cod.Minor";
const LE_CATEGORY: &str = "System.Devices.Aep.Bluetooth.Le.Appearance.Category";
const LE_SUBCATEGORY: &str = "System.Devices.Aep.Bluetooth.Le.Appearance.Subcategory";

fn query(paired: bool) -> HSTRING {
    HSTRING::from(format!(
        "(System.Devices.Aep.ProtocolId:=\"{CLASSIC}\" OR System.Devices.Aep.ProtocolId:=\"{LE}\") \
         AND System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#{}",
        if paired { "True" } else { "False" }
    ))
}

/// The properties asked for. `IsPresent` only for devices nearby: asked
/// of paired ones, Windows waits out a whole search (half a minute).
fn properties(nearby: bool) -> windows_collections::IIterable<HSTRING> {
    let mut keys = vec![
        IS_CONNECTED,
        CONTAINER,
        COD_MAJOR,
        COD_MINOR,
        LE_CATEGORY,
        LE_SUBCATEGORY,
    ];
    if nearby {
        keys.push(IS_PRESENT);
    }
    keys.into_iter()
        .map(HSTRING::from)
        .collect::<Vec<_>>()
        .into()
}

fn lookup(info: &DeviceInformation, key: &str) -> Option<windows::core::IInspectable> {
    info.Properties().ok()?.Lookup(&HSTRING::from(key)).ok()
}

fn prop_bool(info: &DeviceInformation, key: &str) -> Option<bool> {
    lookup(info, key)?
        .cast::<IReference<bool>>()
        .ok()?
        .Value()
        .ok()
}

fn prop_number(info: &DeviceInformation, key: &str) -> Option<u32> {
    let value = lookup(info, key)?;
    if let Ok(v) = value.cast::<IReference<u32>>() {
        return v.Value().ok();
    }
    if let Ok(v) = value.cast::<IReference<u16>>() {
        return v.Value().ok().map(u32::from);
    }
    value
        .cast::<IReference<u8>>()
        .ok()?
        .Value()
        .ok()
        .map(u32::from)
}

fn prop_guid(info: &DeviceInformation, key: &str) -> Option<GUID> {
    lookup(info, key)?
        .cast::<IReference<GUID>>()
        .ok()?
        .Value()
        .ok()
}

fn kind_of(info: &DeviceInformation) -> Kind {
    if let Some(major) = prop_number(info, COD_MAJOR).filter(|m| *m != 0) {
        let minor = prop_number(info, COD_MINOR).unwrap_or(0);
        return match major {
            1 => Kind::Computer,
            2 => Kind::Phone,
            4 => Kind::Audio,
            5 => match (minor >> 4) & 3 {
                1 => Kind::Keyboard,
                2 | 3 => Kind::Mouse,
                _ if matches!(minor & 0x0F, 1 | 2) => Kind::Gamepad,
                _ => Kind::Other,
            },
            7 => Kind::Watch,
            _ => Kind::Other,
        };
    }
    match prop_number(info, LE_CATEGORY) {
        Some(1) => Kind::Phone,
        Some(2) => Kind::Computer,
        Some(3) => Kind::Watch,
        Some(10 | 33..=40) => Kind::Audio,
        Some(15) => match prop_number(info, LE_SUBCATEGORY) {
            Some(1) => Kind::Keyboard,
            Some(2) => Kind::Mouse,
            Some(3 | 4) => Kind::Gamepad,
            _ => Kind::Other,
        },
        _ => Kind::Other,
    }
}

fn device_of(info: &DeviceInformation, paired: bool) -> Option<Device> {
    let name = info.Name().ok()?.to_string();
    if name.trim().is_empty() {
        return None;
    }
    Some(Device {
        id: info.Id().ok()?.to_string(),
        name,
        kind: kind_of(info),
        paired,
        connected: prop_bool(info, IS_CONNECTED).unwrap_or(false),
        container: prop_guid(info, CONTAINER),
    })
}

fn bluetooth_radio() -> Option<Radio> {
    let _ = Radio::RequestAccessAsync().ok()?.join();
    let radios = Radio::GetRadiosAsync().ok()?.join().ok()?;
    (0..radios.Size().ok()?)
        .filter_map(|i| radios.GetAt(i).ok())
        .find(|r| r.Kind().ok() == Some(RadioKind::Bluetooth))
}

/// Turns the Bluetooth radio on or off.
pub fn set_radio(on: bool) {
    if let Some(radio) = bluetooth_radio() {
        let state = if on { RadioState::On } else { RadioState::Off };
        let _ = radio.SetStateAsync(state).and_then(|op| op.join());
    }
}

/// The paired devices, one per physical device.
fn paired() -> Vec<Device> {
    // Paired devices come from Windows' records at once; the watcher stops
    // when they are in, not after the search it would go on with.
    let found = watch(true, Duration::from_secs(2), true);
    let mut devices: Vec<Device> = Vec::new();
    for info in &found {
        let Some(device) = device_of(info, true) else {
            continue;
        };
        // A device paired over classic and LE shows once (connected wins).
        if let Some(seen) = devices
            .iter_mut()
            .find(|d| d.container.is_some() && d.container == device.container)
        {
            seen.connected |= device.connected;
            if seen.kind == Kind::Other {
                seen.kind = device.kind;
            }
            continue;
        }
        devices.push(device);
    }
    devices
}

/// Devices paired (or not), as a watcher sees them for `time`; with
/// `early`, until its first listing is complete.
fn watch(paired: bool, time: Duration, early: bool) -> Vec<DeviceInformation> {
    let Ok(watcher) = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
        &query(paired),
        &properties(!paired),
        DeviceInformationKind::AssociationEndpoint,
    ) else {
        return Vec::new();
    };
    let seen: Arc<Mutex<HashMap<String, DeviceInformation>>> = Arc::default();
    let added = {
        let seen = seen.clone();
        TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |_, info| {
            if let Some(info) = info.as_ref()
                && let Ok(id) = info.Id()
                && let Ok(mut seen) = seen.lock()
            {
                seen.insert(id.to_string(), info.clone());
            }
            Ok(())
        })
    };
    let updated = {
        let seen = seen.clone();
        TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, update| {
            if let Some(update) = update.as_ref()
                && let Ok(id) = update.Id()
                && let Ok(seen) = seen.lock()
                && let Some(info) = seen.get(&id.to_string())
            {
                let _ = info.Update(update);
            }
            Ok(())
        })
    };
    let removed = {
        let seen = seen.clone();
        TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, update| {
            if let Some(update) = update.as_ref()
                && let Ok(id) = update.Id()
                && let Ok(mut seen) = seen.lock()
            {
                seen.remove(&id.to_string());
            }
            Ok(())
        })
    };
    let complete = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let completed = {
        let complete = complete.clone();
        TypedEventHandler::<DeviceWatcher, windows::core::IInspectable>::new(move |_, _| {
            complete.store(true, std::sync::atomic::Ordering::Release);
            Ok(())
        })
    };
    let _ = watcher.EnumerationCompleted(&completed);
    let _ = watcher.Added(&added);
    let _ = watcher.Updated(&updated);
    let _ = watcher.Removed(&removed);
    if watcher.Start().is_err() {
        return Vec::new();
    }
    // With `early`, it also stops once the listing is complete or nothing
    // new came for a moment (paired devices all come at once).
    let start = std::time::Instant::now();
    let (mut count, mut changed) = (0, start);
    while start.elapsed() < time {
        if early {
            if complete.load(std::sync::atomic::Ordering::Acquire) {
                break;
            }
            let now = seen.lock().map_or(0, |s| s.len());
            if now != count {
                (count, changed) = (now, std::time::Instant::now());
            } else if count > 0 && changed.elapsed() > Duration::from_millis(300) {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = watcher.Stop();
    seen.lock()
        .map(|seen| seen.values().cloned().collect())
        .unwrap_or_default()
}

/// Devices nearby that are not paired, found for `time`.
fn nearby(time: Duration) -> Vec<Device> {
    let seen = watch(false, time, false);
    let mut devices: Vec<Device> = Vec::new();
    for info in &seen {
        if prop_bool(info, IS_PRESENT) == Some(false) {
            continue;
        }
        let Some(device) = device_of(info, false) else {
            continue;
        };
        if devices
            .iter()
            .any(|d| d.container.is_some() && d.container == device.container)
        {
            continue;
        }
        devices.push(device);
    }
    devices.sort_by_key(|d| d.name.to_lowercase());
    devices
}

/// The radio and the paired devices; with `search`, also the devices
/// nearby (that takes `search`'s time).
#[must_use]
pub fn look(search: Option<Duration>) -> Report {
    let Some(radio) = bluetooth_radio() else {
        return Report::default();
    };
    let on = radio.State().is_ok_and(|s| s == RadioState::On);
    let mut devices = if on { paired() } else { Vec::new() };
    devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    if on && let Some(time) = search {
        let containers: Vec<Option<GUID>> = devices.iter().map(|d| d.container).collect();
        devices.extend(
            nearby(time)
                .into_iter()
                .filter(|d| d.container.is_none() || !containers.contains(&d.container)),
        );
    }
    Report {
        adapter: true,
        on,
        devices,
    }
}

/// Pairs the device with `id`; Windows asks to confirm a code itself when
/// the device needs one. Whether it is paired now.
#[must_use]
pub fn pair(id: &str) -> bool {
    let Ok(info) =
        DeviceInformation::CreateFromIdAsync(&HSTRING::from(id)).and_then(|op| op.join())
    else {
        return false;
    };
    info.Pairing()
        .and_then(|p| p.PairAsync())
        .and_then(|op| op.join())
        .and_then(|r| r.Status())
        .is_ok_and(|s| {
            matches!(
                s,
                DevicePairingResultStatus::Paired | DevicePairingResultStatus::AlreadyPaired
            )
        })
}

/// Unpairs the device with `id`. Whether it is unpaired now.
#[must_use]
pub fn unpair(id: &str) -> bool {
    let Ok(info) =
        DeviceInformation::CreateFromIdAsync(&HSTRING::from(id)).and_then(|op| op.join())
    else {
        return false;
    };
    info.Pairing()
        .and_then(|p| p.UnpairAsync())
        .and_then(|op| op.join())
        .and_then(|r| r.Status())
        .is_ok_and(|s| {
            matches!(
                s,
                DeviceUnpairingResultStatus::Unpaired
                    | DeviceUnpairingResultStatus::AlreadyUnpaired
            )
        })
}

/// Connects (or disconnects) the paired audio device of `container`: its
/// audio driver is asked to reconnect, as Windows' own panel does. Whether
/// any of its audio parts took the request.
#[must_use]
pub fn switch_audio(container: GUID, connect: bool) -> bool {
    // SAFETY: COM calls on objects created here; strings Windows hands out
    // are freed with CoTaskMemFree; the property buffer is our own.
    unsafe {
        let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return false;
        };
        // Every state: a disconnected headset's endpoints are unplugged.
        let Ok(endpoints) =
            enumerator.EnumAudioEndpoints(eAll, windows::Win32::Media::Audio::DEVICE_STATE(0x0F))
        else {
            return false;
        };
        let mut done = false;
        for i in 0..endpoints.GetCount().unwrap_or(0) {
            let Ok(endpoint) = endpoints.Item(i) else {
                continue;
            };
            let belongs = endpoint
                .OpenPropertyStore(STGM_READ)
                .and_then(|store| store.GetValue(&PKEY_Device_ContainerId))
                .and_then(|value| PropVariantToGUID(&value))
                .is_ok_and(|guid| guid == container);
            if !belongs {
                continue;
            }
            // Endpoint → its connector → the driver's filter on the other
            // side, which takes the Bluetooth audio requests.
            let Some(filter) = endpoint
                .Activate::<IDeviceTopology>(CLSCTX_ALL, None)
                .and_then(|topology| topology.GetConnector(0))
                .and_then(|connector| connector.GetConnectedTo())
                .and_then(|other: IConnector| other.cast::<IPart>())
                .and_then(|part| part.GetTopologyObject())
                .and_then(|topology| topology.GetDeviceId())
                .ok()
            else {
                continue;
            };
            let id = filter.to_string().unwrap_or_default();
            CoTaskMemFree(Some(filter.0.cast()));
            let Ok(device) = enumerator.GetDevice(&HSTRING::from(id)) else {
                continue;
            };
            let Ok(control) = device.Activate::<IKsControl>(CLSCTX_ALL, None) else {
                continue;
            };
            let mut property = KSIDENTIFIER::default();
            property.Anonymous.Anonymous.Set = KSPROPSETID_BtAudio;
            property.Anonymous.Anonymous.Id = if connect {
                KSPROPERTY_ONESHOT_RECONNECT.0 as u32
            } else {
                KSPROPERTY_ONESHOT_DISCONNECT.0 as u32
            };
            property.Anonymous.Anonymous.Flags = KSPROPERTY_TYPE_GET;
            let mut returned = 0u32;
            if control
                .KsProperty(
                    &raw const property,
                    size_of::<KSIDENTIFIER>() as u32,
                    std::ptr::null_mut(),
                    0,
                    &raw mut returned,
                )
                .is_ok()
            {
                done = true;
            }
        }
        done
    }
}

#[cfg(test)]
mod tests {
    /// Looks at the real radio and devices (read-only); run by hand with
    /// `--ignored`.
    #[test]
    #[ignore = "needs a Bluetooth radio"]
    fn looks() {
        // SAFETY: COM for this test thread.
        let _ = unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_MULTITHREADED,
            )
        };
        let report = super::look(Some(std::time::Duration::from_secs(6)));
        println!(
            "adapter {} on {} devices {}",
            report.adapter,
            report.on,
            report.devices.len()
        );
        for d in &report.devices {
            println!(
                "  {:?} paired {} connected {} switchable {}",
                d.kind,
                d.paired,
                d.connected,
                d.switchable()
            );
        }
    }
}
