# Make a plugin for Keystone

A plugin is a folder with two things in it:

- `plugin.json`, which says what the plugin is and what it can do
- a program or a script, in any language, that does it

Keystone draws the page, the settings, the switch and the shortcuts from `plugin.json`. Your
program only has to do the work.

## The quickest start

1. Open Keystone and go to **Plugins**, at the bottom of the sidebar.
2. Click **Create** next to "Make your own". Keystone makes a small plugin that works, and
   opens its folder.
3. Turn it on, and click **Run**.
4. Change the files. Keystone reads them again when you go back to its window.

Plugins live in `%APPDATA%\Keystone\plugins`, one folder each. The name of the folder is the
id of the plugin. It can only have `a-z`, `0-9` and `-` in it.

## plugin.json

```json
{
  "api": 1,
  "name": "My plugin",
  "description": "Says hello",
  "author": "You",
  "version": "1.0.0",
  "website": "https://github.com/you/my-plugin",
  "icon": "E76E",
  "keywords": ["greeting"],
  "run": ["main.ps1"],
  "background": false,
  "actions": [
    { "id": "hello", "name": "Say hello", "description": "Shows a line of text" }
  ],
  "settings": [
    { "key": "who", "name": "Who to greet", "type": "text", "default": "world" }
  ]
}
```

| Name | Needed | What it is |
| --- | --- | --- |
| `api` | yes | Always `1`. It only changes when old plugins would stop working |
| `name` | yes | Shown in the sidebar and at the top of its page |
| `run` | yes | What to start, and what to start it with. See below |
| `description` | | One line under the name |
| `author`, `version` | | Shown on its page |
| `website` | | Has to start with `https://` |
| `icon` | | The code of a character in [Segoe Fluent Icons](https://learn.microsoft.com/windows/apps/design/style/segoe-fluent-icons-font) |
| `keywords` | | More words that the search in the sidebar finds it by |
| `background` | | `true` if it should also run all the time while it is on |
| `actions` | | What it does when asked. Each needs an `id` (`a-z`, `0-9`, `-`) and a `name` |
| `settings` | | What people can change. See below |

If something is wrong, Keystone says what it is on the **Plugins** page.

### run

The first item is a file in your folder, or the name of a program that is installed, such as
`python` or `node`. The rest is handed to it as it is.

```json
"run": ["main.ps1"]
"run": ["my-tool.exe", "--quiet"]
"run": ["python", "main.py"]
```

Files that end in `.ps1` are started with Windows PowerShell 5.1, which is on every PC. If your
plugin needs something else that has to be installed first, say so in its description.

### settings

| `type` | What is shown | Also |
| --- | --- | --- |
| `toggle` | A switch | |
| `text` | A text field | |
| `number` | A slider, or a number field without limits | `min`, `max` |
| `choice` | A list | `options`, a list of texts |

Each one needs a `key` and a `name`. `description` and `default` are optional.

## What your program gets

It is started in its own folder, without a window. The id of the action is the last argument,
so `["main.ps1"]` with the action `hello` runs `main.ps1 hello`. These environment variables
are set too:

| Variable | What is in it |
| --- | --- |
| `KEYSTONE_ACTION` | The id of the action, or `background` |
| `KEYSTONE_SETTINGS` | The path of a JSON file with all settings, such as `{"who": "world"}` |
| `KEYSTONE_DATA` | A folder for your own files. It stays when the plugin is updated |
| `KEYSTONE_EXE` | The path of Keystone, for everything in "Use Keystone itself" |
| `KEYSTONE_API` | `1` |

Every setting is always in the file, and always has a value that fits.

## Actions

An action can be started from the page of the plugin, with a shortcut that people set there,
from the tray menus with the **Plugins** widget, and from a command line.

- The **last line** it writes is shown to the user.
- End with exit code `0` if it worked. With any other, that line is shown as what went wrong.
- It is stopped after 5 minutes.
- What it opens stays open when it ends.

```powershell
param([string]$Action)
$settings = Get-Content $env:KEYSTONE_SETTINGS -Raw | ConvertFrom-Json

if ($Action -eq 'hello') {
    "Hello, $($settings.who)!"
}
```

The same in Python, with `"run": ["python", "main.py"]`:

```python
import json, os, sys

settings = json.load(open(os.environ["KEYSTONE_SETTINGS"], encoding="utf-8"))

if sys.argv[-1] == "hello":
    print(f"Hello, {settings['who']}!")
```

## Running all the time

With `"background": true`, Keystone also starts your program with `background` as the action
when the plugin is turned on and when Keystone starts.

- **When it is turned off, Keystone ends it at once**, with everything it started. The same
  happens when Keystone quits. Write down what you want to keep as you go.
- It is started again when a setting or `plugin.json` changes, so it only has to read the
  settings once.
- If it fails, it is started again, up to three times in all. If it ends with exit code `0`, it
  is taken to be done.
- What it writes goes to `log.txt` in its data folder.
- Sleep while there is nothing to do. People turn off what makes their PC slow.

Write one line to `status.txt` in the data folder to show it at the top of the plugin's page,
such as "Next break at 14:30".

## Use Keystone itself

Everything in `Keystone-rs.exe --help` is there for plugins too:

```powershell
& $env:KEYSTONE_EXE --notify 'Done' 'Your files are sorted.'
& $env:KEYSTONE_EXE --preset 'Movie night'
& $env:KEYSTONE_EXE --awake-for 60
```

## Try it from a command line

```powershell
Keystone-rs.exe --plugins
Keystone-rs.exe --plugin my-plugin hello
```

The plugin has to be on.

## Share it

1. Put the folder in a GitHub repository of its own, with `plugin.json` at the top. Name the
   repository like the id you want.
2. Add the topic [`keystone-plugin`](https://github.com/topics/keystone-plugin) to it.
   **Find plugins on GitHub** in Keystone opens that list.
3. Tell people what it does and what it needs in the README.

To install one, download it, unpack it, and click **Add from folder** under **Plugins**.

## What to know about safety

A plugin is a normal program. It isn't kept away from anything: it can do all that the user
can. So:

- Keystone never turns on a plugin by itself. Before you turn one on, its page shows what it
  starts and who says they made it.
- Keystone doesn't check plugins, and a topic on GitHub doesn't mean that anyone did. Look at
  the files before you turn one on.
- If you make one, ask for nothing you don't need, and say so if it sends anything anywhere.

## Examples

- [my-plugin](../examples/plugins/my-plugin): what **Create** starts you off with
- [clean-link](../examples/plugins/clean-link): an action that takes the tracking parts out of
  a copied link
- [break-reminder](../examples/plugins/break-reminder): one that runs in the background

## Add a tool to Keystone itself

The tools that come with Keystone are built in a similar way: each is one file in
[`src/tools`](../src/tools), with its name, icon, page, shortcuts and what it does in the tray.
To add one, in Rust:

1. Copy a small one, such as `src/tools/screens_off.rs`, and change its `TOOL`.
2. Give it a name in `Feature` in `src/core/features.rs`, in the list and in `ALL`.
3. Add its file and its `TOOL` to `src/tools/mod.rs`.

It is then in the sidebar, the search and **All tools**, and can be turned off. Its page is
made when it is opened and gone when it is left. While the tool is off, its page and shortcuts
aren't there at all, and its `tray` function is told to end what it runs.
