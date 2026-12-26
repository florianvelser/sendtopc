//! Einstellungen und Verlauf, gespeichert als JSON in den XDG-Verzeichnissen.

use crate::vault::Vault;
use adw::gtk::{gdk, glib, prelude::*};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const DIR: &str = "sendtopc";

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub receive: bool,
    pub port: u16,
    pub confirm: bool,
    pub previews: bool,
    pub blocked: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            receive: true,
            port: 8765,
            confirm: false,
            previews: true,
            blocked: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct Text {
    /// Empfangszeit in Mikrosekunden, zugleich eindeutige Kennung.
    pub id: i64,
    pub text: String,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Status {
    Pending,
    Opened,
    Rejected,
    Blocked,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    /// Empfangszeit in Mikrosekunden, zugleich eindeutige Kennung.
    pub id: i64,
    pub url: String,
    pub status: Status,
    pub title: Option<String>,
    pub description: Option<String>,
    #[serde(skip)]
    pub image: Option<gdk::Texture>,
}

pub fn load_settings() -> Settings {
    load(&settings_path()).unwrap_or_default()
}

pub fn save_settings(settings: &Settings) {
    save(&settings_path(), settings);
}

pub fn load_history() -> Vec<Entry> {
    let mut history: Vec<Entry> = load(&history_path()).unwrap_or_default();
    for entry in &mut history {
        entry.image = gdk::Texture::from_filename(image_path(entry.id)).ok();
    }
    history
}

pub fn save_history(history: &[Entry]) {
    save(&history_path(), &history);
}

/// Die Texte liegen nur verschlüsselt auf der Festplatte.
pub fn load_texts(vault: &Vault) -> Vec<Text> {
    let Ok(data) = fs::read(texts_path()) else {
        return Vec::new();
    };
    vault
        .open(&data)
        .and_then(|json| serde_json::from_slice(&json).ok())
        .unwrap_or_else(|| {
            eprintln!("Die gespeicherten Texte sind nicht lesbar.");
            Vec::new()
        })
}

pub fn save_texts(vault: &Vault, texts: &[Text]) {
    let sealed = serde_json::to_vec(texts)
        .ok()
        .and_then(|json| vault.seal(&json));
    match sealed {
        Some(data) => write_private(&texts_path(), &data),
        None => eprintln!("Die Texte konnten nicht verschlüsselt werden."),
    }
}

pub fn save_image(id: i64, image: &gdk::Texture) {
    let path = image_path(id);
    let result = create_parent(&path).map(|()| image.save_to_png(&path));
    if !matches!(result, Ok(Ok(()))) {
        eprintln!(
            "Vorschaubild konnte nicht gespeichert werden: {}",
            path.display()
        );
    }
}

pub fn delete_image(id: i64) {
    let _ = fs::remove_file(image_path(id));
}

fn settings_path() -> PathBuf {
    glib::user_config_dir().join(DIR).join("settings.json")
}

fn history_path() -> PathBuf {
    glib::user_data_dir().join(DIR).join("history.json")
}

fn texts_path() -> PathBuf {
    glib::user_data_dir().join(DIR).join("texts.bin")
}

fn image_path(id: i64) -> PathBuf {
    glib::user_cache_dir().join(DIR).join(format!("{id}.png"))
}

fn create_parent(path: &Path) -> io::Result<()> {
    path.parent().map_or(Ok(()), fs::create_dir_all)
}

fn load<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text)
        .inspect_err(|error| eprintln!("{} ist nicht lesbar: {error}", path.display()))
        .ok()
}

fn save<T: Serialize>(path: &Path, value: &T) {
    match serde_json::to_vec_pretty(value) {
        Ok(data) => write_private(path, &data),
        Err(error) => eprintln!("{} nicht gespeichert: {error}", path.display()),
    }
}

/// Schreibt erst eine temporäre Datei, damit nie eine halbe Datei zurückbleibt.
/// Nur der eigene Benutzer darf sie lesen, denn URLs können Zugangsdaten enthalten.
fn write_private(path: &Path, data: &[u8]) {
    let write = || -> io::Result<()> {
        create_parent(path)?;
        let temporary = path.with_extension("tmp");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(data)?;
        fs::rename(temporary, path)
    };
    if let Err(error) = write() {
        eprintln!("{} nicht gespeichert: {error}", path.display());
    }
}
