# Changelog

Versions follow [Semantic Versioning](https://semver.org).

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
