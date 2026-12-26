//! Autostart nach der Anmeldung. Die Datei im Autostart-Ordner ist der einzige
//! Speicherort für den Status, daher zeigt der Schalter immer den echten Zustand.

use crate::APP_ID;
use adw::gtk::glib;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const GROUP: &str = "Desktop Entry";
/// Merkt sich, dass es den Autostart-Ordner vorher nicht gab.
const CREATED_DIR: &str = "X-SendToPC-CreatedDir";

pub fn is_enabled() -> bool {
    is_enabled_in(&directory())
}

pub fn set_enabled(enabled: bool) -> io::Result<()> {
    if enabled {
        let program = std::env::current_exe()?;
        // Diesen Zusatz meldet Linux, wenn das Programm inzwischen ersetzt wurde.
        let program = program.to_string_lossy();
        enable_in(&directory(), program.trim_end_matches(" (deleted)"))
    } else {
        disable_in(&directory())
    }
}

fn directory() -> PathBuf {
    glib::user_config_dir().join("autostart")
}

fn file_in(directory: &Path) -> PathBuf {
    directory.join(format!("{APP_ID}.desktop"))
}

fn read(directory: &Path) -> Option<glib::KeyFile> {
    let file = glib::KeyFile::new();
    file.load_from_file(file_in(directory), glib::KeyFileFlags::NONE)
        .ok()?;
    Some(file)
}

fn is_enabled_in(directory: &Path) -> bool {
    // Andere Programme schalten Einträge über diese beiden Schlüssel ab.
    read(directory).is_some_and(|file| {
        !file.boolean(GROUP, "Hidden").unwrap_or(false)
            && file
                .boolean(GROUP, "X-GNOME-Autostart-enabled")
                .unwrap_or(true)
    })
}

fn created_directory(directory: &Path) -> bool {
    read(directory).is_some_and(|file| file.boolean(GROUP, CREATED_DIR).unwrap_or(false))
}

fn enable_in(directory: &Path, program: &str) -> io::Result<()> {
    let created = !directory.exists() || created_directory(directory);
    fs::create_dir_all(directory)?;
    let mut entry = format!(
        "[{GROUP}]\nType=Application\nName=Send to PC\nIcon={APP_ID}\nExec={} --background\n",
        quote(program)
    );
    if created {
        entry += &format!("{CREATED_DIR}=true\n");
    }
    fs::write(file_in(directory), entry)
}

fn disable_in(directory: &Path) -> io::Result<()> {
    let created = created_directory(directory);
    match fs::remove_file(file_in(directory)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    if created {
        // Schlägt fehl, wenn inzwischen andere Einträge darin liegen. Dann bleibt er.
        let _ = fs::remove_dir(directory);
    }
    Ok(())
}

/// Maskiert einen Pfad nach der Desktop-Entry-Spezifikation.
fn quote(path: &str) -> String {
    let mut quoted = String::from("\"");
    for character in path.chars() {
        match character {
            // Doppelt maskiert: einmal für den Text, einmal für die Anführungszeichen.
            '\\' => quoted.push_str("\\\\\\\\"),
            '"' | '`' | '$' => {
                quoted.push_str("\\\\");
                quoted.push(character);
            }
            '%' => quoted.push_str("%%"),
            _ => quoted.push(character),
        }
    }
    quoted + "\""
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("sendtopc-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn leaves_nothing_behind() {
        let base = temporary("missing");
        let directory = base.join("autostart");
        assert!(!is_enabled_in(&directory));
        enable_in(&directory, "/usr/bin/x").unwrap();
        enable_in(&directory, "/usr/bin/x").unwrap();
        assert!(is_enabled_in(&directory));
        disable_in(&directory).unwrap();
        assert!(!directory.exists());
        disable_in(&directory).unwrap();
        fs::remove_dir(base).unwrap();
    }

    #[test]
    fn keeps_what_was_there_before() {
        let directory = temporary("existing");
        enable_in(&directory, "/usr/bin/x").unwrap();
        disable_in(&directory).unwrap();
        assert!(directory.exists());

        fs::remove_dir(&directory).unwrap();
        enable_in(&directory, "/usr/bin/x").unwrap();
        fs::write(directory.join("other.desktop"), "").unwrap();
        disable_in(&directory).unwrap();
        assert!(directory.join("other.desktop").exists());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn respects_entries_disabled_elsewhere() {
        let directory = temporary("disabled");
        for key in ["Hidden=true", "X-GNOME-Autostart-enabled=false"] {
            enable_in(&directory, "/usr/bin/x").unwrap();
            let text = fs::read_to_string(file_in(&directory)).unwrap();
            fs::write(file_in(&directory), text + key).unwrap();
            assert!(!is_enabled_in(&directory), "{key}");
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn quotes_paths() {
        assert_eq!(quote("/a b/100%"), "\"/a b/100%%\"");
        assert_eq!(quote("/$x"), "\"/\\\\$x\"");
    }
}
