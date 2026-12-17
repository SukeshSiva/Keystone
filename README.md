# MonitorToggle

Tiny standalone Windows tray app (zero external dependencies) for managing display presets, labeling monitors (e.g., marking which display is your TV), and switching multi-monitor setups with a single key or automation commands.

## Features
- **Custom Presets (`Presets` tab)**
  - Create presets like **Monitor Mode** (2 monitors ON, TV OFF) and **TV Mode** (monitors OFF, TV ON), or click **Save Current** to snapshot your active setup in one click.
  - Choose which display should be **Primary** inside each preset.
  - Assign a single **Cycle** key (e.g. `Pause`, `ScrollLock`, `F9`–`F24`) to cycle between presets marked *Include in Cycle*, and/or give each preset its own dedicated shortcut key.
  - Atomic switching: changes multiple monitors ON and OFF in one Windows CCD call, and refuses safely if a preset's target display(s) are offline (prevents blacking out your desk monitors if the TV is powered off).
- **Displays & Quick Toggle (`Displays & Quick Toggle` tab)**
  - Rename any display with a custom label (e.g. `Gaming TV`, `Main Monitor`).
  - Check one or more displays to toggle together with an independent **Quick Toggle** shortcut.
  - Remembers offline displays by their stable device path; remove old ones with **Forget Offline**.
- **Startup & Automation**
  - **Start with Windows (minimized to system tray)** via `HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Run\MonitorToggle`.
  - **Apply on launch**: automatically apply a preset (e.g. *Monitor Mode*) or disconnect checked displays on login.
  - Script / Stream Deck / AutoHotkey / Task Scheduler CLI flags:
    - `MonitorToggle.exe --preset "Monitor Mode"`
    - `MonitorToggle.exe --preset "TV Mode"`
    - `MonitorToggle.exe --cycle`
    - `MonitorToggle.exe --toggle` / `--on` / `--off`
    - `MonitorToggle.exe --list` / `--list-presets`
    - `MonitorToggle.exe --tray`

## Settings Location
`%APPDATA%\MonitorToggle\config.xml`

## Rebuild
```powershell
.\build.ps1
```
