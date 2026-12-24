use std::time::{Duration, Instant};
use windows_sys::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepAwakeMode {
    Off,
    Indefinite,
    Timed,
}

pub struct KeepAwakeEngine {
    mode: KeepAwakeMode,
    expires_at: Option<Instant>,
    keep_screen_on: bool,
}

impl KeepAwakeEngine {
    pub fn new(always_on: bool, keep_screen_on: bool) -> Self {
        let mut engine = Self {
            mode: KeepAwakeMode::Off,
            expires_at: None,
            keep_screen_on,
        };
        if always_on {
            engine.set_indefinite();
        }
        engine
    }

    pub fn mode(&self) -> KeepAwakeMode {
        self.mode
    }

    pub fn is_active(&self) -> bool {
        self.mode != KeepAwakeMode::Off
    }

    pub fn set_keep_screen_on(&mut self, keep_screen_on: bool) {
        self.keep_screen_on = keep_screen_on;
        self.apply();
    }

    pub fn set_off(&mut self) {
        self.mode = KeepAwakeMode::Off;
        self.expires_at = None;
        self.apply();
    }

    pub fn set_indefinite(&mut self) {
        self.mode = KeepAwakeMode::Indefinite;
        self.expires_at = None;
        self.apply();
    }

    pub fn set_timed(&mut self, duration: Duration) {
        self.mode = KeepAwakeMode::Timed;
        self.expires_at = Some(Instant::now() + duration);
        self.apply();
    }

    /// Returns true if a timed session just expired.
    pub fn check_expiry(&mut self) -> bool {
        if self.mode == KeepAwakeMode::Timed {
            if let Some(exp) = self.expires_at {
                if Instant::now() >= exp {
                    self.set_off();
                    return true;
                }
            }
        }
        false
    }

    pub fn status_text(&self) -> String {
        match self.mode {
            KeepAwakeMode::Off => "Awake: Off".to_string(),
            KeepAwakeMode::Indefinite => {
                if self.keep_screen_on {
                    "Always Awake".to_string()
                } else {
                    "Awake (Screen OK)".to_string()
                }
            }
            KeepAwakeMode::Timed => {
                let rem = self
                    .expires_at
                    .map(|e| e.saturating_duration_since(Instant::now()))
                    .unwrap_or_default();
                let secs = rem.as_secs();
                if secs == 0 {
                    "Awake: Off".to_string()
                } else if secs >= 3600 {
                    format!("Awake ({}h {:02}m)", secs / 3600, (secs % 3600) / 60)
                } else if secs >= 60 {
                    format!("Awake ({}m {:02}s)", secs / 60, secs % 60)
                } else {
                    format!("Awake ({secs}s)")
                }
            }
        }
    }

    fn apply(&self) {
        unsafe {
            if self.mode == KeepAwakeMode::Off {
                SetThreadExecutionState(ES_CONTINUOUS);
            } else {
                let mut flags = ES_CONTINUOUS | ES_SYSTEM_REQUIRED;
                if self.keep_screen_on {
                    flags |= ES_DISPLAY_REQUIRED;
                }
                SetThreadExecutionState(flags);
            }
        }
    }
}

impl Drop for KeepAwakeEngine {
    fn drop(&mut self) {
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
}
