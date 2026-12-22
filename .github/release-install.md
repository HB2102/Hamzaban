## Which file do I need?

| File | For |
|---|---|
| **`Hamzaban-Setup.exe`** | **Windows, most people.** Download, double-click, done. No administrator rights needed. |
| `hamzaban.exe` | Windows, portable: a single file, nothing to install. |
| **`hamzaban_amd64.deb`** | **Ubuntu, Linux Mint, Debian.** `sudo apt install ./hamzaban_amd64.deb` |
| `hamzaban-linux-x86_64.tar.gz` | Fedora, Arch, openSUSE and any other Linux: unpack and run `./install.sh` (no sudo). |
| `SHA256SUMS.txt` | Checksums, to verify the downloads. |

**Windows** (64-bit, 10 1809 or later, or 11) may show a blue *"Windows protected your PC"*
screen because the files are not code-signed: choose **More info → Run anyway**.
Then select some English or Persian text anywhere and press **Ctrl+Alt+T**.

**Linux** (64-bit, X11 or Wayland: GNOME, KDE Plasma, Cinnamon, Xfce, MATE and others): start
**Hamzaban** from the app menu, select some text and press **Ctrl+Alt+E**. On GNOME, the tray icon
needs the *AppIndicator* extension (Ubuntu has it already).

> The selected text is sent to an online translation service (Google by default) when you press
> the hotkey. Nothing else ever leaves your computer.
