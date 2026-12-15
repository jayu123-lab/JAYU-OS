//! Everything the user can ask the shell to do, from a click, a key, a
//! hotkey or an IPC command.

use norbanner_shell::session;

use crate::media::Control;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    ToggleLauncher,
    ToggleSession,
    ToggleDashboard,
    /// Switches the dashboard category.
    DashboardPage(crate::modules::dashboard::Page),
    /// Opens the dashboard on its weather page (the bar's weather item).
    OpenWeather,
    /// Looks the weather up again.
    RefreshWeather,
    CloseDrawers,
    /// Opens the app with this shell id and closes the launcher.
    Launch(String),
    /// Opens the app with this shell id as administrator (UAC), as the
    /// taskbar's "Run as administrator" does.
    LaunchAsAdmin(String),
    /// Opens the app with this shell id from a launcher row, whose
    /// right-click menu is the Start menu's.
    LauncherApp(String),
    /// Runs the launcher row at this index.
    LauncherRun(usize),
    LauncherSelect(usize),
    /// Scrolls the launcher's app list (the wheel gives the direction).
    LauncherListScroll(i32),
    /// Shows categories, one category or the A–Z list in the launcher.
    LauncherView(crate::modules::launcher::View),
    /// Opens a file (a recent document's shortcut) and closes the launcher.
    OpenPath(std::path::PathBuf),
    /// Windows' screen snip overlay.
    Screenshot,
    /// Windows' clipboard history, for the window that was in front.
    ClipboardHistory,
    /// Windows' emoji panel, for the window that was in front.
    EmojiPanel,
    /// Opens a web search for this text.
    WebSearch(String),
    Session(session::Action),
    /// Brings an app's windows forward (switching desktop if needed); if it
    /// is already in front, cycles its windows or minimizes it, as the
    /// taskbar does.
    ActivateApp {
        desktop: usize,
        windows: Vec<isize>,
    },
    StepDesktop(i32),
    Media(Control),
    /// Shows or hides the lyrics island.
    ToggleLyrics,
    /// Moves the lyrics earlier (+) or later (−) by steps of a quarter second.
    LyricsOffset(i32),
    ToggleMute,
    VolumeStep(i32),
    BrightnessStep(isize, i32),
    /// Steps an app's volume in the mixer (its id; the wheel gives the
    /// direction).
    AppVolumeStep(u64, i32),
    /// Mutes or unmutes an app in the mixer.
    MixerMute(u64),
    /// Opens or closes the volume mixer beside the volume slider.
    ToggleMixer,
    /// Makes this sound device (an endpoint id) Windows' default.
    SetAudioDevice(String),
    /// Starts or stops listening to the microphone in the mixer.
    ToggleMicTest,
    /// Opens Windows' spatial sound setting for the speakers.
    OpenSpatialSound,
    /// Opens or closes the Wi-Fi panel beside the bar's network icon.
    ToggleWifi,
    /// Looks for networks again.
    WifiRefresh,
    /// Turns the Wi-Fi radio on or off.
    WifiRadio(bool),
    /// Opens (or closes) a network's row in the Wi-Fi panel.
    WifiSelect(String),
    /// Joins the open row's network (with the typed password if it asks).
    WifiConnect,
    WifiDisconnect,
    /// Forgets a saved network (its profile and password).
    WifiForget(String),
    /// Shows or hides the typed password.
    WifiReveal,
    /// Windows' location settings (Wi-Fi lists depend on them).
    OpenLocationSettings,
    /// Brings the app that is playing to the front (opens it if it has no
    /// window): a click on a song's cover.
    OpenPlayer,
    /// Cleans up the liquid the drip music widget left on this screen
    /// (by number).
    CleanDrip(u32),
    /// Opens or closes the Bluetooth panel beside the bar's Bluetooth icon.
    ToggleBluetooth,
    /// Opens or closes the battery panel beside the bar's battery icon.
    ToggleBattery,
    /// Looks for Bluetooth devices nearby.
    BluetoothSearch,
    /// Turns the Bluetooth radio on or off.
    BluetoothRadio(bool),
    /// Opens (or closes) a device's row.
    BluetoothSelect(String),
    BluetoothPair(String),
    BluetoothUnpair(String),
    /// Connects (`true`) or disconnects a paired audio device.
    BluetoothSwitch(String, bool),
    /// Opens the background apps bubble (a click on the tray button).
    ShowTrayBubble,
    /// Brings forward (or opens) a background app from the tray bubble.
    OpenTrayApp(String),
    /// Closes a background app from the tray bubble.
    CloseTrayApp(String),
    OpenNetworkSettings,
    OpenBluetoothSettings,
    OpenSoundSettings,
    OpenPowerSettings,
    OpenDateSettings,
    OpenSettings,
    /// Opens Windows' Task Manager.
    TaskManager,
    /// Opens Settings, which installs the newer version, from its bubble.
    InstallUpdate,
    /// PLAY on the Star Play start screen.
    StarPlay,
    /// Puts the update bubble away until a newer version still.
    DismissUpdate,
    FocusWindow(isize),
    /// Asks a window to close, as its own close button does.
    CloseWindow(isize),
    /// Pins an app to the bar, or unpins it (an app's id or a window's).
    TogglePin(String),
    /// Something done to the desktop's widgets.
    Desk(Desk),
    CalendarMonth(i32),
    SetWallpaper(std::path::PathBuf),
    SetVariant(String),
    SetMode(bool),
    CopyText(String),
    Quit,
    /// Back to Windows as it was: closes JAYU OS, gives Windows' taskbar
    /// back and restarts File Explorer (after asking).
    ReturnToWindows,
    /// Turns the neon frame around the windows on or off.
    ToggleNeon,
}

/// What can be done to the desktop's widgets.
#[derive(Clone, Debug, PartialEq)]
pub enum Desk {
    /// Starts or ends editing the desktop.
    Edit(bool),
    /// Adds a widget of this kind on this screen (0 = main).
    Add(String, u32),
    Remove(usize),
    /// Starts writing in this notes widget.
    WriteNote(usize),
    /// Shows this kept note in this notes widget, to go on writing it.
    OpenNote(usize, u64),
    /// Starts a new note in this notes widget (the one it showed stays kept).
    NewNote(usize),
    /// Deletes a kept note for good.
    DeleteNote(u64),
    /// Scrolls a notes widget's strip of kept notes: +1 on, −1 back.
    ScrollNotes(usize, i32),
    /// Opens the folder the notes are kept in.
    NotesFolder,
    /// Picks the widget the editor's inspector shows (`None`: none).
    Select(Option<usize>),
    SetStyle(usize, String),
    /// A theme role (`primary`…) or a colour of the user's (`#rrggbb`).
    SetColor(usize, String),
    SetBackground(usize, String),
    /// Degrees of tilt.
    SetTilt(usize, i32),
    /// Degrees of vertical tilt (around the horizontal axis).
    SetTiltY(usize, i32),
    SetFont(usize, String),
    TogglePart(usize, String),
    /// Back to the style's designed size.
    ResetSize(usize),
}
