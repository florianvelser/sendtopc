//! Dialog mit den Einstellungen.

use crate::{app::App, autostart, link};
use adw::{gtk, prelude::*};
use gtk::glib;
use std::rc::Rc;

pub fn present(window: &adw::ApplicationWindow, app: &Rc<App>) {
    let settings = app.settings().clone();
    let dialog = adw::PreferencesDialog::builder()
        .title("Einstellungen")
        .build();

    let start = adw::SwitchRow::builder()
        .title("Automatisch starten")
        .subtitle("Startet nach der Anmeldung im Hintergrund")
        .active(autostart::is_enabled())
        .build();
    start.connect_active_notify(glib::clone!(
        #[weak]
        dialog,
        move |row| {
            if row.is_active() == autostart::is_enabled() {
                return;
            }
            if let Err(error) = autostart::set_enabled(row.is_active()) {
                let toast = adw::Toast::builder()
                    .title(format!("Autostart nicht geändert: {error}"))
                    .use_markup(false)
                    .build();
                dialog.add_toast(toast);
                row.set_active(autostart::is_enabled());
            }
        }
    ));
    let general = adw::PreferencesGroup::builder().title("Allgemein").build();
    general.add(&start);

    let port = adw::EntryRow::builder()
        .title("Port (1024 bis 65535)")
        .text(settings.port.to_string())
        .input_purpose(gtk::InputPurpose::Digits)
        .show_apply_button(true)
        .build();
    port.connect_changed(|row| mark_error(row, false));
    port.connect_apply(glib::clone!(
        #[strong]
        app,
        move |row| match row.text().trim().parse::<u16>() {
            Ok(port) if port >= 1024 => app.change_settings(|settings| settings.port = port),
            _ => mark_error(row, true),
        }
    ));
    let server = adw::PreferencesGroup::builder().title("Webserver").build();
    server.add(&port);

    let confirm = adw::SwitchRow::builder()
        .title("Vor dem Öffnen bestätigen")
        .subtitle("Eine Benachrichtigung meldet neue Links")
        .active(settings.confirm)
        .build();
    confirm.connect_active_notify(glib::clone!(
        #[strong]
        app,
        move |row| app.change_settings(|settings| settings.confirm = row.is_active())
    ));
    let previews = adw::SwitchRow::builder()
        .title("Vorschau laden")
        .subtitle("Ruft geöffnete Websites für Titel und Bild zusätzlich ab")
        .active(settings.previews)
        .build();
    previews.connect_active_notify(glib::clone!(
        #[strong]
        app,
        move |row| app.change_settings(|settings| settings.previews = row.is_active())
    ));
    let links = adw::PreferencesGroup::builder().title("Links").build();
    links.add(&confirm);
    links.add(&previews);

    let blocked = adw::PreferencesGroup::builder()
        .title("Blockierte Websites")
        .description("Gilt auch für alle Subdomains")
        .build();
    let add = adw::EntryRow::builder()
        .title("Domain hinzufügen")
        .input_purpose(gtk::InputPurpose::Url)
        .build();
    blocked.add(&add);
    for domain in &settings.blocked {
        add_domain_row(&blocked, app, domain);
    }
    add.connect_changed(|row| {
        mark_error(row, false);
        row.set_show_apply_button(!row.text().is_empty());
    });
    add.connect_apply(glib::clone!(
        #[strong]
        app,
        #[weak]
        blocked,
        move |row| {
            let Some(domain) = link::normalize_domain(&row.text()) else {
                mark_error(row, true);
                return;
            };
            row.set_text("");
            if !app.settings().blocked.contains(&domain) {
                app.change_settings(|settings| settings.blocked.push(domain.clone()));
                add_domain_row(&blocked, &app, &domain);
            }
        }
    ));

    let page = adw::PreferencesPage::new();
    page.add(&general);
    page.add(&server);
    page.add(&links);
    page.add(&blocked);
    dialog.add(&page);
    dialog.present(Some(window));
}

fn add_domain_row(group: &adw::PreferencesGroup, app: &Rc<App>, domain: &str) {
    let row = adw::ActionRow::builder()
        .use_markup(false)
        .title(domain)
        .build();
    let remove = gtk::Button::builder()
        .icon_name("user-trash-symbolic")
        .tooltip_text("Nicht mehr blockieren")
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    row.add_suffix(&remove);
    group.add(&row);
    let domain = domain.to_owned();
    remove.connect_clicked(glib::clone!(
        #[strong]
        app,
        #[weak]
        group,
        #[weak]
        row,
        move |_| {
            app.change_settings(|settings| settings.blocked.retain(|entry| *entry != domain));
            group.remove(&row);
        }
    ));
}

fn mark_error(row: &adw::EntryRow, error: bool) {
    if error {
        row.add_css_class("error");
    } else {
        row.remove_css_class("error");
    }
}
