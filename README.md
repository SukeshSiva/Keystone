# Keystone

A small Windows 11 tray app for sticky notes, a Hyper Key, keep-awake, app shortcuts, monitor presets and monitor color matching. Written in Rust with native Win32 and [egui](https://github.com/emilk/egui).

## Using it

- **Left-click the tray icon** for your sticky notes. Add one with **+**. Point at a note for icons to edit it in the panel or put it on the desktop, and right-click it to copy, recolour, archive or delete it.
- **Right-click the tray icon** for the controls: Hyper Key, Keep Awake, your apps and display presets, and **Open Keystone** for the full app.

## Features

- **Sticky notes**: frosted-glass notes in six colours. They save as you type, can stay on top, and open notes come back after a restart. Search them, undo a delete, make task lists with Ctrl+L, and change the text size with Ctrl and plus or minus. Shortcuts can add a note or hide them all. Keystone asks for a folder and keeps each note there as a `.md` file, with archived ones in `Archive`. Edits made to those files elsewhere are picked up, and deleted notes go to the Recycle Bin.
- **Hyper Key**: hold Caps Lock for any mix of Ctrl, Alt, Shift and Win. A quick tap can still be Caps Lock, Escape or nothing. It can pause in fullscreen or in chosen apps.
- **Keep Awake**: always, or for 30 minutes to 4 hours, with or without the screen.
- **Apps**: shortcuts, including Hyper + key, that open or switch to programs, folders and links.
- **Monitors**: save monitor layouts, switch between them, and apply one when Keystone starts.
- **Color**: make your monitors look alike. **Calibrate colors** on the Monitors page opens a small window that stays on top and leaves the screens in view. A guided match starts with pure white, black, gray, red, green and blue on every screen, and can check a few pictures after that. You say how close each one got, and the closest count most. It also uses what the monitors say about their colors and color depth, and the kind of screen if you pick it. Or use the sliders side by side, with more under **Advanced**: tones, red, green and blue for white and grays, and eight single colors. There are test screens, your own pictures, and a button that hides Keystone for a clear look. Each monitor has named profiles of its own. Saving one hands it over to Windows, which uses it everywhere from then on, also without Keystone. They can be exported as `.icc` files too. With more than two monitors, you choose the two to calibrate. Point at a column and that monitor shows its name on the screen.
- **Command line**: `--preset "Name"`, `--cycle`, `--toggle`, `--on`, `--off`, `--list`, `--list-presets`, `--launch "App"`, `--new-note`, `--awake-for MINUTES`, `--awake-on/off/toggle`, `--hyper-on/off/toggle`.

## Install

Download `keystone-rs.exe` from the [latest release](https://github.com/SukeshSiva/Keystone/releases/latest), put it in a folder of its own and run it. Then turn on **Start with Windows** under Settings. The file isn't signed, so Windows may ask before the first run.

## Build and run

Needs Rust with the MSVC toolchain and the Windows SDK.

```powershell
cargo build --release
.\target\release\keystone-rs.exe --tray   # tray app
.\target\release\keystone-rs.exe --ui     # full app
```

Turn on **Start with Windows** under Settings to run it at sign-in.

## How it works

The tray process runs all the time and only uses Win32, so it stays at a few MB of private memory. The panels and the full app are separate processes that exist only while they are open, and talk to the tray process with window messages.

| File | What it does |
|---|---|
| `src/tray.rs` | Tray icon, messages, shortcuts |
| `src/notes.rs` | Sticky note windows and storage |
| `src/note_files.rs` | The `.md` file of each note |
| `src/glass.rs` | Frosted glass backgrounds |
| `src/icon.rs` | Draws the icon, also used by `build.rs` |
| `src/core/` | Hyper Key, displays, launcher, keep-awake, autostart |
| `src/color/` | Color curves, profiles, test screens and the guided match |
| `src/ui/` | Tray panels, full app and theme |

Settings are in `%APPDATA%\Keystone\keystone.json` and Keystone's own copy of the notes in `%APPDATA%\Keystone\notes.json`. Color profiles are in `color.json` and in `color\<monitor>\<profile>.icc` there. A `config.xml` from the old C# version is imported on the first run.
