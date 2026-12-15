//! Windows' own file picker, for choosing a program or shortcut to pin to
//! the bar (a game's launcher, a script).

use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::Shell::{
            Common::COMDLG_FILTERSPEC, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
            FOS_NODEREFERENCELINKS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

/// Asks for a program or shortcut (`.exe`, `.lnk`, `.url`, `.bat`, `.cmd`)
/// and returns its path, or `None` when cancelled. A shortcut is returned
/// as itself, not what it points to, so its own icon and arguments are
/// kept. Blocks until the picker closes; needs COM on this thread.
pub fn program(owner: HWND, title: &str) -> Option<String> {
    let title = HSTRING::from(title);
    // SAFETY: COM calls on this (COM) thread; the strings outlive them and
    // the returned path is freed with CoTaskMemFree.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let filters = [COMDLG_FILTERSPEC {
            pszName: w!("Programs and shortcuts"),
            pszSpec: w!("*.exe;*.lnk;*.url;*.bat;*.cmd"),
        }];
        dialog.SetFileTypes(&filters).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog
            .SetOptions(options | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_NODEREFERENCELINKS)
            .ok()?;
        dialog.SetTitle(PCWSTR(title.as_ptr())).ok()?;
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as _));
        path.filter(|p| !p.is_empty())
    }
}
