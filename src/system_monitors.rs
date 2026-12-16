use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
use windows::Win32::System::Com::{
    CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioState {
    pub volume_percent: i32,
    pub is_muted: bool,
}

impl Default for AudioState {
    fn default() -> Self {
        Self {
            volume_percent: 50,
            is_muted: false,
        }
    }
}

pub struct AudioMonitor {
    enumerator: Option<IMMDeviceEnumerator>,
    endpoint: Option<IAudioEndpointVolume>,
    last_state: Option<AudioState>,
    poll_counter: u32,
}

impl Default for AudioMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioMonitor {
    pub fn new() -> Self {
        let mut monitor = Self {
            enumerator: None,
            endpoint: None,
            last_state: None,
            poll_counter: 0,
        };
        monitor.init_com_objects();
        // Establish initial baseline so startup does not pop up the Volume HUD immediately
        if let Some(state) = monitor.read_state() {
            monitor.last_state = Some(state);
        }
        monitor
    }

    fn init_com_objects(&mut self) {
        unsafe {
            if self.enumerator.is_none() {
                self.enumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).ok();
            }
            if let Some(ref enumerator) = self.enumerator {
                self.endpoint = enumerator
                    .GetDefaultAudioEndpoint(eRender, eConsole)
                    .ok()
                    .and_then(|dev| dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok());
            }
        }
    }

    fn read_state(&mut self) -> Option<AudioState> {
        // Periodically refresh default audio endpoint in case headphones/speakers switched
        self.poll_counter = self.poll_counter.wrapping_add(1);
        if self.endpoint.is_none() || self.poll_counter.is_multiple_of(40) {
            self.init_com_objects();
        }

        let endpoint = self.endpoint.as_ref()?;
        unsafe {
            let scalar = match endpoint.GetMasterVolumeLevelScalar() {
                Ok(v) => v,
                Err(_) => {
                    self.endpoint = None;
                    return None;
                }
            };
            let muted = match endpoint.GetMute() {
                Ok(m) => m.as_bool(),
                Err(_) => {
                    self.endpoint = None;
                    return None;
                }
            };
            Some(AudioState {
                volume_percent: (scalar * 100.0).round().clamp(0.0, 100.0) as i32,
                is_muted: muted,
            })
        }
    }

    /// Polls CoreAudio endpoint volume & mute. Returns `Some(AudioState)` only when changed.
    pub fn poll(&mut self) -> Option<AudioState> {
        let current = self.read_state()?;
        match self.last_state {
            Some(prev) if prev == current => None,
            _ => {
                self.last_state = Some(current);
                Some(current)
            }
        }
    }

    /// Returns the most recently observed audio state (for status cards / expanded Island).
    pub fn current(&self) -> AudioState {
        self.last_state.unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatteryAlert {
    pub title: String,
    pub subtitle: String,
    pub percent: i32,
    pub is_charging: bool,
    pub is_low: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryStatus {
    pub has_battery: bool,
    pub percent: i32,
    pub is_charging: bool,
}

impl Default for BatteryStatus {
    fn default() -> Self {
        Self {
            has_battery: false,
            percent: 100,
            is_charging: true,
        }
    }
}

pub struct BatteryMonitor {
    last_status: BatteryStatus,
    initialized: bool,
    low_alerted: bool,
    critical_alerted: bool,
    full_alerted: bool,
}

impl Default for BatteryMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl BatteryMonitor {
    pub fn new() -> Self {
        let mut monitor = Self {
            last_status: BatteryStatus::default(),
            initialized: false,
            low_alerted: false,
            critical_alerted: false,
            full_alerted: false,
        };
        if let Some(status) = read_battery_status() {
            monitor.last_status = status;
            monitor.initialized = true;
            if status.has_battery && !status.is_charging {
                monitor.low_alerted = status.percent <= 20;
                monitor.critical_alerted = status.percent <= 10;
            }
            if status.has_battery && status.is_charging && status.percent >= 100 {
                monitor.full_alerted = true;
            }
        }
        monitor
    }

    pub fn status(&self) -> BatteryStatus {
        self.last_status
    }

    /// Polls `GetSystemPowerStatus`. Returns `Some(BatteryAlert)` on charger plug/unplug,
    /// low battery (<=20%), critical battery (<=10%), or full charge (100%) transitions.
    pub fn poll(&mut self) -> Option<BatteryAlert> {
        let current = read_battery_status()?;
        if !current.has_battery {
            self.last_status = current;
            self.initialized = true;
            return None;
        }

        if !self.initialized {
            self.last_status = current;
            self.initialized = true;
            return None;
        }

        let prev = self.last_status;
        self.last_status = current;

        if current.is_charging != prev.is_charging {
            if current.is_charging {
                self.low_alerted = false;
                self.critical_alerted = false;
                self.full_alerted = current.percent >= 100;
                return Some(BatteryAlert {
                    title: "Charging".to_string(),
                    subtitle: format!("{}% · Power Connected", current.percent),
                    percent: current.percent,
                    is_charging: true,
                    is_low: false,
                });
            } else {
                self.full_alerted = false;
                let is_low = current.percent <= 20;
                return Some(BatteryAlert {
                    title: "On Battery".to_string(),
                    subtitle: format!("{}% Remaining", current.percent),
                    percent: current.percent,
                    is_charging: false,
                    is_low,
                });
            }
        }

        if !current.is_charging {
            if current.percent <= 10 && !self.critical_alerted {
                self.critical_alerted = true;
                self.low_alerted = true;
                return Some(BatteryAlert {
                    title: "Critical Battery".to_string(),
                    subtitle: format!("{}% · Connect Power Now", current.percent),
                    percent: current.percent,
                    is_charging: false,
                    is_low: true,
                });
            }
            if current.percent <= 20 && !self.low_alerted {
                self.low_alerted = true;
                return Some(BatteryAlert {
                    title: "Low Battery".to_string(),
                    subtitle: format!("{}% Remaining", current.percent),
                    percent: current.percent,
                    is_charging: false,
                    is_low: true,
                });
            }
        } else if current.percent >= 100 && !self.full_alerted {
            self.full_alerted = true;
            return Some(BatteryAlert {
                title: "Fully Charged".to_string(),
                subtitle: "100% · Ready to Unplug".to_string(),
                percent: 100,
                is_charging: true,
                is_low: false,
            });
        }

        None
    }
}

fn read_battery_status() -> Option<BatteryStatus> {
    unsafe {
        let mut sps = SYSTEM_POWER_STATUS::default();
        GetSystemPowerStatus(&mut sps).ok()?;
        let no_battery = (sps.BatteryFlag & 128) != 0 || sps.BatteryLifePercent == 255;
        if no_battery {
            return Some(BatteryStatus {
                has_battery: false,
                percent: 100,
                is_charging: true,
            });
        }
        Some(BatteryStatus {
            has_battery: true,
            percent: i32::from(sps.BatteryLifePercent.min(100)),
            is_charging: sps.ACLineStatus == 1 || (sps.BatteryFlag & 8) != 0,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MediaInfo {
    pub has_media: bool,
    pub is_playing: bool,
    pub title: String,
    pub artist: String,
    pub source_app: String,
}

enum MediaCommand {
    TogglePlayPause,
    NextTrack,
    PrevTrack,
    Shutdown,
}

/// Non-blocking WinRT SMTC (`GlobalSystemMediaTransportControlsSessionManager`) monitor.
/// Runs WinRT async calls on a lightweight background MTA thread so the 120 FPS UI thread never blocks.
pub struct MediaMonitor {
    shared_info: Arc<Mutex<MediaInfo>>,
    cmd_tx: Option<Sender<MediaCommand>>,
    worker: Option<JoinHandle<()>>,
}

impl Default for MediaMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaMonitor {
    pub fn new() -> Self {
        let shared_info = Arc::new(Mutex::new(MediaInfo::default()));
        let (tx, rx) = mpsc::channel::<MediaCommand>();
        let info_clone = Arc::clone(&shared_info);

        let worker = thread::Builder::new()
            .name("glassdock-smtc".to_string())
            .spawn(move || {
                run_smtc_worker(info_clone, rx);
            })
            .ok();

        Self {
            shared_info,
            cmd_tx: Some(tx),
            worker,
        }
    }

    pub fn poll(&self) -> MediaInfo {
        self.shared_info
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn toggle_play_pause(&self) {
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(MediaCommand::TogglePlayPause);
        }
    }

    pub fn next_track(&self) {
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(MediaCommand::NextTrack);
        }
    }

    pub fn prev_track(&self) {
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(MediaCommand::PrevTrack);
        }
    }
}

impl Drop for MediaMonitor {
    fn drop(&mut self) {
        if let Some(tx) = self.cmd_tx.take() {
            let _ = tx.send(MediaCommand::Shutdown);
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn run_smtc_worker(shared_info: Arc<Mutex<MediaInfo>>, rx: mpsc::Receiver<MediaCommand>) {
    let com_initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };

    let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> =
        request_smtc_manager();
    let mut retry_ticks: u32 = 0;

    loop {
        if manager.is_none() {
            retry_ticks = retry_ticks.wrapping_add(1);
            if retry_ticks.is_multiple_of(8) {
                manager = request_smtc_manager();
            }
        }

        let current = manager
            .as_ref()
            .and_then(query_current_media)
            .unwrap_or_default();

        if let Ok(mut guard) = shared_info.lock() {
            *guard = current;
        }

        match rx.recv_timeout(Duration::from_millis(650)) {
            Ok(MediaCommand::TogglePlayPause) => {
                if let Some(ref mgr) = manager {
                    if let Ok(session) = mgr.GetCurrentSession() {
                        if let Ok(op) = session.TryTogglePlayPauseAsync() {
                            let _ = op.get();
                        }
                    }
                }
            }
            Ok(MediaCommand::NextTrack) => {
                if let Some(ref mgr) = manager {
                    if let Ok(session) = mgr.GetCurrentSession() {
                        if let Ok(op) = session.TrySkipNextAsync() {
                            let _ = op.get();
                        }
                    }
                }
            }
            Ok(MediaCommand::PrevTrack) => {
                if let Some(ref mgr) = manager {
                    if let Ok(session) = mgr.GetCurrentSession() {
                        if let Ok(op) = session.TrySkipPreviousAsync() {
                            let _ = op.get();
                        }
                    }
                }
            }
            Ok(MediaCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }

    drop(manager);
    if com_initialized {
        unsafe {
            CoUninitialize();
        }
    }
}

fn request_smtc_manager() -> Option<GlobalSystemMediaTransportControlsSessionManager> {
    GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .ok()?
        .get()
        .ok()
}

fn query_current_media(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
) -> Option<MediaInfo> {
    let session = manager.GetCurrentSession().ok()?;
    let playback = session.GetPlaybackInfo().ok()?;
    let status = playback.PlaybackStatus().ok()?;

    let is_playing = status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
    let is_paused = status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused;
    if !is_playing && !is_paused {
        return Some(MediaInfo::default());
    }

    let props = session.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
    let title = props.Title().map(|s| s.to_string()).unwrap_or_default();
    let artist = props.Artist().map(|s| s.to_string()).unwrap_or_default();
    let raw_app = session
        .SourceAppUserModelId()
        .map(|s| s.to_string())
        .unwrap_or_default();

    let source_app = prettify_source_app(&raw_app);
    let has_media = !title.trim().is_empty() || is_playing;

    Some(MediaInfo {
        has_media,
        is_playing,
        title: if title.trim().is_empty() {
            "Now Playing".to_string()
        } else {
            title.trim().to_string()
        },
        artist: artist.trim().to_string(),
        source_app,
    })
}

fn prettify_source_app(aumid: &str) -> String {
    let lower = aumid.to_ascii_lowercase();
    if lower.contains("spotify") {
        return "Spotify".to_string();
    }
    if lower.contains("chrome") {
        return "Chrome".to_string();
    }
    if lower.contains("msedge") || lower.contains("edge") {
        return "Edge".to_string();
    }
    if lower.contains("firefox") {
        return "Firefox".to_string();
    }
    if lower.contains("brave") {
        return "Brave".to_string();
    }
    if lower.contains("vlc") {
        return "VLC".to_string();
    }
    if lower.contains("music") || lower.contains("zunemusic") || lower.contains("mediaplayer") {
        return "Media Player".to_string();
    }
    if lower.contains("applemusic") || lower.contains("itunes") {
        return "Apple Music".to_string();
    }

    let base = aumid
        .rsplit(['\\', '/', '!'])
        .next()
        .unwrap_or(aumid)
        .trim_end_matches(".exe")
        .trim_end_matches(".EXE");
    if base.is_empty() {
        "Media".to_string()
    } else {
        base.to_string()
    }
}
