//! Wi-Fi: the networks around, connecting (with a password when the network
//! asks for one), disconnecting, forgetting a saved network, and the radio.
//!
//! A password goes straight to Windows, which keeps it in the network's
//! profile as for any network joined from its own panel; nothing here
//! stores or logs it.
//!
//! Every call blocks on Windows (a scan takes a few seconds): call them off
//! the UI thread, on a thread with COM initialized.

use windows::{
    Devices::{
        Radios::{Radio, RadioKind, RadioState},
        WiFi::{WiFiAdapter, WiFiAvailableNetwork, WiFiConnectionStatus, WiFiReconnectionKind},
    },
    Networking::Connectivity::NetworkAuthenticationType,
    Security::Credentials::PasswordCredential,
    Win32::{
        Foundation::HANDLE,
        NetworkManagement::WiFi::{
            WLAN_INTERFACE_INFO_LIST, WLAN_PROFILE_INFO_LIST, WlanCloseHandle, WlanDeleteProfile,
            WlanEnumInterfaces, WlanFreeMemory, WlanGetProfileList, WlanOpenHandle,
        },
        System::Registry::{
            HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
        },
    },
    core::{GUID, HSTRING, w},
};

/// A network in range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    pub ssid: String,
    /// Signal, 0–4.
    pub bars: u8,
    /// It asks for a password (or a sign-in).
    pub secured: bool,
    /// Windows has a profile for it: it joins without asking again.
    pub saved: bool,
    pub connected: bool,
}

/// What a scan found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// There is a Wi-Fi adapter.
    pub adapter: bool,
    /// Its radio is on.
    pub on: bool,
    /// Windows lets desktop apps see the networks (it ties that to the
    /// location permission).
    pub location: bool,
    /// Strongest first, the connected one leading.
    pub networks: Vec<Network>,
}

/// How joining a network went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Connected,
    /// It needs a password and none was given.
    NeedsPassword,
    WrongPassword,
    /// It is out of range now.
    Unavailable,
    Failed,
}

fn adapter() -> Option<WiFiAdapter> {
    let _ = WiFiAdapter::RequestAccessAsync().ok()?.join();
    let list = WiFiAdapter::FindAllAdaptersAsync().ok()?.join().ok()?;
    if list.Size().ok()? == 0 {
        return None;
    }
    list.GetAt(0).ok()
}

fn wifi_radio() -> Option<Radio> {
    let _ = Radio::RequestAccessAsync().ok()?.join();
    let radios = Radio::GetRadiosAsync().ok()?.join().ok()?;
    (0..radios.Size().ok()?)
        .filter_map(|i| radios.GetAt(i).ok())
        .find(|r| r.Kind().ok() == Some(RadioKind::WiFi))
}

/// Whether the Wi-Fi radio is on (true when Windows does not say).
#[must_use]
pub fn radio_on() -> bool {
    wifi_radio()
        .and_then(|r| r.State().ok())
        .is_none_or(|s| s == RadioState::On)
}

/// Turns the Wi-Fi radio on or off.
pub fn set_radio(on: bool) {
    if let Some(radio) = wifi_radio() {
        let state = if on { RadioState::On } else { RadioState::Off };
        let _ = radio.SetStateAsync(state).and_then(|op| op.join());
    }
}

fn connected_ssid(adapter: &WiFiAdapter) -> Option<String> {
    let profile = adapter
        .NetworkAdapter()
        .ok()?
        .GetConnectedProfileAsync()
        .ok()?
        .join()
        .ok()?;
    if !profile.IsWlanConnectionProfile().ok()? {
        return None;
    }
    let ssid = profile
        .WlanConnectionProfileDetails()
        .ok()?
        .GetConnectedSsid()
        .ok()?
        .to_string();
    (!ssid.is_empty()).then_some(ssid)
}

fn is_secured(network: &WiFiAvailableNetwork) -> bool {
    network
        .SecuritySettings()
        .and_then(|s| s.NetworkAuthenticationType())
        .is_ok_and(|kind| {
            !matches!(
                kind,
                NetworkAuthenticationType::Open80211
                    | NetworkAuthenticationType::None
                    | NetworkAuthenticationType::Owe
            )
        })
}

/// Looks for networks (a few seconds) and reports them.
#[must_use]
pub fn scan() -> Report {
    let mut report = Report {
        location: location_allowed(),
        ..Report::default()
    };
    let Some(adapter) = adapter() else {
        return report;
    };
    report.adapter = true;
    report.on = radio_on();
    if !report.on {
        return report;
    }
    let _ = adapter.ScanAsync().and_then(|op| op.join());
    let saved = saved_profiles();
    let connected = connected_ssid(&adapter);
    let Ok(list) = adapter.NetworkReport().and_then(|r| r.AvailableNetworks()) else {
        return report;
    };
    for i in 0..list.Size().unwrap_or(0) {
        let Ok(network) = list.GetAt(i) else {
            continue;
        };
        let ssid = network.Ssid().map(|s| s.to_string()).unwrap_or_default();
        // Hidden networks have no name to show.
        if ssid.is_empty() {
            continue;
        }
        let bars = network.SignalBars().unwrap_or(0).min(4);
        // One row per name: the same network on several access points.
        if let Some(seen) = report.networks.iter_mut().find(|n| n.ssid == ssid) {
            seen.bars = seen.bars.max(bars);
            continue;
        }
        report.networks.push(Network {
            connected: connected.as_deref() == Some(ssid.as_str()),
            saved: saved.contains(&ssid),
            secured: is_secured(&network),
            ssid,
            bars,
        });
    }
    report.networks.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then(b.bars.cmp(&a.bars))
            .then(a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
    });
    report
}

/// Joins `ssid`, with `password` when given; Windows remembers the network
/// and joins it again by itself.
#[must_use]
pub fn connect(ssid: &str, password: Option<&str>) -> Outcome {
    let Some(adapter) = adapter() else {
        return Outcome::Failed;
    };
    let find = |adapter: &WiFiAdapter| -> Option<WiFiAvailableNetwork> {
        let list = adapter.NetworkReport().ok()?.AvailableNetworks().ok()?;
        (0..list.Size().ok()?)
            .filter_map(|i| list.GetAt(i).ok())
            .filter(|n| n.Ssid().is_ok_and(|s| s == ssid))
            .max_by_key(|n| n.SignalBars().unwrap_or(0))
    };
    let network = match find(&adapter) {
        Some(network) => network,
        None => {
            let _ = adapter.ScanAsync().and_then(|op| op.join());
            match find(&adapter) {
                Some(network) => network,
                None => return Outcome::Unavailable,
            }
        }
    };
    let operation = match password {
        Some(password) => {
            let Ok(credential) = PasswordCredential::new() else {
                return Outcome::Failed;
            };
            if credential.SetPassword(&HSTRING::from(password)).is_err() {
                return Outcome::Failed;
            }
            adapter.ConnectWithPasswordCredentialAsync(
                &network,
                WiFiReconnectionKind::Automatic,
                &credential,
            )
        }
        None => adapter.ConnectAsync(&network, WiFiReconnectionKind::Automatic),
    };
    let Ok(status) = operation
        .and_then(|op| op.join())
        .and_then(|result| result.ConnectionStatus())
    else {
        return Outcome::Failed;
    };
    match status {
        WiFiConnectionStatus::Success => Outcome::Connected,
        WiFiConnectionStatus::InvalidCredential if password.is_some() => Outcome::WrongPassword,
        WiFiConnectionStatus::InvalidCredential => Outcome::NeedsPassword,
        WiFiConnectionStatus::NetworkNotAvailable | WiFiConnectionStatus::Timeout => {
            Outcome::Unavailable
        }
        _ => Outcome::Failed,
    }
}

/// Leaves the current network.
pub fn disconnect() {
    if let Some(adapter) = adapter() {
        let _ = adapter.Disconnect();
    }
}

/// A WLAN API session, closed on drop.
struct Wlan(HANDLE);

impl Wlan {
    fn open() -> Option<Self> {
        let mut version = 0;
        let mut handle = HANDLE::default();
        // SAFETY: Out-parameters of the sizes the API expects.
        let status = unsafe { WlanOpenHandle(2, None, &raw mut version, &raw mut handle) };
        (status == 0).then_some(Self(handle))
    }

    fn interfaces(&self) -> Vec<GUID> {
        // SAFETY: The list is read within its reported length and freed
        // with WlanFreeMemory.
        unsafe {
            let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
            if WlanEnumInterfaces(self.0, None, &raw mut list) != 0 || list.is_null() {
                return Vec::new();
            }
            let count = (*list).dwNumberOfItems as usize;
            let items = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), count);
            let guids = items.iter().map(|i| i.InterfaceGuid).collect();
            WlanFreeMemory(list.cast());
            guids
        }
    }
}

impl Drop for Wlan {
    fn drop(&mut self) {
        // SAFETY: Closes the handle opened in `open`.
        unsafe {
            let _ = WlanCloseHandle(self.0, None);
        }
    }
}

/// The names of the networks Windows has profiles for.
fn saved_profiles() -> Vec<String> {
    let Some(wlan) = Wlan::open() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for guid in wlan.interfaces() {
        // SAFETY: As in `interfaces`.
        unsafe {
            let mut list: *mut WLAN_PROFILE_INFO_LIST = std::ptr::null_mut();
            if WlanGetProfileList(wlan.0, &raw const guid, None, &raw mut list) != 0
                || list.is_null()
            {
                continue;
            }
            let count = (*list).dwNumberOfItems as usize;
            let items = std::slice::from_raw_parts((*list).ProfileInfo.as_ptr(), count);
            for item in items {
                let name = &item.strProfileName;
                let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
                names.push(String::from_utf16_lossy(&name[..len]));
            }
            WlanFreeMemory(list.cast());
        }
    }
    names
}

/// Forgets `ssid`: Windows drops its profile (and its password).
pub fn forget(ssid: &str) {
    let Some(wlan) = Wlan::open() else {
        return;
    };
    let name = HSTRING::from(ssid);
    for guid in wlan.interfaces() {
        // SAFETY: A plain call with a live handle and interface.
        unsafe {
            let _ = WlanDeleteProfile(wlan.0, &raw const guid, &name, None);
        }
    }
}

/// Whether the location permission lets desktop apps see Wi-Fi networks.
#[must_use]
pub fn location_allowed() -> bool {
    const STORE: &str =
        r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\location";
    let denied = |root: HKEY, path: &str| read_string(root, path).is_some_and(|v| v == "Deny");
    !(denied(HKEY_LOCAL_MACHINE, STORE)
        || denied(HKEY_CURRENT_USER, STORE)
        || denied(HKEY_CURRENT_USER, &format!(r"{STORE}\NonPackaged")))
}

fn read_string(root: HKEY, path: &str) -> Option<String> {
    let mut buffer = [0u16; 64];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: The buffer has the size passed.
    unsafe {
        RegGetValueW(
            root,
            &HSTRING::from(path),
            w!("Value"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&raw mut size),
        )
        .ok()
        .ok()?;
    }
    let len = (size as usize / 2).saturating_sub(1).min(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]))
}

#[cfg(test)]
mod tests {
    /// Scans the real adapter (read-only); run by hand with `--ignored`.
    #[test]
    #[ignore = "needs a Wi-Fi adapter"]
    fn scans() {
        // SAFETY: COM for this test thread.
        let _ = unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_MULTITHREADED,
            )
        };
        let report = super::scan();
        println!(
            "adapter {} on {} location {} networks {}",
            report.adapter,
            report.on,
            report.location,
            report.networks.len()
        );
        for n in &report.networks {
            println!(
                "  bars {} secured {} saved {} connected {}",
                n.bars, n.secured, n.saved, n.connected
            );
        }
    }
}
