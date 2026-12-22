# Keystone

![Keystone Logo](assets/keystone.png)

A tiny (**156 KB**), zero-dependency, modern dark Windows tray utility hub combining **display presets**, **quick monitor toggles**, and a **customizable CapsLock Hyper Key with game exclusions** — inspired by sleek macOS tray apps like Vorssaint.

## Features
- **Hyper Key (`CapsLock` Dual-Role Engine)**
  - **Hold `CapsLock`** (or chord with any other key) → sends your custom modifier chord (**toggle `Ctrl`, `Alt`, `Shift`, and `Win` independently!**).
  - **Quick Tap `CapsLock`** → choose **Toggle Caps Lock**, **Send Escape**, or **Do nothing (hold only)**, with adjustable tap timeout (`80–800 ms`, default `200 ms`).
  - **Game & App Exclusions** — passes `CapsLock` straight through untouched (zero synthetic `SendInput` keys, clean with anti-cheats like Riot Vanguard):
    - **Pick Process...** searchable multi-select dialog with real app icons and a **"Show all processes"** toggle to find background/launcher/borderless processes easily.
    - Inline `.exe` quick-add (`Enter` to add) and **Common Games ▾** preset menu.
  - **Auto-pause in fullscreen apps & games** (enabled by default).
  - Zero idle CPU polling (foreground checks run only when `CapsLock` is pressed) and automatic modifier release on exit/focus change.
- **Keep Awake / Caffeinate (New!)**
  - One-click **`Awake: Off` / `Always Awake`** quick-toggle pill right in the sidebar, plus a full **`Keep Awake`** card in **Settings** and **`Keep Awake`** submenu in the tray icon.
  - Modes: **Off**, **Always Awake** (persists across restarts), or timed (**30m**, **1h**, **2h**, **4h** with live countdown).
  - Option to **keep screen on too** or let the monitor sleep while the PC stays awake.
  - Native `SetThreadExecutionState` — zero registry/power-plan edits; automatically releases on exit.
- **App Launcher (`Apps` tab)**
  - Bind any global shortcut (including **`Hyper + <key>`** chords!) to open any `.exe`, folder, URL, or URI scheme (`ms-settings:`, `spotify:`, etc.).
  - **Focus if already running:** Raises & restores the existing window instead of opening duplicate instances.
  - Pick from currently open apps in one click (`Running ▾`), browse files, or add optional launch arguments.
  - Accessible right from the tray menu (**`Launch Apps`** submenu) or CLI (`Keystone.exe --launch "App"`).
- **Displays & Presets (unified `Displays` tab)**
  - Save multi-monitor layouts (e.g. *Monitor Mode*, *TV Mode*), **Save Current**, choose **Primary**, and bind a **Cycle** key or per-preset shortcuts.
  - Atomic Windows CCD switching with offline-display safety checks.
- **Displays & Quick Toggle**
  - Give monitors friendly labels (e.g. `Gaming TV`), toggle checked displays together, and forget offline monitors.
- **Modern Resizable Dark UI & Single Tray Icon**
  - Custom multi-size geometric logo (`assets/keystone.ico`), Windows 11 dark titlebar & rounded corners, DPI-aware sidebar layout, dark tray context menu, and remembered window size.
- **CLI & Automation**
  - `--tray`, `--preset "Name"`, `--cycle`, `--toggle`, `--on`, `--off`, `--list`, `--list-presets`, `--launch "App"`, `--awake`, `--awake-off`, `--awake-toggle`, `--hyper-on`, `--hyper-off`, `--hyper-toggle`

## Setup Note
If you previously used Raycast's built-in Hyper Key, turn **off** Raycast's Hyper Key toggle so both don't fight over `CapsLock` (all your `Hyper + <key>` shortcuts inside Raycast keep working identically).

## Settings & Migration
- Config: `%APPDATA%\Keystone\config.xml`
- Automatically migrates existing presets, display labels, and hotkeys from `%APPDATA%\MonitorToggle\config.xml` on first launch.

## Build
```powershell
.\build.ps1
```
*(Uses Windows' built-in `csc.exe` — zero NuGet packages or external runtimes required.)*
