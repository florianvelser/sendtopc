<img src="data/org.example.SendToPC.svg" width="64" height="64" alt="">

# Send to PC

Empfängt Links und verschlüsselte Texte aus dem lokalen Netz. Links öffnen sich im Standardbrowser. Rust, GTK 4 und Libadwaita.

## Screenshots

| Links empfangen und bestätigen | Texte per QR-Code senden |
| --- | --- |
| <img src="assets/screenshots/links.png" width="400" alt="Fenster mit Sendeadresse, einem Link, der auf Bestätigung wartet, und dem Verlauf mit Vorschaubildern"> | <img src="assets/screenshots/texte.png" width="400" alt="Seite Texte mit QR-Code und empfangenen Texten, jeweils mit Knöpfen zum Kopieren und Löschen"> |

| Eingabe auf dem Handy | Einstellungen |
| --- | --- |
| <img src="assets/screenshots/handy.png" width="300" alt="Webseite mit Eingabefeld und dem Knopf Verschlüsselt senden"> | <img src="assets/screenshots/einstellungen.png" width="400" alt="Einstellungen für Autostart, Port, Bestätigung, Vorschau und blockierte Websites"> |

Alle gezeigten Links, Texte und Adressen sind Musterdaten.

## Installieren

```bash
sudo pacman -Syu --needed base-devel rust gtk4 libadwaita libsoup3 glib-networking libsecret gnome-keyring
./install.sh
```

Für das Tray-Icon braucht GNOME eine Erweiterung:

```bash
sudo pacman -S --needed gnome-shell-extension-appindicator
gnome-extensions enable appindicatorsupport@rgcjonas.gmail.com   # nach erneuter Anmeldung
```

Zum Entwickeln reicht `cargo run`. Benachrichtigungen
zeigt GNOME aber erst, wenn die Desktop-Datei einmal installiert wurde.

Zum Aktualisieren `./install.sh` erneut ausführen. Eine laufende App startet danach im Hintergrund neu.

## Deinstallieren

```bash
./install.sh --uninstall
```

Das beendet die App und entfernt Programm, Autostart, Einstellungen, Verläufe, Vorschaubilder,
den Schlüssel im Schlüsselbund und die Einträge, die GNOME für die App angelegt hat. Ordner verschwinden nur, wenn die Installation sie angelegt
hat und sie leer sind.

## Im Hintergrund

Beim Schließen des Fensters läuft die App weiter und zeigt ein Tray-Icon. Ein erneuter Start holt das
vorhandene Fenster nach vorn. Beenden geht über das Tray-Icon, das Hauptmenü oder Strg+Q. Der Autostart
lässt sich in den Einstellungen ein- und ausschalten.

## Links senden

Die App zeigt ihre Adresse im Fenster an, zum Beispiel `http://192.168.2.10:8765`.

- **Browser:** Die Adresse auf dem Handy öffnen und den Link einfügen.
- **API:** Die URL per `POST` an dieselbe Adresse senden, als Text, JSON oder Formularfeld `url`:

```bash
curl http://192.168.2.10:8765 --data-raw 'https://example.com/?a=1&b=2'
curl http://192.168.2.10:8765 --json '{"url": "https://example.com/?a=1&b=2"}'
```

Die Antwort ist JSON mit `status` und `message`:

| Code | `status` | Bedeutung |
| --- | --- | --- |
| 200 | `opened` | Im Browser geöffnet |
| 202 | `pending` | Wartet am PC auf Bestätigung |
| 400, 411, 413 | `invalid` | URL oder Anfrage fehlerhaft, oder länger als 64 KiB |
| 403 | `blocked`, `forbidden` | Website blockiert oder Absender nicht erlaubt |
| 422, 500 | `failed` | Website nicht gefunden oder Browser startet nicht |

Für Links gibt es kein Passwort: Jedes Gerät im lokalen Netz kann Links senden. In fremden Netzen den Empfang
ausschalten oder die Bestätigung einschalten.

## Texte senden

Unter „Texte“ den QR-Code mit dem Handy scannen, Text eingeben, senden. Am PC erscheint der Text mit einem
Button zum Kopieren.

**Verschlüsselung:** Der QR-Code enthält den öffentlichen Schlüssel des PCs im `#`-Teil der Adresse, den
Browser nicht übertragen. Die Seite verschlüsselt damit jeden Text (NaCl box: X25519, XSalsa20-Poly1305, mit
[TweetNaCl](https://github.com/dchest/tweetnacl-js)) und füllt ihn auf, um seine Länge zu verbergen. Lesen
kann ihn nur, wer den geheimen Schlüssel hat, und der liegt im Schlüsselbund. Auch der Textverlauf ist damit
verschlüsselt gespeichert. Wer den QR-Code nicht kennt, kann keine Texte senden.

**Grenze:** Mitlesen im Netz ist wirkungslos. Die Eingabeseite selbst kommt aber über HTTP. Wer den
Datenverkehr nicht nur mitlesen, sondern aktiv verändern kann, könnte eine manipulierte Seite unterschieben.
Passwörter deshalb nur in einem Netz senden, dessen Geräten du vertraust.

## Gespeicherte Daten

- Einstellungen: `~/.config/sendtopc/settings.json`
- Verlauf (die letzten 50 Links): `~/.local/share/sendtopc/history.json`
- Texte (die letzten 50, verschlüsselt): `~/.local/share/sendtopc/texts.bin`
- Schlüssel: im Schlüsselbund als „Send to PC: Schlüssel für Texte“
- Vorschaubilder: `~/.cache/sendtopc/`
- Autostart, nur wenn eingeschaltet: `~/.config/autostart/org.example.SendToPC.desktop`
