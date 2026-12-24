use crate::config::AppConfig;
use crate::core::{display, launcher};
use crate::ipc::{self, Messages};

#[derive(Debug, Default)]
pub struct CliArgs {
    pub tray: bool,
    pub ui: bool,
    pub panel: bool,
    pub controls: bool,
    pub list: bool,
    pub list_presets: bool,
    pub cycle: bool,
    pub toggle: bool,
    pub on: bool,
    pub off: bool,
    pub hyper_on: bool,
    pub hyper_off: bool,
    pub hyper_toggle: bool,
    pub awake_on: bool,
    pub awake_off: bool,
    pub awake_toggle: bool,
    pub preset: Option<String>,
    pub launch: Option<String>,
}

impl CliArgs {
    pub fn parse() -> Self {
        let mut out = Self::default();
        let mut it = std::env::args().skip(1);
        while let Some(raw) = it.next() {
            let a = raw.to_lowercase();
            match a.as_str() {
                "--tray" | "-tray" => out.tray = true,
                "--ui" | "-ui" => out.ui = true,
                "--panel" => out.panel = true,
                "--controls" => out.controls = true,
                "--list" => out.list = true,
                "--list-presets" => out.list_presets = true,
                "--cycle" => out.cycle = true,
                "--toggle" => out.toggle = true,
                "--on" => out.on = true,
                "--off" => out.off = true,
                "--hyper-on" => out.hyper_on = true,
                "--hyper-off" => out.hyper_off = true,
                "--hyper-toggle" => out.hyper_toggle = true,
                "--awake" | "--awake-on" => out.awake_on = true,
                "--awake-off" => out.awake_off = true,
                "--awake-toggle" => out.awake_toggle = true,
                "--preset" => out.preset = it.next(),
                "--launch" => out.launch = it.next(),
                _ if raw.to_lowercase().starts_with("--preset=") => {
                    out.preset = Some(raw["--preset=".len()..].to_string());
                }
                _ if raw.to_lowercase().starts_with("--launch=") => {
                    out.launch = Some(raw["--launch=".len()..].to_string());
                }
                _ => {}
            }
        }
        out
    }

    pub fn is_cli_command(&self) -> bool {
        self.list
            || self.list_presets
            || self.cycle
            || self.toggle
            || self.on
            || self.off
            || self.hyper_on
            || self.hyper_off
            || self.hyper_toggle
            || self.awake_on
            || self.awake_off
            || self.awake_toggle
            || self.preset.is_some()
            || self.launch.is_some()
    }
}

pub fn run_cli(args: &CliArgs, cfg: &mut AppConfig, msgs: &Messages) -> i32 {
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(u32::MAX);
    }

    if args.list {
        let mons = display::get_monitors(cfg, false);
        println!("Keystone (Rust) - Detected Displays:");
        for m in &mons {
            let mark = if cfg.is_selected(&m.stable_id) {
                "[x]"
            } else {
                "[ ]"
            };
            println!("  {mark} {}", m.summary());
            println!("      ID: {}", m.stable_id);
        }
        return 0;
    }

    if args.list_presets {
        println!("Keystone (Rust) - Saved Presets:");
        if cfg.presets.is_empty() {
            println!("  (none)");
        } else {
            for p in &cfg.presets {
                let hk = if p.hotkey_vk != 0 {
                    crate::config::format_hotkey(p.hotkey_modifiers, p.hotkey_vk)
                } else {
                    "-".to_string()
                };
                println!("  - {} [Cycle={}, Key={hk}]", p.name, p.include_in_cycle);
                println!("      {}", display::build_preset_summary(cfg, p));
            }
        }
        return 0;
    }

    if let Some(ref q) = args.preset {
        let Some(p) = cfg.find_preset(q).cloned() else {
            eprintln!("Preset not found: {q}");
            return 1;
        };
        let r = display::apply_preset(cfg, &p);
        println!("{}", r.message);
        return if r.ok { 0 } else { 1 };
    }

    if let Some(ref q) = args.launch {
        let Some(a) = cfg.find_app(q).cloned() else {
            eprintln!("App shortcut not found: {q}");
            return 1;
        };
        return match launcher::execute_shortcut(&a) {
            Ok(m) => {
                println!("{m}");
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        };
    }

    if args.cycle {
        let r = display::cycle_preset(cfg);
        println!("{}", r.message);
        return if r.ok { 0 } else { 1 };
    }

    if args.toggle || args.on || args.off {
        let ids = cfg.selected_monitor_ids.clone();
        let r = if args.toggle {
            display::toggle_monitors(cfg, &ids)
        } else {
            display::set_monitors_enabled(cfg, &ids, args.on)
        };
        println!("{}", r.message);
        return if r.ok { 0 } else { 1 };
    }

    if args.awake_on || args.awake_off || args.awake_toggle {
        if args.awake_on {
            cfg.keep_awake_always_on = true;
        } else if args.awake_off {
            cfg.keep_awake_always_on = false;
        } else {
            cfg.keep_awake_always_on = !cfg.keep_awake_always_on;
        }
        let _ = cfg.save();
        ipc::notify_daemon(msgs.awake_toggle, cfg.keep_awake_always_on as usize, 0);
        println!(
            "Keep Awake: {}",
            if cfg.keep_awake_always_on {
                "Always Awake"
            } else {
                "Off"
            }
        );
        return 0;
    }

    if args.hyper_on || args.hyper_off || args.hyper_toggle {
        if args.hyper_on {
            cfg.hyper_key_enabled = true;
        } else if args.hyper_off {
            cfg.hyper_key_enabled = false;
        } else {
            cfg.hyper_key_enabled = !cfg.hyper_key_enabled;
        }
        let _ = cfg.save();
        ipc::notify_daemon(msgs.hyper_toggle, cfg.hyper_key_enabled as usize, 0);
        println!(
            "Hyper Key: {}",
            if cfg.hyper_key_enabled {
                "Enabled"
            } else {
                "Disabled"
            }
        );
        return 0;
    }

    0
}
