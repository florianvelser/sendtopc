mod app;
mod autostart;
mod link;
mod preferences;
mod preview;
mod server;
mod store;
mod texts;
mod tray;
mod vault;
mod window;

use adw::{gtk, prelude::*};
use gtk::{gdk, gio, glib};
use std::{cell::Cell, rc::Rc};

/// Muss zum Namen der Desktop-Datei passen, sonst zeigt GNOME keine Benachrichtigungen.
const APP_ID: &str = "org.example.SendToPC";

const CSS: &str = "
.thumbnail { border-radius: 8px; background: alpha(currentColor, 0.07); }
/* Auch im dunklen Design hell, sonst erkennen Kameras den Code schlecht. */
.qr-code { border-radius: 8px; background: white; }
";

fn main() -> glib::ExitCode {
    // Der Autostart öffnet kein Fenster.
    let background = std::env::args().any(|argument| argument == "--background");

    let application = adw::Application::builder().application_id(APP_ID).build();
    application.connect_startup(startup);
    let start_hidden = Cell::new(background);
    application.connect_activate(move |application| {
        // Jeder weitere Start landet hier in der laufenden App, ebenso ein Klick
        // auf eine Benachrichtigung.
        let window = application.windows().into_iter().next();
        let window = window.unwrap_or_else(|| create_window(application));
        if !start_hidden.take() {
            window.present();
        }
    });

    if let Err(error) = application.register(gio::Cancellable::NONE) {
        eprintln!("Die App kann nicht starten: {error}");
        return glib::ExitCode::FAILURE;
    }
    if background && application.is_remote() {
        std::process::exit(0); // Läuft schon. Ohne `run` würde GLib sonst warnen.
    }
    application.run_with_args::<&str>(&[])
}

fn startup(application: &adw::Application) {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    let quit = gio::ActionEntry::builder("quit")
        .activate(|application: &adw::Application, _, _| application.quit())
        .build();
    application.add_action_entries([quit]);
    application.set_accels_for_action("app.quit", &["<Control>q"]);
    application.set_accels_for_action("win.preferences", &["<Control>comma"]);
}

fn create_window(application: &adw::Application) -> gtk::Window {
    let app = app::App::new(application);
    application.connect_shutdown(glib::clone!(
        #[strong]
        app,
        move |_| app.withdraw_notifications()
    ));
    let window = window::create(application, &app);
    let tray: Option<Rc<tray::Tray>> = tray::Tray::new(&window)
        .inspect_err(|error| eprintln!("Tray-Icon nicht verfügbar: {error}"))
        .ok();
    window.connect_close_request(move |_| {
        // Ohne Tray-Icon wäre sonst nicht zu sehen, dass die App weiterläuft.
        if !tray.as_ref().is_some_and(|tray| tray.has_host()) {
            app.notify_background();
        }
        glib::Propagation::Proceed // Versteckt das Fenster, siehe `hide_on_close`.
    });
    window.upcast()
}
