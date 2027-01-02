<div align="center">

<img src="docs/icon.png" width="96" alt="Keystone icon">

# Keystone

**One tiny Windows 11 tray app that makes your monitors match, turns Caps Lock into a superpower, and keeps your notes, apps and screen layouts one click away.**

[![Latest release](https://img.shields.io/github/v/release/SukeshSiva/Keystone?label=release&color=4c6ef5)](https://github.com/SukeshSiva/Keystone/releases/latest)
![Windows 11](https://img.shields.io/badge/Windows-11-0078d4)
![Written in Rust](https://img.shields.io/badge/written%20in-Rust-b7410e)
![One file under 5 MB](https://img.shields.io/badge/one%20file-under%205%20MB-2f9e44)

[**Download**](https://github.com/SukeshSiva/Keystone/releases/latest) · [Features](#features) · [Color matching](#make-your-monitors-match) · [Plugins](#plugins) · [Command line](#command-line) · [Build it](#build-it-yourself)

<img src="docs/hero.png" alt="Keystone's main window, sticky notes, quick controls and the guided color match">

</div>

## Why Keystone

- **One app instead of five.** Color matching, display presets, a Hyper Key, sticky notes and keep-awake share one tray icon.
- **Barely there.** The tray app uses about 2.5 MB of private memory. The windows only run while they are open.
- **Yours.** No account, no ads, and it only goes online for what you ask it to, like a video. Notes are plain `.md` files in a folder you choose.
- **Nothing to install.** It is a single `.exe`.

## Features

| | |
|---|---|
| 🎨 **Color matching** | Make different monitors look alike with your own eyes. No measuring device needed. |
| 🖥️ **Display presets** | Save layouts such as Work, Gaming or Movie night, and switch with a click or a shortcut. |
| ⌨️ **Hyper Key** | Hold Caps Lock for Ctrl + Alt + Shift + Win, or any mix of them. Holding Shift, Ctrl, Alt or Win too gives another set of shortcuts each. |
| 🚀 **App shortcuts** | Open or switch to any program, folder or link, for example with Hyper + N. |
| 📝 **Sticky notes** | Frosted-glass notes in six colors that save as you type. |
| 🟢 **Privacy lights** | A dot under the tray icon lights up when an app uses your microphone, camera or screen. Hover or right-click to see which one. |
| 🎬 **Video downloads** | Paste a link from Instagram, YouTube, Facebook and many more, pick a video or audio format, and find it again in the history. |
| 🧽 **Keyboard cleaning** | Turns every key off for 30 seconds to 5 minutes, with a countdown, so you can wipe the keyboard. |
| 🎛️ **Your own tray menus** | Two menus like a control center, for a left and a right click. Drag the widgets, change their size, and choose what each menu shows. |
| 🧩 **Only what you need** | Every tool is in the sidebar with its own page and its own switch. What is off doesn't run and isn't loaded. Ctrl + F finds anything. |
| 🔌 **Plugins** | Add tools that others made, or [make your own](docs/plugins.md) in any language. |
| 🔊 **Combine sound** | Plays on as many outputs at once as you tick, such as both monitors and your headphones, with one volume, and a balance and delay for each. |
| ☕ **Keep Awake** | Always, or for 30 minutes to 4 hours, and you choose whether the monitors stay on or sleep, and after how long. |

## Make your monitors match

Two monitors side by side rarely show the same colors. Keystone fixes that in a few minutes.

<table>
<tr>
<td width="50%"><img src="docs/guide-start.png" alt="Choosing the monitor that looks best"></td>
<td width="50%"><img src="docs/guide.png" alt="Matching the reds, with a rating at the end"></td>
</tr>
<tr>
<td><b>1. Pick the monitor you like best.</b> Keystone reads the color range and color depth of both, and starts from there.</td>
<td><b>2. Match the other one to it.</b> White, black, gray, red, green and blue fill the screens, one at a time. A few pictures can follow.</td>
</tr>
</table>

**3. Say how close each one got.** Your closest matches count the most, and Keystone works out the settings that suit all of them.

**4. Save.** Windows uses the profile from then on, even when Keystone isn't running.

<details>
<summary><b>Prefer to do it by hand?</b></summary>
<br>

<img src="docs/calibrate.png" width="620" alt="Sliders for two monitors side by side">

- Sliders for both monitors, side by side, with undo and a reset for each one
- Contrast, whites, highlights, midtones, shadows, blacks, white and gray balance, and eight single colors
- The monitor's own brightness, contrast and color controls, if it lets Windows change them
- Test screens, your own pictures, and a button that hides Keystone for a clear look
- Named profiles for each monitor, which can be exported as `.icc` files
- More than two monitors: choose the two to compare

</details>

> [!NOTE]
> Matching by eye gets monitors close to each other. For certified color work, use a measuring device.

## Everything else

<img src="docs/tools.png" alt="All tools, each with a switch">

<table>
<tr>
<td width="50%" valign="top">
<img src="docs/monitors.png" alt="Display presets">
<h3>Display presets</h3>
Save which monitors are on and how they are arranged. Switch from the tray, with a shortcut or from a script, and apply one when Keystone starts.
</td>
<td width="50%" valign="top">
<img src="docs/hyper-key.png" alt="Hyper Key settings">
<h3>Hyper Key</h3>
Hold Caps Lock for shortcuts that no other app uses. A quick tap can still be Caps Lock, Escape or nothing. It can pause in fullscreen or in chosen games.
</td>
</tr>
</table>

<table>
<tr>
<td width="33%"><img src="docs/notes.png" alt="Sticky notes panel"></td>
<td width="33%"><img src="docs/controls.png" alt="Quick controls panel"></td>
<td valign="top">
<h3>Sticky notes</h3>
<b>Left-click</b> the tray icon. Search, color, archive and undo. Put notes on the desktop, keep them on top, and make task lists with Ctrl + L. Markdown is shown as you type, like in Obsidian: headings, bold, italic, highlights, lists, tasks, quotes, code, links and tags. The marks hide until the caret is in their line. Right-click the text to cut, copy, paste, or make headings, lists, checklists and more. Ctrl + B and Ctrl + I work too, a click ticks a task, and Ctrl + click opens a web link. Edits made to the <code>.md</code> files elsewhere are picked up. The brightness of your monitors is at the bottom, together or one by one. Keystone only talks to a monitor when you move its slider. The moon above it turns off the screens until you move the mouse or press a key, while the PC keeps running.
<h3>Quick controls</h3>
The pencil at the top of either menu lets you arrange it: drag to move, the arrows change the size, and what isn't shown can be added at the bottom. Any widget can go in either menu. <b>Right-click</b> the tray icon to see which apps use your microphone, camera or screen, and for the Hyper Key, Keep Awake, the tools, your presets and your apps.
<h3>Video downloads</h3>
Under <b>Video downloads</b> in the main window, or <b>Download video</b> in the quick controls. The first time, one click gets the two free tools it needs, <a href="https://github.com/yt-dlp/yt-dlp">yt-dlp</a> and <a href="https://ffmpeg.org">ffmpeg</a> (about 230 MB to download, 370 MB on disk). Keystone checks for a newer yt-dlp once a day, but only when you open the downloads. A link you copied is filled in already. Downloads go on when you close the window, and nothing keeps running after them. Only download what you are allowed to.
<h3>Tools</h3>
Each one has a page in the main window, and <b>All tools</b> shows them together with a switch for each. A green dot marks those that work in the background. Ctrl + Alt + Del and the power keys can't be blocked while you clean, and the keys come back by themselves when the time is up.
<h3>Combine sound</h3>
Windows plays sound on one output at a time. Tick the ones that are to play together under <b>Combine sound</b>, and switch it with the speaker next to the moon or in the quick controls. They follow the volume keys. <b>Use as main</b> picks the one Windows plays to, and <b>Play ticks</b> helps you match the delay by ear. Nothing is installed for it. When Windows plays to an output without a tick, such as your headphones, the others stay quiet. If you hear an echo, move the delay. Only the main one can play first, so to go below 0, press <b>Use as main</b> on that output.
<h3>Privacy lights</h3>
Dots under the tray icon light up while an app uses the microphone (left, green), the camera (middle, orange) or the screen (right, blue). Point at it, or right-click it, to see which app it is. The switch on its page turns this off.
</td>
</tr>
</table>

## Plugins

Keystone can be extended. A plugin is a folder with a small `plugin.json` and a program or script in any language. Keystone gives it a page in the sidebar, settings, a switch, shortcuts and buttons in the tray menus.

- **Get one:** download it, then click **Add from folder** under **Plugins**. People share theirs with the topic [`keystone-plugin`](https://github.com/topics/keystone-plugin).
- **Make one:** click **Create** under **Plugins** for a small one that works, and read [the guide](docs/plugins.md). There are [examples](examples/plugins) too.
- **Turn it off:** it ends at once, with everything it started.

> [!IMPORTANT]
> A plugin is a normal program and can do everything you can on your PC. Keystone doesn't check them, and never turns one on by itself. Only turn on those you trust.

## Get started

1. Download `keystone-rs.exe` from the [latest release](https://github.com/SukeshSiva/Keystone/releases/latest).
2. Put it in a folder of its own and run it. Its icon appears in the tray.
3. Right-click the icon, choose **Open Keystone**, and turn on **Start with Windows** under Settings.

> [!IMPORTANT]
> The file isn't signed, so Windows may warn you the first time. Only run it if you downloaded it from this page. Each release lists a SHA-256 checksum to compare.

To update, quit Keystone from the tray and replace the file. Your settings stay.

## Command line

Everything can be scripted, for example from a Stream Deck or Task Scheduler.

| Command | What it does |
|---|---|
| `--preset "Name"` | Applies a display preset |
| `--cycle` | Goes to the next preset |
| `--toggle`, `--on`, `--off` | Switches the monitors you ticked |
| `--list`, `--list-presets` | Lists monitors or presets |
| `--launch "App"` | Opens an app from your list |
| `--new-note` | Adds a sticky note |
| `--video [LINK]` | Opens the video downloads |
| `--clean-keyboard [SECONDS]` | Turns the keyboard off so you can wipe it, for 30 seconds or your own time |
| `--screens-off` | Turns off the screens until you move the mouse or press a key. The PC keeps running |
| `--awake-for MINUTES` | Stays awake for a while |
| `--awake-on`, `--awake-off`, `--awake-toggle` | Controls Keep Awake |
| `--hyper-on`, `--hyper-off`, `--hyper-toggle` | Controls the Hyper Key |
| `--speakers-on`, `--speakers-off`, `--speakers-toggle` | Plays on all the sound outputs you ticked |
| `--plugins` | Lists your plugins and what they can do |
| `--plugin ID ACTION` | Runs an action of a plugin that is on |
| `--notify "Title" "Text"` | Shows a notification |

```powershell
.\keystone-rs.exe --preset "Movie night"
```

## Build it yourself

You need Rust with the MSVC toolchain and the Windows SDK.

```powershell
git clone https://github.com/SukeshSiva/Keystone.git
cd Keystone
cargo build --release
.\target\release\keystone-rs.exe
```

`cargo test` runs the tests. The ones that change real monitors are skipped unless you ask for them.

<details>
<summary><b>How it works</b></summary>
<br>

The tray process runs all the time and only uses Win32. The panels and the main window are separate processes, made with [egui](https://github.com/emilk/egui), that exist only while they are open.

Colors are previewed live with the graphics card's color curves, and saved as an ICC profile that Windows applies to the whole screen.

| Path | What it does |
|---|---|
| `src/tray.rs` | Tray icon, messages, shortcuts |
| `src/notes.rs`, `src/note_edit.rs`, `src/note_files.rs` | Sticky notes, their text box and their `.md` files |
| `src/markdown.rs` | Reads the formatting in a note |
| `src/note_format.rs`, `src/note_menu.rs` | The right-click menu of a note and what it does |
| `src/lights.rs`, `src/core/in_use.rs` | Privacy lights, and finding out who uses the microphone, camera and screen |
| `src/tools/` | The tools, one file each: name, page, shortcuts and what it does in the tray |
| `src/core/plugins.rs` | Finding, running and ending plugins |
| `src/ui/app.rs`, `src/ui/shell.rs`, `src/ui/pages.rs` | The main window with its sidebar and search, and what every page uses |
| `src/core/features.rs`, `src/ui/widgets.rs` | What can be turned off, and the grid of widgets in the menus |
| `src/core/speakers.rs` | Combining sound outputs |
| `src/core/` | Hyper Key, displays, launcher, keep-awake, autostart |
| `src/color/` | Color math, profiles, test screens and the guided match |
| `src/ui/` | Panels, main window and theme |
| `src/glass.rs`, `src/icon.rs` | Frosted glass and the icon |

</details>

<details>
<summary><b>Where your data is</b></summary>
<br>

| What | Where |
|---|---|
| Settings | `%APPDATA%\Keystone\keystone.json` |
| Notes | The folder you chose, with a copy in `%APPDATA%\Keystone\notes.json` |
| Plugins | `%APPDATA%\Keystone\plugins`, with their settings in `%APPDATA%\Keystone\plugin-data` |
| Color profiles | `%APPDATA%\Keystone\color.json` and `%APPDATA%\Keystone\color\` |

</details>
