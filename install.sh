#!/bin/sh
# Installiert Send to PC für den aktuellen Benutzer. GNOME zeigt
# Benachrichtigungen nur für Apps mit installierter Desktop-Datei.
#
#   ./install.sh               installieren oder aktualisieren
#   ./install.sh --uninstall   samt Einstellungen, Verlauf und Schlüssel entfernen
set -eu
cd "$(dirname "$0")"

id=org.example.SendToPC
data="${XDG_DATA_HOME:-$HOME/.local/share}"
config="${XDG_CONFIG_HOME:-$HOME/.config}"
cache="${XDG_CACHE_HOME:-$HOME/.cache}"
bin="$HOME/.local/bin/sendtopc"
icons="$data/icons/hicolor"
icon="$icons/scalable/apps/$id.svg"
symbolic="$icons/symbolic/apps/$id-symbolic.svg"
desktop="$data/applications/$id.desktop"
autostart="$config/autostart/$id.desktop"
# Ordner, die erst die Installation angelegt hat.
created="$data/sendtopc/created-dirs"

bus() {
    gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \
        --method "org.freedesktop.DBus.$1" "$id" 2>/dev/null
}

is_running() {
    bus NameHasOwner | grep -q true
}

# Beendet eine laufende App und wartet, bis sie weg ist. Erst höflich über ihre
# Aktion „quit“, zur Not per Signal.
stop_app() {
    pid=$(bus GetConnectionUnixProcessID | sed 's/[^0-9]*[0-9]* *\([0-9][0-9]*\),.*/\1/') || pid=
    [ -n "$pid" ] || return 0
    gdbus call --session --dest "$id" --object-path "/$(printf '%s' "$id" | tr . /)" \
        --method org.gtk.Actions.Activate quit '[]' '{}' >/dev/null 2>&1 || true
    for try in 1 2 3 4 5 6 7 8 9 10; do
        kill -0 "$pid" 2>/dev/null || return 0
        [ "$try" != 6 ] || kill "$pid"
        sleep 0.5
    done
    echo "Send to PC lässt sich nicht beenden (Prozess $pid)." >&2
    exit 1
}

# Schreibt fehlende Ordner auf, bevor „install -D“ sie anlegt.
note_missing_dirs() {
    dir=$(dirname "$1")
    while [ ! -d "$dir" ]; do
        printf '%s\n' "$dir"
        dir=$(dirname "$dir")
    done
}

# Entfernt einen Eintrag aus einer Liste in den GNOME-Einstellungen. Im App-Raster
# steht hinter dem Namen noch die Position.
remove_from_list() {
    old=$(gsettings get "$1" "$2" 2>/dev/null) || return 0
    entry="'$(printf '%s' "$3" | sed 's/\./\\./g')'\\(: <{'position': <[0-9]*>}>\\)\\{0,1\\}"
    new=$(printf '%s' "$old" | sed "s/, $entry//; s/$entry, //; s/$entry//")
    [ "$old" = "$new" ] || gsettings set "$1" "$2" "$new"
}

has_key() {
    command -v secret-tool >/dev/null &&
        secret-tool search --all application "$id" 2>/dev/null | grep -q '^label = '
}

uninstall() {
    stop_app

    if grep -qs '^X-SendToPC-CreatedDir=true' "$autostart"; then
        rm -f "$autostart"
        rmdir "$config/autostart" 2>/dev/null || true
    fi
    rm -f "$autostart" "$bin" "$icon" "$symbolic" "$desktop"

    # GNOME merkt sich Benachrichtigungseinstellungen für jede App.
    gnome_id=$(printf '%s' "$id" | tr 'A-Z.' 'a-z-')
    remove_from_list org.gnome.desktop.notifications application-children "$gnome_id"
    if command -v dconf >/dev/null; then
        dconf reset -f "/org/gnome/desktop/notifications/application/$gnome_id/" || true
    fi

    # Schlüssel für die Texte aus dem Schlüsselbund.
    key_left=false
    if has_key; then
        # „--unlock“ fragt nach dem Passwort, falls der Schlüsselbund gesperrt ist.
        secret-tool search --unlock application "$id" >/dev/null 2>&1 || true
        secret-tool clear application "$id" 2>/dev/null || true
        ! has_key || key_left=true
    fi

    dirs=$(sort -r "$created" 2>/dev/null) || dirs=
    rm -rf "$config/sendtopc" "$data/sendtopc" "$cache/sendtopc"
    # Tiefste Ordner zuerst. „rmdir“ lässt alles stehen, was nicht leer ist.
    printf '%s\n' "$dirs" | while IFS= read -r dir; do
        [ -z "$dir" ] || rmdir "$dir" 2>/dev/null || true
    done
    [ ! -d "$icons" ] || touch "$icons"

    # Dash und App-Raster erst ändern, wenn GNOME die Deinstallation bemerkt hat.
    # Vorher würde es die App gleich wieder eintragen.
    if gsettings list-recursively org.gnome.shell 2>/dev/null | grep -qF "'$id.desktop'"; then
        echo "Warte, bis GNOME die Deinstallation bemerkt …"
        sleep 8
        remove_from_list org.gnome.shell favorite-apps "$id.desktop"
        remove_from_list org.gnome.shell app-picker-layout "$id.desktop"
    fi
    if $key_left; then
        echo "Send to PC wurde entfernt, nur der Schlüssel liegt noch im gesperrten Schlüsselbund." >&2
        echo "Entsperre ihn und führe den Befehl noch einmal aus." >&2
        exit 1
    fi
    echo "Send to PC wurde samt Einstellungen, Verlauf und Schlüssel entfernt."
}

case "${1:-}" in
    --uninstall) uninstall; exit ;;
    "") ;;
    *) echo "Aufruf: $0 [--uninstall]" >&2; exit 2 ;;
esac

cargo build --release --locked
was_running=false
if is_running; then
    was_running=true
    stop_app
fi
missing=$(for file in "$bin" "$icon" "$symbolic" "$desktop"; do note_missing_dirs "$file"; done | sort -u)
mkdir -p "$(dirname "$created")"
[ -z "$missing" ] || printf '%s\n' "$missing" >>"$created"
install -Dm755 target/release/sendtopc "$bin"
install -Dm644 "data/$id.svg" "$icon"
install -Dm644 "data/$id-symbolic.svg" "$symbolic"
install -Dm644 "data/$id.desktop" "$desktop"
sed -i "s|^Exec=.*|Exec=\"$bin\"|" "$desktop"
touch "$icons" # Damit der Desktop das neue Icon bemerkt.
if $was_running; then
    setsid -f "$bin" --background >/dev/null 2>&1 </dev/null
    echo "Fertig. „Send to PC“ wurde aktualisiert und läuft wieder im Hintergrund."
else
    echo "Fertig. „Send to PC“ steht jetzt in der App-Übersicht."
fi
