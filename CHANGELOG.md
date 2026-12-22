# Changelog

Versions follow [Semantic Versioning](https://semver.org).

## [0.2.1] - 2026-12-22

- **Linux: the popup opens next to the mouse** on Wayland too, as on X11 and Windows. Before, it
  was always in the middle of the screen there. If the mouse position can't be found, it is still
  centered.

## [0.2.0] - 2026-12-22

**Linux.** Hamzaban now runs on Linux too: a `.deb` for Ubuntu, Mint and Debian, and a `.tar.gz`
with `install.sh` for any other distribution. Windows works as before.

- **X11 and Wayland.** On X11 the hotkey works everywhere. On Wayland, GNOME gets a keyboard
  shortcut set up automatically; KDE Plasma and other desktops are asked through the desktop
  portal, and anywhere else you can bind `hamzaban --show` to a key yourself.
- **Reads the selection directly** (the X11/Wayland "primary selection"): no simulated Ctrl+C, and
  your clipboard is not touched until you press Copy or Replace.
- **Same popup** as on Windows, drawn by Hamzaban itself: Persian right-to-left with joined
  letters, dark and light themes, rounded corners, Copy / Replace / Open in Google Translate.
  Replace pastes for you on X11; on Wayland it copies and you press Ctrl+V.
- **Tray menu** with pause, start with the desktop, providers and "Set API key…" (with zenity or
  kdialog).
- **Default hotkey on Linux is Ctrl+Alt+E**, because Ctrl+Alt+T opens a terminal there.
- **Light:** one static 4 MB file, about 3 MB of memory and no wakeups at all when idle. It needs
  only `curl`.
- API keys on Linux are kept in `~/.config/hamzaban/secrets.json`, readable only by you (mode
  600), but not encrypted.
- `hamzaban --show / --pause / --reload / --settings / --quit` control the running app, and
  `HAMZABAN_DEBUG=1` adds window and hotkey events to the log (never text).

## [0.1.0] - 2026-12-22

First release.

- **Select, press Ctrl+Alt+T, read.** A small popup next to the cursor shows the translation:
  English → Persian or Persian → English, picked automatically. Persian is shown right-to-left with
  properly joined letters.
- **Copy, Replace and Open in Google Translate** buttons, with keyboard shortcuts.
- **Works without an account:** Google, Microsoft (Bing) and MyMemory are tried in turn until one
  answers. The popup shows which one did.
- **Bring your own key:** DeepL, Google Cloud, Microsoft Azure, any OpenAI-compatible model, or your
  own HTTP API. Keys are encrypted with Windows DPAPI.
- **Invisible and light:** a tray icon, about 0.7 MB on disk, 0% CPU and about 2 MB of memory when
  idle, no network traffic until you press the hotkey.
- **Game friendly:** the hotkey is released while a fullscreen app is in front.
- **Clipboard safe:** whatever you had copied is restored, images included.
