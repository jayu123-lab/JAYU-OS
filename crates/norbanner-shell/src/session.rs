//! The session menu's actions: lock, sign out, sleep, hibernate, restart and
//! shut down.

use std::{os::windows::process::CommandExt, process::Command};

use windows::Win32::System::{
    Power::{GetPwrCapabilities, SYSTEM_POWER_CAPABILITIES, SetSuspendState},
    Shutdown::{EWX_LOGOFF, ExitWindowsEx, LockWorkStation, SHTDN_REASON_NONE},
    Threading::{GetCurrentProcess, OpenProcessToken},
};
use windows::{
    Win32::{
        Foundation::{ERROR_NOT_ALL_ASSIGNED, GetLastError, HANDLE, HWND, LPARAM, LUID, WPARAM},
        Security::{
            AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
            SE_PRIVILEGE_ENABLED, SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
            TOKEN_QUERY,
        },
        UI::WindowsAndMessaging::{GetDesktopWindow, PostMessageW, SC_MONITORPOWER, WM_SYSCOMMAND},
    },
    core::Owned,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Lock,
    Logout,
    Sleep,
    Hibernate,
    Reboot,
    Shutdown,
}

impl Action {
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Some(match id {
            "lock" => Self::Lock,
            "logout" => Self::Logout,
            "sleep" | "suspend" => Self::Sleep,
            "hibernate" => Self::Hibernate,
            "reboot" | "restart" => Self::Reboot,
            "shutdown" | "poweroff" => Self::Shutdown,
            _ => return None,
        })
    }
}

/// Runs `action`. Restart and shut down go through `shutdown.exe`, which
/// holds the privilege Windows requires and lets apps save their work.
pub fn run(action: Action) -> windows::core::Result<()> {
    run_with_sleep_window(action, None)
}

/// Runs `action`, using `window` to request Modern Standby without a broadcast.
pub fn run_with_window(action: Action, window: HWND) -> windows::core::Result<()> {
    run_with_sleep_window(action, Some(window))
}

fn run_with_sleep_window(action: Action, sleep_window: Option<HWND>) -> windows::core::Result<()> {
    // SAFETY: Each call only asks Windows to change the session state.
    unsafe {
        match action {
            Action::Lock => LockWorkStation(),
            Action::Logout => ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_NONE),
            Action::Sleep => sleep(sleep_window.unwrap_or_else(|| {
                // SAFETY: Returns the desktop window in the current session.
                GetDesktopWindow()
            })),
            Action::Hibernate => suspend(true),
            Action::Reboot => shutdown(&["/r", "/t", "0"]),
            Action::Shutdown => shutdown(&["/s", "/hybrid", "/t", "0"]),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SleepPath {
    Suspend,
    ModernStandby,
}

fn sleep_path(capabilities: &SYSTEM_POWER_CAPABILITIES) -> SleepPath {
    if capabilities.AoAc && !capabilities.SystemS3 {
        SleepPath::ModernStandby
    } else {
        SleepPath::Suspend
    }
}

fn sleep(window: HWND) -> windows::core::Result<()> {
    let mut capabilities = SYSTEM_POWER_CAPABILITIES::default();
    // SAFETY: `capabilities` is a valid writable output structure.
    if unsafe { GetPwrCapabilities(&mut capabilities) }
        && sleep_path(&capabilities) == SleepPath::ModernStandby
    {
        return post_monitor_power_off(window, |window, message, wparam, lparam| {
            // SAFETY: Posts one system command to JAYU OS's message window.
            unsafe { PostMessageW(Some(window), message, wparam, lparam) }
        });
    }
    suspend(false)
}

fn post_monitor_power_off(
    window: HWND,
    post: impl FnOnce(HWND, u32, WPARAM, LPARAM) -> windows::core::Result<()>,
) -> windows::core::Result<()> {
    post(
        window,
        WM_SYSCOMMAND,
        WPARAM(SC_MONITORPOWER as usize),
        LPARAM(2),
    )
}

fn suspend(hibernate: bool) -> windows::core::Result<()> {
    suspend_with(hibernate, |hibernate, force, disable_wake_events| {
        // SAFETY: The shutdown privilege is enabled on this process token.
        unsafe { SetSuspendState(hibernate, force, disable_wake_events) }
    })
}

fn suspend_with(
    hibernate: bool,
    set_suspend_state: impl FnOnce(bool, bool, bool) -> bool,
) -> windows::core::Result<()> {
    let mut token = HANDLE::default();
    // SAFETY: `token` is a valid out-pointer; the returned handle is owned here.
    unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .map_err(|error| with_context(error, "OpenProcessToken"))?;
    }
    // SAFETY: OpenProcessToken succeeded and returned an owned token handle.
    let token = unsafe { Owned::new(token) };

    let mut luid = LUID::default();
    // SAFETY: `luid` is a valid out-pointer and the privilege name is static.
    unsafe {
        LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut luid)
            .map_err(|error| with_context(error, "LookupPrivilegeValueW"))?;
    }

    let enabled = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [LUID_AND_ATTRIBUTES {
            Luid: luid,
            Attributes: SE_PRIVILEGE_ENABLED,
        }],
    };
    let mut previous = TOKEN_PRIVILEGES::default();
    adjust_privileges(*token, &enabled, Some(&mut previous))
        .map_err(|error| with_context(error, "enable SeShutdownPrivilege"))?;

    let result = call_suspend(hibernate, set_suspend_state)
        .map_err(|error| with_context(error, "SetSuspendState"));
    let restore = adjust_privileges(*token, &previous, None)
        .map_err(|error| with_context(error, "restore SeShutdownPrivilege"));

    if let Err(error) = restore {
        if result.is_err() {
            crate::log::line(&format!(
                "could not restore the shutdown privilege: {error}"
            ));
        }
        return result.and(Err(error));
    }
    result
}

fn with_context(error: windows::core::Error, context: &str) -> windows::core::Error {
    windows::core::Error::new(error.code(), format!("{context}: {error}"))
}

fn adjust_privileges(
    token: HANDLE,
    privileges: &TOKEN_PRIVILEGES,
    previous: Option<&mut TOKEN_PRIVILEGES>,
) -> windows::core::Result<()> {
    // SAFETY: `privileges` and the optional previous-state buffer are valid
    // TOKEN_PRIVILEGES structures for the duration of this call.
    unsafe {
        let mut return_length = 0;
        AdjustTokenPrivileges(
            token,
            false,
            Some(privileges),
            std::mem::size_of::<TOKEN_PRIVILEGES>() as u32,
            previous.map(std::ptr::from_mut),
            Some(std::ptr::from_mut(&mut return_length)),
        )?;
        if GetLastError() == ERROR_NOT_ALL_ASSIGNED {
            return Err(windows::core::Error::from_hresult(
                ERROR_NOT_ALL_ASSIGNED.to_hresult(),
            ));
        }
    }
    Ok(())
}

fn call_suspend(
    hibernate: bool,
    set_suspend_state: impl FnOnce(bool, bool, bool) -> bool,
) -> windows::core::Result<()> {
    if set_suspend_state(hibernate, false, false) {
        Ok(())
    } else {
        // SAFETY: GetLastError reads the error set by SetSuspendState.
        let error = unsafe { GetLastError() };
        Err(windows::core::Error::from_hresult(error.to_hresult()))
    }
}

fn shutdown(args: &[&str]) -> windows::core::Result<()> {
    Command::new("shutdown.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(drop)
        .map_err(|error| windows::core::Error::new(windows::core::HRESULT(-1), error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, SetLastError};

    #[test]
    fn sleep_suspends_without_forcing_or_disabling_wake_events() {
        let mut arguments = None;
        let result = call_suspend(false, |hibernate, force, disable_wake_events| {
            arguments = Some((hibernate, force, disable_wake_events));
            true
        });

        assert!(result.is_ok(), "sleep request failed: {result:?}");
        assert_eq!(arguments, Some((false, false, false)));
    }

    #[test]
    fn suspend_returns_the_windows_error_when_the_power_api_fails() {
        let result = call_suspend(false, |_, _, _| {
            // SAFETY: SetLastError only sets the current test thread's error.
            unsafe { SetLastError(ERROR_ACCESS_DENIED) };
            false
        });

        assert_eq!(
            result.map_err(|error| error.code()),
            Err(ERROR_ACCESS_DENIED.to_hresult())
        );
    }

    #[test]
    fn sleep_enables_the_shutdown_privilege_and_restores_it_afterward() {
        let mut arguments = None;
        let result = suspend_with(false, |hibernate, force, disable_wake_events| {
            arguments = Some((hibernate, force, disable_wake_events));
            true
        });

        assert!(result.is_ok(), "sleep setup failed: {result:?}");
        assert_eq!(arguments, Some((false, false, false)));
    }

    #[test]
    fn modern_standby_is_selected_only_when_s0_is_present_without_s3() {
        let capabilities = SYSTEM_POWER_CAPABILITIES {
            AoAc: true,
            ..Default::default()
        };
        assert_eq!(sleep_path(&capabilities), SleepPath::ModernStandby);

        let legacy_capabilities = SYSTEM_POWER_CAPABILITIES {
            AoAc: true,
            SystemS3: true,
            ..Default::default()
        };
        assert_eq!(sleep_path(&legacy_capabilities), SleepPath::Suspend);
    }

    #[test]
    fn modern_standby_posts_monitor_off_to_only_the_requested_window() {
        let target = HWND(std::ptr::dangling_mut());
        let mut posted = None;
        let result = post_monitor_power_off(target, |window, message, wparam, lparam| {
            posted = Some((window, message, wparam, lparam));
            Ok(())
        });

        assert!(result.is_ok(), "monitor-off request failed: {result:?}");
        assert_eq!(
            posted,
            Some((
                target,
                WM_SYSCOMMAND,
                WPARAM(SC_MONITORPOWER as usize),
                LPARAM(2)
            ))
        );
    }
}
