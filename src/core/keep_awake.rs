use super::features::Feature;
use crate::config::{unix_now, AppConfig};
use windows_sys::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepAwakeMode {
    Off,
    Indefinite,
    /// Until this time, in seconds since 1970.
    Until(u64),
}

impl KeepAwakeMode {
    pub fn from_config(cfg: &AppConfig) -> Self {
        if !cfg.has(Feature::KeepAwake) {
            Self::Off
        } else if cfg.keep_awake_always_on {
            Self::Indefinite
        } else if cfg.keep_awake_until > unix_now() {
            Self::Until(cfg.keep_awake_until)
        } else {
            Self::Off
        }
    }

    pub fn status_text(self) -> String {
        match self {
            Self::Off => "Off".into(),
            Self::Indefinite => "Always on".into(),
            Self::Until(end) => {
                let mins = end.saturating_sub(unix_now()).div_ceil(60);
                if mins >= 60 {
                    format!("{}h {:02}m left", mins / 60, mins % 60)
                } else {
                    format!("{mins} min left")
                }
            }
        }
    }
}

pub struct KeepAwakeEngine {
    mode: KeepAwakeMode,
}

impl KeepAwakeEngine {
    pub fn new(cfg: &AppConfig) -> Self {
        let mut engine = Self {
            mode: KeepAwakeMode::Off,
        };
        engine.sync(cfg);
        engine
    }

    pub fn mode(&self) -> KeepAwakeMode {
        self.mode
    }

    pub fn sync(&mut self, cfg: &AppConfig) {
        self.mode = KeepAwakeMode::from_config(cfg);
        let mut flags = ES_CONTINUOUS;
        if self.mode != KeepAwakeMode::Off {
            flags |= ES_SYSTEM_REQUIRED;
            if cfg.keep_awake_keep_screen_on {
                flags |= ES_DISPLAY_REQUIRED;
            }
        }
        unsafe { SetThreadExecutionState(flags) };
    }

    pub fn expired(&self) -> bool {
        matches!(self.mode, KeepAwakeMode::Until(end) if unix_now() >= end)
    }
}

impl Drop for KeepAwakeEngine {
    fn drop(&mut self) {
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }
}
