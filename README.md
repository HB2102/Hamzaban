<div align="center">

<img src="assets/hamzaban.png" width="96" alt="Hamzaban icon">

# Hamzaban

**Select any text, press one hotkey, read the translation.**<br>
English ⇄ Persian, for Windows and Linux

[![Latest release](https://img.shields.io/github/v/release/HB2102/Hamzaban?color=2563eb)](https://github.com/HB2102/Hamzaban/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/HB2102/Hamzaban/total?color=2563eb)](https://github.com/HB2102/Hamzaban/releases)
![Windows 10 and 11](https://img.shields.io/badge/Windows-10%20%7C%2011-2563eb)
![Linux X11 and Wayland](https://img.shields.io/badge/Linux-X11%20%7C%20Wayland-2563eb)
[![MIT license](https://img.shields.io/badge/license-MIT-2563eb)](LICENSE)

### ⬇ Windows: [Installer](https://github.com/HB2102/Hamzaban/releases/latest/download/Hamzaban-Setup.exe) · [Portable exe](https://github.com/HB2102/Hamzaban/releases/latest/download/hamzaban.exe) &nbsp;·&nbsp; Linux: [.deb](https://github.com/HB2102/Hamzaban/releases/latest/download/hamzaban_amd64.deb) · [.tar.gz](https://github.com/HB2102/Hamzaban/releases/latest/download/hamzaban-linux-x86_64.tar.gz)

[Install](#install) · [Usage](#usage) · [Translation services](#translation-services) · [Settings](#settings) · [FAQ](#faq) · [Build](#build-from-source) · [**راهنمای فارسی**](README.fa.md)

<img src="docs/demo.svg" width="720" alt="The sentence “The weather is lovely today.” is selected, Ctrl+Alt+T is pressed, and a popup shows its Persian translation">

</div>

Reading something in English and stuck on a sentence? Writing to someone and want to check your
Persian in English? Select the text anywhere (a browser, a PDF, Telegram, Word, a game launcher) and
press **Ctrl+Alt+T** (**Ctrl+Alt+E** on Linux). A small popup next to the mouse shows the
translation. Press **Esc** and you're back where you were.

## Features

- **One hotkey, both directions.** Hamzaban sees whether the text is English or Persian and
  translates it the other way.
- **Reads properly.** Persian is shown right-to-left with joined letters, in your desktop's theme
  (light or dark).
- **Copy or replace.** Copy the translation, or put it in place of the selected text.
- **Works out of the box.** No account, no key: free services are tried in turn until one answers.
- **Or bring your own key.** DeepL, Google Cloud, Microsoft Azure, any OpenAI-compatible model,
  or your own HTTP API.
- **Invisible.** Just a tray icon. No windows, no notifications, no administrator rights.
- **Light.** One small program (0.7 MB on Windows, 4 MB on Linux) that uses 0% CPU, 2–3 MB of
  memory and no network when idle.
- **Game friendly.** The hotkey is released while a fullscreen app is in front.
- **Clipboard safe.** Whatever you had copied is restored, images included. On Linux the clipboard
  isn't even used to read the selection.
- **Windows and Linux.** Linux on X11 and on Wayland: GNOME, KDE Plasma, Cinnamon, Xfce, MATE and
  others.

## Install

### Windows

| Download | How to install |
|---|---|
| [**Hamzaban-Setup.exe**](https://github.com/HB2102/Hamzaban/releases/latest/download/Hamzaban-Setup.exe) | Open it and follow the steps |
| [hamzaban.exe](https://github.com/HB2102/Hamzaban/releases/latest/download/hamzaban.exe) (portable) | Nothing to install, just run it |

Requires 64-bit Windows 10 (1809 or later) or Windows 11. Older versions are on the
[releases page](https://github.com/HB2102/Hamzaban/releases).

1. Download [**Hamzaban-Setup.exe**](https://github.com/HB2102/Hamzaban/releases/latest/download/Hamzaban-Setup.exe).
2. Open it and follow the steps. Keep *Start Hamzaban with Windows* ticked if you want it always on.
3. Look for the Hamzaban icon next to the clock. It may be behind the **^** arrow.

> [!NOTE]
> Windows may show a blue *"Windows protected your PC"* screen, because Hamzaban is not
> code-signed. Choose **More info → Run anyway**. You can check the download against
> `SHA256SUMS.txt` on the [release page](https://github.com/HB2102/Hamzaban/releases/latest),
> or [build it yourself](#build-from-source).

<details>
<summary><b>Install from PowerShell</b></summary>

```powershell
Invoke-WebRequest https://github.com/HB2102/Hamzaban/releases/latest/download/Hamzaban-Setup.exe -OutFile "$env:TEMP\Hamzaban-Setup.exe"
& "$env:TEMP\Hamzaban-Setup.exe"
```

Add `/VERYSILENT` to the second line to install without any questions.

</details>

<details>
<summary><b>Portable version</b></summary>

Download [**hamzaban.exe**](https://github.com/HB2102/Hamzaban/releases/latest/download/hamzaban.exe),
put it in a permanent folder and run it. On its first run it turns on *Start with Windows*;
you can switch that off in the tray menu. To remove it, untick *Start with Windows*, choose *Exit*,
then delete `hamzaban.exe` and the folder `%APPDATA%\Hamzaban`.

</details>

- **Update:** run the new installer. It closes Hamzaban, replaces it and keeps your settings and keys.
- **Uninstall:** *Windows Settings → Apps → Hamzaban → Uninstall*.

### Linux

| Download | For |
|---|---|
| [**hamzaban_amd64.deb**](https://github.com/HB2102/Hamzaban/releases/latest/download/hamzaban_amd64.deb) | Ubuntu, Linux Mint, Debian, Pop!_OS, … |
| [hamzaban-linux-x86_64.tar.gz](https://github.com/HB2102/Hamzaban/releases/latest/download/hamzaban-linux-x86_64.tar.gz) | Fedora, Arch, openSUSE and any other 64-bit Linux |

```sh
# Ubuntu, Mint, Debian
sudo apt install ./hamzaban_amd64.deb

# Any other: installs into ~/.local, no sudo
tar -xzf hamzaban-linux-x86_64.tar.gz
./hamzaban/install.sh
```

Then start **Hamzaban** from the app menu (the `.tar.gz` installer starts it for you). On its first
run it turns on *Start with the desktop*. It needs `curl`; `notify-send`, `xdg-open` and `zenity`
or `kdialog` are used when present.

| Desktop | The hotkey |
|---|---|
| Any desktop on **X11** | Works by itself |
| **GNOME** on Wayland (Ubuntu's default) | Hamzaban adds it to *Settings → Keyboard → Custom Shortcuts* |
| **KDE Plasma** on Wayland, Hyprland, … | The desktop asks you once to allow it (through the desktop portal) |
| Sway and other Wayland desktops | Bind a key to the command `hamzaban --show` in its settings |

> [!NOTE]
> On GNOME the tray icon needs the [AppIndicator](https://extensions.gnome.org/extension/615/appindicator-support/)
> extension, which Ubuntu has already. Without a tray, use `hamzaban --settings`, `--pause` and
> `--quit`.

- **Update:** install the new version the same way; settings and keys are kept.
- **Uninstall:** `sudo apt remove hamzaban`, or `~/.local/bin/hamzaban --quit` and then
  `./hamzaban/install.sh --uninstall`. Settings stay in `~/.config/hamzaban`.

## Usage

Select some text and press **Ctrl+Alt+T** (Linux: **Ctrl+Alt+E**). In the popup:

| Key or button | What it does |
|---|---|
| **Esc**, a click outside, or the hotkey again | Close; you're back in your app |
| **Ctrl+C** or the copy button | Copy the translation |
| **Enter** or the replace button | Replace the selected text with the translation (on Wayland: copy it, then you press Ctrl+V) |
| The open button | Open the text in Google Translate in your browser |
| Arrow keys, **PgUp** / **PgDn**, mouse wheel | Scroll a long translation |

Rest the mouse on a button to see what it does. The header shows the direction and which
service answered, for example `EN → FA · Google`.

Right-click the tray icon for the menu:

| Item | What it does |
|---|---|
| **Pause / Resume** | Releases the hotkey until you resume |
| **Start with Windows** / **Start with the desktop** | Turns automatic start on or off |
| **Translation providers** | Turn each service on or off |
| **Set API key…** | Add a key for DeepL, Google Cloud, Microsoft and others |
| **Open settings** / **Reload settings** | Edit `config.toml` / apply your changes |
| **Open log folder** | Errors and events only, never your text |
| **About** / **Exit** | Version and project page / quit |

## Translation services

Hamzaban tries the services in order until one answers. A service that fails is skipped for the
next one; one that refuses (too many requests, wrong key) rests for 10 minutes.

| Service | Key | Notes |
|---|---|---|
| `google_free` | – | Google Translate, the endpoint browsers and many tools use. **Unofficial.** |
| `bing_free` | – | Microsoft Translator, as used by Edge and Bing. **Unofficial.** |
| `mymemory` | – | Official free API. Lower quality and a daily limit, so it's last. |
| `deepl` | yes | DeepL Free (keys ending in `:fx`) or Pro |
| `google_cloud` | yes | Google Cloud Translation |
| `microsoft` | yes | Azure AI Translator |
| `llm` | optional | Any OpenAI-compatible API: OpenAI, OpenRouter, Ollama, LM Studio, … |
| `custom` | optional | Any HTTP API you describe in the settings |

> [!WARNING]
> `google_free` and `bing_free` are not official APIs. They come with no guarantees and may stop
> working or block you at any time; that's why there's a chain. If you translate a lot, add a
> service with your own key and put it first.

The quickest way to add a key: tray menu → **Set API key…**, pick the service, paste the key.
A service you add this way is put first in the chain. On Windows the key is encrypted with your
Windows account (DPAPI). On Linux it is stored in `~/.config/hamzaban/secrets.json`, which only
your user can read (like `~/.ssh` keys) but which is **not encrypted**: any program running as you
could read it.

> [!IMPORTANT]
> **Your selected text is sent to the translation service**, Google by default, when you press the
> hotkey. Only then, and only that text. Don't translate anything you wouldn't paste into Google
> Translate. Hamzaban sends nothing else: no telemetry, no update checks.

## Settings

Choose *Open settings* in the tray menu, edit, save, then choose *Reload settings*.
The file is `%APPDATA%\Hamzaban\config.toml` on Windows and `~/.config/hamzaban/config.toml` on
Linux.

| Setting | Default | Meaning |
|---|---|---|
| `hotkey` | `"Ctrl+Alt+T"` (Linux: `"Ctrl+Alt+E"`) | `Ctrl`, `Alt`, `Shift`, `Win` plus a key: `A`–`Z`, `0`–`9`, `F1`–`F24`, `Space`, … |
| `chain` | `["google_free", "bing_free", "mymemory"]` | Services to try, in order |
| `disabled_providers` | `[]` | Services switched off in the tray menu |
| `cooldown_minutes` | `10` | How long a refusing service rests |
| `max_chars` | `5000` | Longer selections are cut (the popup says so) |
| `show_original` | `false` | Also show the selected text in the popup |
| `show_empty_hint` | `true` | A tiny *Nothing selected* hint |
| `auto_close_seconds` | `0` | Close the popup by itself after this many seconds (`0`: never) |
| `font`, `font_size` | `"Segoe UI"` (Linux: `"sans-serif"`), `15` | Popup text |
| `theme` | `"system"` | `"system"`, `"light"` or `"dark"` |
| `disable_in_fullscreen` | `true` | Release the hotkey while a fullscreen app is in front |
| `excluded_apps` | `[]` | Programs that always keep the hotkey, e.g. `["cs2.exe"]` (Linux: the window class, e.g. `["steam"]`) |

A mistake in this file never stops Hamzaban: it uses the defaults and writes the error to the log.

<details>
<summary><b>Adding services by hand</b></summary>

Service tables go at the **end** of the file (a TOML rule), and their `id` goes into `chain`,
e.g. `chain = ["deepl", "google_free", "bing_free", "mymemory"]`.

```toml
[mymemory]
email = "you@example.com"        # optional, raises MyMemory's free daily limit

[[providers]]
id = "deepl"
type = "deepl"
api_key = "paste-your-key-here"  # moved to the key store and replaced by "<stored>" on the next start

[[providers]]
id = "gpt"
type = "llm"
base_url = "https://api.openai.com/v1"
model = "gpt-4o-mini"
api_key_env = "OPENAI_API_KEY"   # or read the key from an environment variable

[[providers]]
id = "my_api"
type = "custom"
method = "POST"
url = "https://example.com/translate?to={target}"
headers = { "Authorization" = "Bearer {key}", "Content-Type" = "application/json" }
body = '{"text": {text_json}, "source": "{source}", "target": "{target}"}'
result_path = "data.translation" # dot path, array indexes allowed: "translations.0.text"
lang_map = { fa = "pes" }        # optional: other language codes
```

In a `custom` service, `{text}` is the text (URL-encoded inside the URL), `{text_json}` the text as
a quoted JSON string, `{source}` and `{target}` the language codes and `{key}` your key.

</details>

## FAQ

<details>
<summary><b>Nothing happens when I press the hotkey</b></summary>

- Is the tray icon there, and not dimmed (paused)?
- Does another program use the same hotkey? Hamzaban shows one notification when that happens.
  Choose another `hotkey` in the settings.
- Is the window running as administrator? Windows does not let normal programs read a selection
  there, and the popup says so. Hamzaban never asks for administrator rights.
- Is a fullscreen app in front? See `disable_in_fullscreen`.
- Still stuck? *Open log folder* shows what happened. You can also
  [open an issue](https://github.com/HB2102/Hamzaban/issues).

</details>

<details>
<summary><b>Linux: nothing happens when I press the hotkey</b></summary>

- Run `hamzaban --show` in a terminal while some text is selected. If the popup appears, only the
  hotkey is missing: on Wayland, check the table in [Install → Linux](#linux), or bind a key to
  `hamzaban --show` yourself.
- On X11, another program may use the same key; Hamzaban shows a notification. Choose another
  `hotkey`.
- Start it with `HAMZABAN_DEBUG=1 hamzaban` and look at `~/.local/state/hamzaban/hamzaban.log`:
  it then also lists window and hotkey events (never the text).

</details>

<details>
<summary><b>Is it a keylogger?</b></summary>

No. Hamzaban installs no keyboard hook and does not record what you type. The system wakes it only
when you press its hotkey; it then reads the selection (on Windows by copying it and putting your
clipboard back). Your text and the translations are never written to the log.

</details>

<details>
<summary><b>The translation says "No internet connection" or "All translation services failed"</b></summary>

Every service in the chain failed. The log lists why for each one. The free services sometimes
block a network for a while; adding a service with your own key is the reliable fix.

</details>

<details>
<summary><b>Do I have to close it before playing a game?</b></summary>

No. The hotkey is released while a fullscreen app is in front and comes back afterwards. For games
in a window, add the program to `excluded_apps`.

</details>

<details>
<summary><b>Why is the selected text in my clipboard history?</b></summary>

On Windows, Hamzaban reads the selection by pressing Ctrl+C for you, so the app you are in may add
the selected text to the history (Win+V). On Linux this doesn't happen. Hamzaban's own clipboard use (restoring your clipboard, Replace) is
kept out of the history.

</details>

## Roadmap

- [ ] More language pairs. Detection and the services are already table-driven, but English and
      Persian are currently fixed.
- [ ] Translating the word under the mouse without selecting it.
- [ ] Dictionary details for single words.

Ideas and bug reports are welcome in the [issues](https://github.com/HB2102/Hamzaban/issues).
Changes in each version are listed in the [changelog](CHANGELOG.md).

## Build from source

Hamzaban is written in [Rust](https://rustup.rs). It depends on `serde`, `serde_json` and `toml`,
plus `windows` on Windows, and `x11rb`, `ksni`, `zbus`, `cosmic-text` and `tiny-skia` on Linux.

Install Rust and the
[Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)
(*Desktop development with C++*), then:

```powershell
git clone https://github.com/HB2102/Hamzaban.git
cd Hamzaban
cargo test
cargo build --release     # target\release\hamzaban.exe
```

To build the installer as well, install [Inno Setup 6](https://jrsoftware.org/isinfo.php) and run:

```powershell
powershell -ExecutionPolicy Bypass -File tools\package.ps1     # everything goes to dist\
```

For testing without the popup, `hamzaban.exe --translate "Hello world" --provider google_free`
prints the translation and which service answered.

<details>
<summary><b>Building for Linux</b></summary>

The Linux build is a static binary (musl), linked with Rust's own `rust-lld`, so it needs no C
compiler and can be built on Linux or Windows:

```sh
rustup target add x86_64-unknown-linux-musl
cargo test --target x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl   # target/x86_64-unknown-linux-musl/release/hamzaban
sh tools/package.sh                                        # .deb and .tar.gz in dist/ (needs dpkg-deb)
```

</details>

<details>
<summary><b>Building without Visual Studio (GNU toolchain)</b></summary>

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu
rustup default stable-x86_64-pc-windows-gnu
cargo build --release
```

If the program then crashes at start with `STATUS_ACCESS_VIOLATION`, the `dlltool` that Rust found
writes broken import tables. Point it at a working one, for example the one from
[MSYS2](https://www.msys2.org) (`pacman -S binutils`):

```powershell
$env:RUSTFLAGS = "-Cdlltool=C:/msys64/usr/bin/dlltool.exe"
```

</details>

<details>
<summary><b>How it works</b></summary>

1. Windows reports the hotkey (`RegisterHotKey`). Until then the process sleeps.
2. Hamzaban saves the clipboard, waits for you to release the keys and sends Ctrl+C.
3. It reads the copied text and restores your clipboard right away.
4. It counts Persian and Latin letters to pick the direction, and opens the popup with a loading
   indicator.
5. A worker thread asks the services in order (WinHTTP); the popup is drawn with Direct2D and
   DirectWrite.
6. When the popup closes, its resources are released and memory goes back down.

On Linux, the hotkey is a key grab on X11, a GNOME custom shortcut or the desktop portal's global
shortcut on Wayland. The selection is read from the *primary selection* (what is selected right
now), so nothing is copied. Translation requests go through `curl`. The popup is an X11 window
(XWayland on Wayland), its text shaped with cosmic-text and drawn with tiny-skia.

| File | Contents |
|---|---|
| `src/app.rs` | Message loop and the steps above |
| `src/selection.rs`, `src/clipboard.rs`, `src/input.rs` | Copy, replace and clipboard restore |
| `src/detect.rs` | Language detection |
| `src/translate/` | The services, the fallback chain and the cache |
| `src/popup.rs` | The popup window |
| `src/config.rs`, `src/secrets.rs` | Settings, encrypted keys |
| `src/tray.rs`, `src/dialog.rs`, `src/gamemode.rs`, `src/autostart.rs` | Tray, key dialog, fullscreen detection, autostart |
| `build.rs` | Embeds icons, manifest and version info (no resource compiler needed) |
| `src/linux/` | The Linux app: X11 loop, hotkey, selection, popup, tray, portal, desktop integration |
| `src/http/` | HTTP: WinHTTP on Windows, `curl` on Linux |
| `installer/`, `tools/` | Inno Setup script, Linux desktop entry and `install.sh`, packaging, icon generator |

</details>

<details>
<summary><b>Publishing a new version</b></summary>

1. Change `version` in `Cargo.toml` and run `cargo build`, which updates `Cargo.lock`.
2. Add a section for the version to `CHANGELOG.md`.
3. Commit, then push a matching tag:

   ```powershell
   git tag v0.2.0
   git push origin main v0.2.0
   ```

GitHub Actions tests and builds everything (Windows and Linux), and publishes the release.

</details>

## License

[MIT](LICENSE)
