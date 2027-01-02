//! What Keystone can do, and which of it is wanted. Whatever is off isn't shown anywhere
//! and doesn't run. Its settings stay for when it is turned on again. What each one is called
//! and does is in its own file, in `crate::tools`.

use crate::config::AppConfig;
use crate::tools::tool;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    Notes,
    HyperKey,
    Apps,
    Presets,
    Brightness,
    Colors,
    Sound,
    KeepAwake,
    ScreensOff,
    Clean,
    Videos,
    Startup,
    PrivacyLights,
}

impl Feature {
    #[cfg(test)]
    pub const ALL: [Self; 13] = [
        Self::Notes,
        Self::HyperKey,
        Self::Apps,
        Self::Presets,
        Self::Brightness,
        Self::Colors,
        Self::Sound,
        Self::KeepAwake,
        Self::ScreensOff,
        Self::Clean,
        Self::Videos,
        Self::Startup,
        Self::PrivacyLights,
    ];

    /// Its name in the settings file.
    fn key(self) -> &'static str {
        tool(self).key
    }

    pub fn name(self) -> &'static str {
        tool(self).name
    }

    pub fn detail(self) -> &'static str {
        tool(self).detail
    }
}

impl AppConfig {
    pub fn has(&self, f: Feature) -> bool {
        match f {
            Feature::PrivacyLights => self.privacy_lights,
            _ => !self.features_off.iter().any(|k| k == f.key()),
        }
    }

    pub fn set_feature(&mut self, f: Feature, on: bool) {
        if f == Feature::PrivacyLights {
            self.privacy_lights = on;
            return;
        }
        self.features_off.retain(|k| k != f.key());
        if !on {
            self.features_off.push(f.key().to_owned());
        }
    }

    /// Whether Caps Lock is the Hyper Key right now.
    pub fn hyper_on(&self) -> bool {
        self.hyper_key_enabled && self.has(Feature::HyperKey)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::hotkeys;
    use crate::core::hyperkey::HyperSettings;
    use crate::core::keep_awake::KeepAwakeMode;

    #[test]
    fn every_feature_is_on_until_it_is_turned_off() {
        let mut cfg = AppConfig::default();
        for f in Feature::ALL {
            assert!(cfg.has(f), "{f:?}");
            cfg.set_feature(f, false);
            cfg.set_feature(f, false);
            assert!(!cfg.has(f), "{f:?}");
        }
        let text = serde_json::to_string(&cfg).unwrap();
        let mut cfg: AppConfig = serde_json::from_str(&text).unwrap();
        for f in Feature::ALL {
            assert!(!cfg.has(f), "{f:?}");
            cfg.set_feature(f, true);
            assert!(cfg.has(f), "{f:?}");
        }
        assert!(cfg.features_off.is_empty());
    }

    #[test]
    fn what_is_off_does_not_run() {
        let mut cfg = AppConfig {
            keep_awake_always_on: true,
            note_hotkey_vk: 0x4E,
            note_hotkey_modifiers: 2,
            ..AppConfig::default()
        };
        assert_eq!(KeepAwakeMode::from_config(&cfg), KeepAwakeMode::Indefinite);
        assert!(HyperSettings::from_config(&cfg).enabled);
        assert_eq!(hotkeys::bindings(&cfg).len(), 1);
        for f in [Feature::KeepAwake, Feature::HyperKey, Feature::Notes] {
            cfg.set_feature(f, false);
        }
        assert_eq!(KeepAwakeMode::from_config(&cfg), KeepAwakeMode::Off);
        assert!(!HyperSettings::from_config(&cfg).enabled);
        assert!(hotkeys::bindings(&cfg).is_empty());
        // And it comes back as it was.
        cfg.set_feature(Feature::KeepAwake, true);
        assert_eq!(KeepAwakeMode::from_config(&cfg), KeepAwakeMode::Indefinite);
    }
}
