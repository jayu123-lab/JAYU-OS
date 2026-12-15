//! What Windows' desktop shows: the Recycle Bin and the files of the
//! user's and the public Desktop folders, for JAYU OS's own desktop. Also
//! where Windows' desktop has its icons, so JAYU OS's starts the same.
//!
//! Everything here requires COM on the calling thread and touches the
//! disk: call it off the UI thread.

use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

use windows::{
    Win32::{
        Foundation::HWND,
        System::{
            Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, IServiceProvider},
            Variant::VARIANT,
        },
        UI::{
            Shell::{
                FO_DELETE, FOF_ALLOWUNDO, FOLDERID_Desktop, FOLDERID_PublicDesktop, IFolderView2,
                IShellBrowser, IShellItem, IShellWindows, KF_FLAG_DEFAULT,
                SHCreateItemFromParsingName, SHFILEOPSTRUCTW, SHFileOperationW,
                SHGetKnownFolderPath, SHOP_FILEPATH, SHObjectProperties, SID_STopLevelBrowser,
                SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY, SVGIO_ALLVIEW, SWC_DESKTOP,
                SWFO_NEEDDISPATCH, ShellWindows,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, Interface, PCWSTR, PWSTR},
};

/// The Recycle Bin's parsing name.
pub const RECYCLE_BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";

/// Something on the desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopItem {
    /// Parsing name: the file's path, or a shell folder's `::{CLSID}`. It
    /// opens the item and finds its icon.
    pub id: String,
    /// The name Explorer shows (no `.lnk`, extensions as the user prefers).
    pub name: String,
    /// The file itself, for items that are files or folders.
    pub path: Option<PathBuf>,
    pub kind: Kind,
    /// Where a shortcut leads (a program's path, a `steam://` link…),
    /// lowercase; empty for other items. It tells games and apps apart.
    pub target: String,
}

/// What a desktop item is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// A shortcut or program: something to start.
    #[default]
    App,
    Folder,
    /// A document, picture, archive…
    File,
    /// The Recycle Bin and other shell places.
    System,
}

/// What a file on the desktop is, and where it leads if it is a shortcut.
fn kind_of(path: &Path) -> (Kind, String) {
    if path.is_dir() {
        return (Kind::Folder, String::new());
    }
    let extension = path
        .extension()
        .map(|x| x.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "lnk" => {
            let target = shortcut_target(path).unwrap_or_default().to_lowercase();
            // A shortcut to a folder is a folder; to a document, a file.
            let kind = if target.is_empty() || target.ends_with(".exe") || target.starts_with("::")
            {
                Kind::App
            } else if Path::new(&target).is_dir() {
                Kind::Folder
            } else {
                Kind::App
            };
            (kind, target)
        }
        "url" => (
            Kind::App,
            internet_shortcut(path).unwrap_or_default().to_lowercase(),
        ),
        "exe" | "appref-ms" | "bat" | "cmd" | "ps1" => {
            (Kind::App, path.to_string_lossy().to_lowercase())
        }
        _ => (Kind::File, String::new()),
    }
}

/// The target of a `.lnk` shortcut.
fn shortcut_target(path: &Path) -> Option<String> {
    use windows::Win32::{
        Storage::EnhancedStorage::PKEY_Link_TargetParsingPath,
        UI::Shell::PropertiesSystem::{
            GPS_DEFAULT, IPropertyStore, SHGetPropertyStoreFromParsingName,
        },
    };
    // SAFETY: COM call with a path string alive for its duration.
    let value = unsafe {
        let store: IPropertyStore =
            SHGetPropertyStoreFromParsingName(&HSTRING::from(path.as_os_str()), None, GPS_DEFAULT)
                .ok()?;
        store.GetValue(&PKEY_Link_TargetParsingPath).ok()?
    };
    let text = value.to_string();
    (!text.is_empty()).then_some(text)
}

/// The address in an Internet shortcut (`.url`, as Steam and Epic write
/// for games).
fn internet_shortcut(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines()
        .find_map(|line| line.trim().strip_prefix("URL="))
        .map(str::to_string)
}

/// The user's and the public Desktop folders.
#[must_use]
pub fn folders() -> Vec<PathBuf> {
    [FOLDERID_Desktop, FOLDERID_PublicDesktop]
        .iter()
        .filter_map(|id| {
            // SAFETY: The returned string is copied, then freed.
            unsafe {
                let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
                let text = path.to_string().ok();
                CoTaskMemFree(Some(path.0 as *const _));
                text.map(PathBuf::from)
            }
        })
        .collect()
}

/// When each Desktop folder last changed: a new value means files came,
/// went or were renamed.
#[must_use]
pub fn stamp() -> Vec<Option<SystemTime>> {
    folders()
        .iter()
        .map(|folder| std::fs::metadata(folder).and_then(|m| m.modified()).ok())
        .collect()
}

/// Everything the desktop shows, the Recycle Bin first, then by name.
#[must_use]
pub fn list() -> Vec<DesktopItem> {
    let mut items = vec![DesktopItem {
        id: RECYCLE_BIN.to_string(),
        name: display_name(RECYCLE_BIN).unwrap_or_else(|| "Recycle Bin".into()),
        path: None,
        kind: Kind::System,
        target: String::new(),
    }];
    let mut files: Vec<DesktopItem> = Vec::new();
    for folder in folders() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if is_hidden(&path) {
                continue;
            }
            let id = path.to_string_lossy().to_string();
            let name = display_name(&id).unwrap_or_else(|| {
                path.file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            });
            if files.iter().any(|f| f.id.eq_ignore_ascii_case(&id)) {
                continue;
            }
            let (kind, target) = kind_of(&path);
            files.push(DesktopItem {
                id,
                name,
                path: Some(path),
                kind,
                target,
            });
        }
    }
    files.sort_by_key(|item| item.name.to_lowercase());
    items.extend(files);
    items
}

/// Hidden and system files (`desktop.ini`) stay hidden, as in Explorer.
fn is_hidden(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 0x2;
    const SYSTEM: u32 = 0x4;
    std::fs::metadata(path).is_ok_and(|m| m.file_attributes() & (HIDDEN | SYSTEM) != 0)
}

fn display_name(id: &str) -> Option<String> {
    // SAFETY: The item is the shell's; the name is copied, then freed.
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(id), None).ok()?;
        take(item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?)
    }
}

unsafe fn take(text: PWSTR) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: A CoTaskMem string from the shell, freed once copied.
    unsafe {
        let value = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const _));
        value.filter(|v| !v.is_empty())
    }
}

/// Where Windows' desktop shows each item: its parsing name and the
/// top-left corner of its icon, in physical pixels from the primary
/// screen's top-left. Empty if Explorer's desktop is not running.
#[must_use]
pub fn windows_layout() -> Vec<(String, i32, i32)> {
    windows_layout_inner().unwrap_or_default()
}

fn windows_layout_inner() -> windows::core::Result<Vec<(String, i32, i32)>> {
    // SAFETY: Documented shell automation: the desktop's folder view, read
    // only; every ID list from it is freed.
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        let location = VARIANT::from(0i32); // CSIDL_DESKTOP
        let root = VARIANT::default();
        let mut hwnd = 0i32;
        let dispatch =
            windows.FindWindowSW(&location, &root, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
        let provider: IServiceProvider = dispatch.cast()?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
        let view: IFolderView2 = browser.QueryActiveShellView()?.cast()?;
        let count = view.ItemCount(SVGIO_ALLVIEW)?;
        let mut cells = Vec::new();
        for i in 0..count {
            let Ok(item) = view.GetItem::<IShellItem>(i) else {
                continue;
            };
            let Some(id) = item
                .GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)
                .ok()
                .and_then(|t| take(t))
            else {
                continue;
            };
            let Ok(pidl) = view.Item(i) else { continue };
            let position = view.GetItemPosition(pidl);
            CoTaskMemFree(Some(pidl as *const _));
            if let Ok(at) = position {
                cells.push((id, at.x, at.y));
            }
        }
        Ok(cells)
    }
}

/// Opens an item as a double-click on Windows' desktop does.
pub fn open(id: &str) {
    let target = if id.starts_with("::") {
        format!("shell:{id}")
    } else {
        id.to_string()
    };
    let _ = crate::launcher::open(&target);
}

/// Opens File Explorer with the item selected.
pub fn reveal(path: &Path) {
    let argument = format!("/select,\"{}\"", path.display());
    // SAFETY: The strings live for the call.
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            windows::core::w!("open"),
            windows::core::w!("explorer.exe"),
            &HSTRING::from(argument),
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// Moves a file or folder to the Recycle Bin, with Explorer's own
/// confirmation and progress. `true` if it went.
pub fn recycle(owner: isize, path: &Path) -> bool {
    // Double-null-terminated list of one path.
    let from: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain([0, 0])
        .collect();
    let mut operation = SHFILEOPSTRUCTW {
        hwnd: HWND(owner as *mut _),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: FOF_ALLOWUNDO.0 as u16,
        ..Default::default()
    };
    // SAFETY: The path buffer outlives the call.
    unsafe { SHFileOperationW(&mut operation) == 0 && !operation.fAnyOperationsAborted.as_bool() }
}

/// Explorer's Properties window for an item.
pub fn properties(id: &str) {
    // SAFETY: The string lives for the call.
    unsafe {
        let _ = SHObjectProperties(None, SHOP_FILEPATH, &HSTRING::from(id), PCWSTR::null());
    }
}

/// Makes a new folder on the user's Desktop ("New folder", "New folder (2)"
/// …) and returns it.
#[must_use]
pub fn new_folder(base: &str) -> Option<PathBuf> {
    let desktop = folders().into_iter().next()?;
    for n in 1..100 {
        let name = if n == 1 {
            base.to_string()
        } else {
            format!("{base} ({n})")
        };
        let path = desktop.join(name);
        if !path.exists() {
            return std::fs::create_dir(&path).ok().map(|()| path);
        }
    }
    None
}
