//! Zustand der Anwendung: nimmt Links entgegen, prüft und öffnet sie.

use crate::{
    link, preview,
    server::{self, Reply},
    store::{self, Entry, Settings, Status, Text},
    vault::Vault,
};
use adw::{gtk, prelude::*};
use gtk::{gdk, gio, glib};
use std::{
    cell::{Cell, Ref, RefCell},
    collections::HashSet,
    rc::Rc,
};
use url::Url;

const MAX_HISTORY: usize = 50;
const MAX_TEXTS: usize = 50;

pub struct App {
    application: adw::Application,
    settings: RefCell<Settings>,
    /// Neueste Einträge zuerst.
    history: RefCell<Vec<Entry>>,
    /// Fehlt, bis der Schlüsselbund geantwortet hat.
    vault: RefCell<Option<Vault>>,
    /// Neueste Texte zuerst.
    texts: RefCell<Vec<Text>>,
    /// Prüfsummen der empfangenen Nachrichten, damit niemand sie erneut einspielt.
    seen_texts: RefCell<HashSet<[u8; 16]>>,
    unread_text: Cell<bool>,
    server: RefCell<Option<soup::Server>>,
    server_error: RefCell<Option<String>>,
    session: soup::Session,
    on_change: RefCell<Option<Rc<dyn Fn()>>>,
}

enum Problem {
    Invalid(String),
    Blocked(Url),
    Failed(String),
}

impl App {
    pub fn new(application: &adw::Application) -> Rc<Self> {
        let app = Rc::new(Self {
            application: application.clone(),
            settings: RefCell::new(store::load_settings()),
            history: RefCell::new(store::load_history()),
            vault: RefCell::default(),
            texts: RefCell::default(),
            seen_texts: RefCell::default(),
            unread_text: Cell::default(),
            server: RefCell::default(),
            server_error: RefCell::default(),
            session: preview::session(),
            on_change: RefCell::default(),
        });
        app.restart_server();
        glib::spawn_future_local(glib::clone!(
            #[strong]
            app,
            async move {
                let vault = Vault::load().await;
                if vault.persistent {
                    app.texts.replace(store::load_texts(&vault));
                }
                app.vault.replace(Some(vault));
                app.changed();
            }
        ));
        app
    }

    /// Meldet jede Änderung an die Oberfläche.
    pub fn connect_change(&self, callback: impl Fn() + 'static) {
        self.on_change.replace(Some(Rc::new(callback)));
    }

    fn changed(&self) {
        let callback = self.on_change.borrow().clone();
        if let Some(callback) = callback {
            callback();
        }
    }

    pub fn settings(&self) -> Ref<'_, Settings> {
        self.settings.borrow()
    }

    pub fn history(&self) -> Ref<'_, Vec<Entry>> {
        self.history.borrow()
    }

    pub fn server_error(&self) -> Option<String> {
        self.server_error.borrow().clone()
    }

    pub fn change_settings(self: &Rc<Self>, change: impl FnOnce(&mut Settings)) {
        let before = self.settings.borrow().clone();
        change(&mut self.settings.borrow_mut());
        store::save_settings(&self.settings());
        let restart = {
            let after = self.settings();
            (before.receive, before.port) != (after.receive, after.port)
        };
        if restart {
            self.restart_server();
        }
        self.changed();
    }

    fn restart_server(self: &Rc<Self>) {
        if let Some(server) = self.server.take() {
            soup::prelude::ServerExt::disconnect(&server);
        }
        self.server_error.take();
        let (receive, port) = (self.settings().receive, self.settings().port);
        if !receive {
            return;
        }
        match server::start(self, port) {
            Ok(server) => {
                self.server.replace(Some(server));
            }
            Err(error) => {
                let text = if error.matches(gio::IOErrorEnum::AddressInUse) {
                    format!("Port {port} wird schon von einem anderen Programm benutzt.")
                } else {
                    format!("Der Server startet nicht: {}", error.message())
                };
                self.server_error.replace(Some(text));
            }
        }
    }

    pub fn vault(&self) -> Ref<'_, Option<Vault>> {
        self.vault.borrow()
    }

    pub fn texts(&self) -> Ref<'_, Vec<Text>> {
        self.texts.borrow()
    }

    /// Ob seit dem letzten Aufruf von `mark_texts_read` ein Text angekommen ist.
    pub fn has_unread_text(&self) -> bool {
        self.unread_text.get()
    }

    pub fn mark_texts_read(&self) {
        self.unread_text.set(false);
        self.application.withdraw_notification("text");
    }

    /// Nimmt einen verschlüsselten Text entgegen.
    pub fn receive_text(&self, message: &[u8]) -> Reply {
        let received = Reply::new(200, "received", "Der Text ist am PC angekommen.");
        let opened = match self.vault().as_ref() {
            Some(vault) => vault.open(message),
            None => {
                let error = "Der Schlüsselbund am PC ist noch gesperrt.";
                return Reply::new(503, "locked", error);
            }
        };
        let Some(text) = opened.and_then(|data| String::from_utf8(data).ok()) else {
            let error = "Der Text ließ sich nicht entschlüsseln. Bitte scanne den QR-Code neu.";
            return Reply::new(400, "invalid", error);
        };
        if text.trim().is_empty() {
            return Reply::new(400, "invalid", "Der Text ist leer.");
        }
        // Bytes 56 bis 72 sind die Prüfsumme (Poly1305) der Nachricht.
        let checksum = message.get(56..72).and_then(|bytes| bytes.try_into().ok());
        if !checksum.is_some_and(|checksum| self.seen_texts.borrow_mut().insert(checksum)) {
            return received;
        }

        let mut texts = self.texts.borrow_mut();
        let newest = texts.first().map_or(0, |text| text.id);
        let id = glib::real_time().max(newest + 1);
        texts.insert(0, Text { id, text });
        texts.truncate(MAX_TEXTS);
        drop(texts);
        self.unread_text.set(true);
        // Ohne Inhalt, denn Benachrichtigungen sind auch auf dem Sperrbildschirm zu sehen.
        self.notify("text", "Neuer Text empfangen", "Klicke, um ihn anzuzeigen.");
        self.texts_changed();
        received
    }

    pub fn delete_text(&self, id: i64) {
        self.texts.borrow_mut().retain(|text| text.id != id);
        self.texts_changed();
    }

    pub fn clear_texts(&self) {
        self.texts.borrow_mut().clear();
        self.texts_changed();
    }

    fn texts_changed(&self) {
        if let Some(vault) = self.vault().as_ref().filter(|vault| vault.persistent) {
            store::save_texts(vault, &self.texts());
        }
        self.changed();
    }

    /// Verarbeitet eine Anfrage an die API.
    pub async fn receive(self: &Rc<Self>, input: Result<String, String>) -> Reply {
        let text = input.as_deref().unwrap_or_default().to_owned();
        let result = match input {
            Ok(input) => self.check(&input).await,
            Err(error) => Err(Problem::Invalid(error)),
        };
        let url = match result {
            Ok(url) => url,
            Err(Problem::Blocked(url)) => {
                self.add(&url, Status::Blocked);
                return Reply::new(403, "blocked", "Diese Website ist auf dem PC blockiert.");
            }
            Err(Problem::Invalid(error)) => {
                self.notify_error(&error, &text);
                return Reply::new(400, "invalid", error);
            }
            Err(Problem::Failed(error)) => {
                self.notify_error(&error, &text);
                return Reply::new(422, "failed", error);
            }
        };
        // Während der Prüfung kann der Empfang abgeschaltet worden sein.
        if !self.settings().receive {
            return Reply::new(503, "disabled", "Der Empfang ist ausgeschaltet.");
        }

        if self.settings().confirm {
            let id = self.add(&url, Status::Pending);
            self.notify(
                &id.to_string(),
                "Link öffnen?",
                &link::shorten(url.as_str(), 200),
            );
            return Reply::new(202, "pending", "Der Link wartet am PC auf Bestätigung.");
        }
        if let Err(error) = launch(&url).await {
            self.notify_error(&error, url.as_str());
            return Reply::new(500, "failed", error);
        }
        let id = self.add(&url, Status::Opened);
        self.load_preview(id, url);
        Reply::new(200, "opened", "Der Link wurde am PC geöffnet.")
    }

    /// Öffnet einen Eintrag nach Bestätigung oder erneut aus dem Verlauf.
    pub async fn open(self: &Rc<Self>, id: i64) {
        let Some((text, before)) = self.update(id, |entry| {
            let before = (entry.url.clone(), entry.status);
            // Sofort umstellen, damit ein Doppelklick nicht zweimal bestätigt.
            entry.status = Status::Opened;
            before
        }) else {
            return;
        };
        self.application.withdraw_notification(&id.to_string());

        let result = match self.check(&text).await {
            Ok(url) => launch(&url).await.map(|()| url).map_err(Problem::Failed),
            Err(problem) => Err(problem),
        };
        let (status, error) = match result {
            Ok(url) => {
                self.load_preview(id, url);
                return;
            }
            Err(Problem::Blocked(_)) => (Status::Blocked, "Diese Website ist blockiert.".into()),
            Err(Problem::Invalid(error) | Problem::Failed(error)) => (before, error),
        };
        self.update(id, |entry| entry.status = status);
        self.notify_error(&error, &text);
    }

    pub fn reject(&self, id: i64) {
        self.update(id, |entry| entry.status = Status::Rejected);
        self.application.withdraw_notification(&id.to_string());
    }

    /// Löscht den Verlauf. Links, die noch auf Bestätigung warten, bleiben.
    pub fn clear_history(&self) {
        self.history.borrow_mut().retain(|entry| {
            let keep = entry.status == Status::Pending;
            if !keep {
                store::delete_image(entry.id);
            }
            keep
        });
        self.history_changed();
    }

    async fn check(&self, input: &str) -> Result<Url, Problem> {
        let url = link::parse(input).map_err(Problem::Invalid)?;
        if link::is_blocked(&url, &self.settings().blocked) {
            return Err(Problem::Blocked(url));
        }
        link::resolve(&url).await.map_err(Problem::Failed)?;
        Ok(url)
    }

    fn add(&self, url: &Url, status: Status) -> i64 {
        let mut history = self.history.borrow_mut();
        let newest = history.first().map_or(0, |entry| entry.id);
        let id = glib::real_time().max(newest + 1);
        history.insert(
            0,
            Entry {
                id,
                url: url.to_string(),
                status,
                title: None,
                description: None,
                image: None,
            },
        );
        while history.len() > MAX_HISTORY {
            if let Some(entry) = history.pop() {
                store::delete_image(entry.id);
                if entry.status == Status::Pending {
                    self.application
                        .withdraw_notification(&entry.id.to_string());
                }
            }
        }
        drop(history);
        self.history_changed();
        id
    }

    fn update<T>(&self, id: i64, change: impl FnOnce(&mut Entry) -> T) -> Option<T> {
        let result = self
            .history
            .borrow_mut()
            .iter_mut()
            .find(|entry| entry.id == id)
            .map(change);
        if result.is_some() {
            self.history_changed();
        }
        result
    }

    fn history_changed(&self) {
        store::save_history(&self.history());
        self.changed();
    }

    fn load_preview(self: &Rc<Self>, id: i64, url: Url) {
        let loaded = |entry: &Entry| entry.id == id && entry.title.is_some();
        if !self.settings().previews || self.history().iter().any(loaded) {
            return;
        }
        let app = self.clone();
        glib::spawn_future_local(async move {
            let Some(preview) = preview::load(&app.session, &url).await else {
                return;
            };
            app.update(id, |entry| {
                if let Some(image) = &preview.image {
                    store::save_image(id, image);
                }
                entry.title = preview.title.map(|text| link::shorten(&text, 200));
                entry.description = preview.description.map(|text| link::shorten(&text, 300));
                entry.image = preview.image;
            });
        });
    }

    fn notify_error(&self, error: &str, url: &str) {
        let body = format!("{error}\n{}", link::shorten(url, 120));
        // Gleiche Kennung: Ein neuer Fehler ersetzt den vorigen.
        self.notify("error", "Link nicht geöffnet", body.trim_end());
    }

    pub fn notify_background(&self) {
        self.notify(
            "background",
            "Send to PC läuft im Hintergrund weiter",
            "Öffne die App erneut, um das Fenster anzuzeigen oder sie zu beenden.",
        );
    }

    /// Räumt beim Beenden auf, was sonst in der Benachrichtigungsliste bliebe.
    pub fn withdraw_notifications(&self) {
        for id in ["error", "background", "text"] {
            self.application.withdraw_notification(id);
        }
        for entry in self.history().iter() {
            if entry.status == Status::Pending {
                self.application
                    .withdraw_notification(&entry.id.to_string());
            }
        }
    }

    fn notify(&self, id: &str, title: &str, body: &str) {
        // GNOME macht URLs anklickbar, das würde Bestätigung und Blockliste umgehen.
        // Ein unsichtbares Zeichen (Word Joiner) verhindert die Erkennung.
        let body = body.replace("://", ":\u{2060}//");
        let notification = gio::Notification::new(title);
        notification.set_body(Some(&body));
        notification.set_priority(gio::NotificationPriority::High);
        self.application.send_notification(Some(id), &notification);
    }
}

async fn launch(url: &Url) -> Result<(), String> {
    let context = gdk::Display::default().map(|display| display.app_launch_context());
    gio::AppInfo::launch_default_for_uri_future(url.as_str(), context.as_ref())
        .await
        .map_err(|error| format!("Der Browser startet nicht: {}", error.message()))
}
