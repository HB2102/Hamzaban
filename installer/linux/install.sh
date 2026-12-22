#!/bin/sh
# Installs Hamzaban for the current user (no sudo needed).
#   ./install.sh               install or update, then start Hamzaban
#   ./install.sh --uninstall   remove it (your settings are kept)
set -eu

bin=$HOME/.local/bin
data=${XDG_DATA_HOME:-$HOME/.local/share}
config=${XDG_CONFIG_HOME:-$HOME/.config}
app=$bin/hamzaban
entry=$data/applications/hamzaban.desktop
icons=$data/icons/hicolor

# Asks a running Hamzaban to exit.
stop() {
    if [ -x "$app" ] && "$app" --quit 2>/dev/null; then
        sleep 1
    fi
}

case "${1:-}" in
--uninstall)
    stop
    rm -f "$app" "$entry" "$config/autostart/hamzaban.desktop"
    for size in 48 128 256; do
        rm -f "$icons/${size}x$size/apps/hamzaban.png"
    done
    echo "Hamzaban has been removed. Your settings and API keys are still in $config/hamzaban."
    ;;
"")
    cd "$(dirname "$0")"
    stop
    mkdir -p "$bin" "$(dirname "$entry")"
    # Replace the file instead of writing into a program that may be running.
    cp hamzaban "$app.new"
    chmod 755 "$app.new"
    mv -f "$app.new" "$app"
    for size in 48 128 256; do
        mkdir -p "$icons/${size}x$size/apps"
        cp "icons/hamzaban-$size.png" "$icons/${size}x$size/apps/hamzaban.png"
    done
    sed "s|^Exec=.*|Exec=\"$app\"|" hamzaban.desktop > "$entry"
    echo "Hamzaban is installed in $app."
    for tool in curl; do
        command -v "$tool" >/dev/null || echo "Warning: $tool is not installed; Hamzaban needs it to translate."
    done
    nohup "$app" >/dev/null 2>&1 &
    sleep 1
    if kill -0 $! 2>/dev/null; then
        echo "It is running. Select some text and press Ctrl+Alt+E."
    else
        echo "It could not start:"
        "$app" || true
    fi
    ;;
*)
    echo "Usage: $0 [--uninstall]" >&2
    exit 1
    ;;
esac
