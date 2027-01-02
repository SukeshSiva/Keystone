use crate::config::AppConfig;
use crate::core::features::Feature;
use crate::core::keep_awake::KeepAwakeMode;
use crate::core::{display, launcher, plugins};
use crate::ipc::{self, Messages};

const HELP: &str = "\
Keystone
  --tray                 Start in the tray
  --ui                   Open the full app
  --color                Open the color calibration
  --new-note             Add a sticky note
  --video [LINK]         Open the video downloads
  --launch NAME          Open one of your apps
  --list                 List monitors
  --list-presets         List display presets
  --preset NAME          Apply a display preset
  --cycle                Apply the next preset
  --toggle, --on, --off  Switch the selected monitors
  --clean-keyboard [SEC] Turn the keyboard off for a while, to clean it
  --screens-off          Turn off the screens until the mouse or a key wakes them
  --awake-on, --awake-off, --awake-toggle
  --awake-for MINUTES    Stay awake for a while
  --hyper-on, --hyper-off, --hyper-toggle
  --speakers-on, --speakers-off, --speakers-toggle
                         Combine the sound outputs ticked under Combine sound
  --plugins              List the plugins and what they can do
  --plugin ID ACTION     Run an action of a plugin that is on
  --notify TITLE TEXT    Show a notification";

#[derive(Debug, Default)]
pub struct CliArgs {
    pub tray: bool,
    pub ui: bool,
    pub color: bool,
    pub panel: bool,
    pub controls: bool,
    /// Opens one of the menus to arrange it.
    pub edit_menu: bool,
    pub screens_off: bool,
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
    pub speakers_on: bool,
    pub speakers_off: bool,
    pub speakers_toggle: bool,
    pub new_note: bool,
    pub awake_for: Option<u64>,
    pub plugins: bool,
    /// A plugin and one of its actions.
    pub plugin: Option<(String, String)>,
    /// The title and the text of a notification.
    pub notify: Option<(String, String)>,
    pub help: bool,
    pub preset: Option<String>,
    pub launch: Option<String>,
    /// One change that needs admin rights, from the Startup page.
    pub startup_change: Option<String>,
    /// Turns off what is set to "Always off" again. Started by a scheduled task.
    pub startup_check: bool,
    /// The video downloads, with a link to look at or an empty text.
    pub video: Option<String>,
    /// One video download, and getting the tools for them. Started by the controls.
    pub video_job: Option<String>,
    pub video_setup: bool,
    /// Turns the keyboard off for this many seconds.
    pub clean_keyboard: Option<u32>,
}

impl CliArgs {
    pub fn parse() -> Self {
        let mut out = Self::default();
        let mut it = std::env::args().skip(1).peekable();
        while let Some(raw) = it.next() {
            let a = raw.to_lowercase();
            match a.as_str() {
                "--tray" | "-tray" => out.tray = true,
                "--ui" | "-ui" => out.ui = true,
                "--color" => out.color = true,
                "--panel" => out.panel = true,
                "--edit-menu" => out.edit_menu = true,
                "--controls" => out.controls = true,
                "--screens-off" => out.screens_off = true,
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
                "--speakers-on" => out.speakers_on = true,
                "--speakers-off" => out.speakers_off = true,
                "--speakers-toggle" => out.speakers_toggle = true,
                "--new-note" => out.new_note = true,
                "--awake-for" => out.awake_for = it.next().and_then(|m| m.parse().ok()),
                "--help" | "-h" | "/?" => out.help = true,
                "--preset" => out.preset = it.next(),
                "--launch" => out.launch = it.next(),
                "--plugins" => out.plugins = true,
                "--plugin" => {
                    let id = it.next().unwrap_or_default();
                    out.plugin = Some((id, it.next().unwrap_or_default()));
                }
                "--notify" => {
                    let title = it.next().unwrap_or_default();
                    out.notify = Some((title, it.next().unwrap_or_default()));
                }
                "--video-job" => out.video_job = it.next(),
                "--video" => {
                    let link = it.next_if(|a| !a.starts_with("--"));
                    out.video = Some(link.unwrap_or_default());
                }
                "--video-setup" => out.video_setup = true,
                "--clean-keyboard" => {
                    let time = it.next_if(|a| !a.starts_with("--"));
                    out.clean_keyboard = Some(clean_time(time.as_deref()));
                }
                _ if a.starts_with("--clean-keyboard=") => {
                    out.clean_keyboard = Some(clean_time(a.split('=').nth(1)));
                }
                "--startup-check" => out.startup_check = true,
                "--startup-change" => out.startup_change = it.next(),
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
            || self.speakers_on
            || self.speakers_off
            || self.speakers_toggle
            || self.new_note
            || self.awake_for.is_some()
            || self.help
            || self.preset.is_some()
            || self.launch.is_some()
            || self.plugins
            || self.plugin.is_some()
            || self.notify.is_some()
    }
}

/// Always a time that ends soon enough, whatever was typed.
fn clean_time(typed: Option<&str>) -> u32 {
    let seconds = typed.and_then(|t| t.trim().parse().ok());
    seconds.unwrap_or(30).clamp(5, crate::core::key_block::MOST)
}

pub fn run_cli(args: &CliArgs, cfg: &mut AppConfig, msgs: &Messages) -> i32 {
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(u32::MAX);
    }

    if args.help {
        println!("{HELP}");
        return 0;
    }

    let needed = [
        (args.new_note, Feature::Notes),
        (args.launch.is_some(), Feature::Apps),
        (
            args.preset.is_some() || args.cycle || args.toggle || args.on || args.off,
            Feature::Presets,
        ),
        (
            args.awake_on || args.awake_toggle || args.awake_for.is_some(),
            Feature::KeepAwake,
        ),
        (args.hyper_on || args.hyper_toggle, Feature::HyperKey),
        (args.speakers_on || args.speakers_toggle, Feature::Sound),
    ];
    for (asked, feature) in needed {
        if asked && !cfg.has(feature) {
            eprintln!("{} is turned off in Keystone.", feature.name());
            return 1;
        }
    }

    if let Some((title, text)) = &args.notify {
        return match ipc::send_pair(ipc::NOTIFY, title, text) {
            true => 0,
            false => {
                eprintln!("Keystone isn't running in the tray.");
                1
            }
        };
    }

    if args.plugins {
        for p in plugins::all() {
            let state = match (&p.problem, cfg.has_plugin(&p.id)) {
                (Some(problem), _) => problem,
                (None, true) => "On",
                (None, false) => "Off",
            };
            println!("{}: {} [{state}]", p.id, p.name());
            for a in &p.about.actions {
                println!("  {}: {}", a.id, a.name);
            }
        }
        return 0;
    }

    if let Some((id, action)) = &args.plugin {
        let found = plugins::find(id).filter(|_| cfg.has_plugin(id));
        let done = found
            .ok_or_else(|| format!("There is no plugin \"{id}\" that is on"))
            .and_then(|p| p.act(action));
        return match done {
            Ok(text) => {
                println!("{text}");
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        };
    }

    if args.new_note {
        let daemon = ipc::find_daemon_window();
        if daemon.is_null() {
            eprintln!("Keystone isn't running in the tray.");
            return 1;
        }
        ipc::notify_daemon(msgs.note_new, 0, 0);
        return 0;
    }

    if args.list {
        let mons = display::get_monitors(cfg, false);
        println!("Keystone - Detected Displays:");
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
        println!("Keystone - Saved Presets:");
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

    if args.awake_on || args.awake_off || args.awake_toggle || args.awake_for.is_some() {
        cfg.keep_awake_until = 0;
        if let Some(mins) = args.awake_for {
            cfg.keep_awake_always_on = false;
            cfg.keep_awake_until = crate::config::unix_now() + mins.min(7 * 24 * 60) * 60;
        } else if args.awake_on {
            cfg.keep_awake_always_on = true;
        } else if args.awake_off {
            cfg.keep_awake_always_on = false;
        } else {
            cfg.keep_awake_always_on = !cfg.keep_awake_always_on;
        }
        let _ = cfg.save();
        ipc::notify_daemon(msgs.awake_toggle, cfg.keep_awake_always_on as usize, 0);
        let mode = KeepAwakeMode::from_config(cfg);
        println!("Keep Awake: {}", mode.status_text());
        return 0;
    }

    if args.speakers_on || args.speakers_off || args.speakers_toggle {
        cfg.speakers_together =
            args.speakers_on || (args.speakers_toggle && !cfg.speakers_together);
        let _ = cfg.save();
        ipc::notify_daemon(msgs.reload, 0, 0);
        let state = if cfg.speakers_together { "On" } else { "Off" };
        println!("Combine sound: {state}");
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
