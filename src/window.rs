//! Hauptfenster mit Empfangsstatus und Verlauf.

use crate::{
    app::App,
    link, preferences, server,
    store::{Entry, Status},
    texts,
};
use adw::{gtk, prelude::*};
use gtk::{gio, glib, pango};
use std::rc::Rc;
use url::Url;

/// Baut das Fenster, ohne es anzuzeigen. Schließen versteckt es nur.
pub fn create(application: &adw::Application, app: &Rc<App>) -> adw::ApplicationWindow {
    let receive = adw::SwitchRow::builder()
        .title("Empfang")
        .active(app.settings().receive)
        .build();
    let address = adw::ActionRow::builder()
        .title("Adresse zum Senden")
        .css_classes(["property"])
        .subtitle_selectable(true)
        .build();
    let copy = flat_button("edit-copy-symbolic", "Adresse kopieren");
    address.add_suffix(&copy);
    let status = adw::PreferencesGroup::new();
    status.add(&receive);
    let link_address = adw::PreferencesGroup::new();
    link_address.add(&address);

    let pending = adw::PreferencesGroup::builder()
        .title("Wartet auf Bestätigung")
        .build();
    let pending_list = list_box();
    pending.add(&pending_list);

    let clear = flat_button("user-trash-symbolic", "Verlauf löschen");
    let history = adw::PreferencesGroup::builder()
        .title("Zuletzt empfangen")
        .header_suffix(&clear)
        .build();
    let history_list = list_box();
    history.add(&history_list);

    let empty = adw::StatusPage::builder()
        .icon_name("web-browser-symbolic")
        .title("Noch keine Links")
        .description(
            "Öffne die Adresse auf einem anderen Gerät im selben Netz, um einen Link zu senden.",
        )
        .css_classes(["compact"])
        .build();

    let links = gtk::Box::new(gtk::Orientation::Vertical, 24);
    links.append(&link_address);
    links.append(&pending);
    links.append(&history);
    links.append(&empty);

    let toasts = adw::ToastOverlay::new();
    let texts = texts::Page::new(app, &toasts);
    let stack = adw::ViewStack::builder().vhomogeneous(false).build();
    stack.add_titled_with_icon(&links, Some("links"), "Links", "web-browser-symbolic");
    let texts_page = stack.add_titled_with_icon(
        &texts.widget,
        Some("texts"),
        "Texte",
        "accessories-text-editor-symbolic",
    );

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(24)
        .margin_top(24)
        .margin_bottom(24)
        .margin_start(12)
        .margin_end(12)
        .build();
    content.append(&status);
    content.append(&stack);
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&adw::Clamp::builder().child(&content).build())
        .build();
    toasts.set_child(Some(&scrolled));

    let menu = gio::Menu::new();
    menu.append(Some("Einstellungen"), Some("win.preferences"));
    menu.append(Some("Beenden"), Some("app.quit"));
    let menu_button = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .tooltip_text("Hauptmenü")
        .menu_model(&menu)
        .primary(true)
        .build();
    let switcher = adw::ViewSwitcher::builder()
        .stack(&stack)
        .policy(adw::ViewSwitcherPolicy::Wide)
        .build();
    let header = adw::HeaderBar::builder().title_widget(&switcher).build();
    header.pack_end(&menu_button);
    let view = adw::ToolbarView::builder().content(&toasts).build();
    view.add_top_bar(&header);

    let window = adw::ApplicationWindow::builder()
        .application(application)
        .title("Send to PC")
        .default_width(560)
        .default_height(680)
        .width_request(360)
        .height_request(300)
        .content(&view)
        .hide_on_close(true)
        .build();

    receive.connect_active_notify(glib::clone!(
        #[strong]
        app,
        move |row| {
            let active = row.is_active();
            if app.settings().receive != active {
                app.change_settings(|settings| settings.receive = active);
            }
        }
    ));
    copy.connect_clicked(glib::clone!(
        #[weak]
        address,
        #[weak]
        toasts,
        move |button| {
            button
                .clipboard()
                .set_text(&address.subtitle().unwrap_or_default());
            toasts.add_toast(adw::Toast::new("Adresse kopiert"));
        }
    ));
    clear.connect_clicked(glib::clone!(
        #[strong]
        app,
        move |_| app.clear_history()
    ));
    let preferences = gio::ActionEntry::builder("preferences")
        .activate(glib::clone!(
            #[strong]
            app,
            move |window: &adw::ApplicationWindow, _, _| {
                // Strg+Komma soll keinen zweiten Dialog darüberlegen.
                if window.visible_dialog().is_none() {
                    preferences::present(window, &app);
                }
            }
        ))
        .build();
    window.add_action_entries([preferences]);

    // Ein neuer Text kommt nach vorn, aber nicht, während jemand im Fenster arbeitet.
    let show_new_text = glib::clone!(
        #[strong]
        app,
        #[strong]
        stack,
        #[weak]
        window,
        move || {
            let texts_visible = stack.visible_child_name().as_deref() == Some("texts");
            if app.has_unread_text() && !window.is_active() {
                stack.set_visible_child_name("texts");
            } else if app.has_unread_text() && texts_visible {
                app.mark_texts_read();
            }
            texts_page.set_needs_attention(app.has_unread_text());
        }
    );
    stack.connect_visible_child_notify(glib::clone!(
        #[strong]
        show_new_text,
        move |_| show_new_text()
    ));
    window.connect_is_active_notify(glib::clone!(
        #[strong]
        show_new_text,
        move |_| show_new_text()
    ));

    let refresh = glib::clone!(
        #[weak]
        app,
        move || {
            let url = server::local_ip().map(|ip| format!("http://{ip}:{}", app.settings().port));
            let error = app.server_error().or_else(|| {
                url.is_none()
                    .then(|| "Der PC ist mit keinem Netzwerk verbunden.".to_owned())
            });
            let active = app.settings().receive;
            receive.set_subtitle(match &error {
                _ if !active => "Ausgeschaltet",
                Some(error) => error,
                None if app.settings().confirm => "Links öffnen sich nach deiner Bestätigung",
                None => "Links öffnen sich automatisch im Browser",
            });
            address.set_subtitle(url.as_deref().unwrap_or_default());
            let online = active && error.is_none();
            link_address.set_visible(online);
            texts.refresh(&app, url.as_deref().filter(|_| online));
            show_new_text();

            pending_list.remove_all();
            history_list.remove_all();
            for entry in app.history().iter() {
                let list = match entry.status {
                    Status::Pending => &pending_list,
                    _ => &history_list,
                };
                list.append(&row(&app, entry));
            }
            pending.set_visible(pending_list.first_child().is_some());
            history.set_visible(history_list.first_child().is_some());
            empty.set_visible(app.history().is_empty());
        }
    );
    refresh();
    let monitor = gio::NetworkMonitor::default();
    let network_changed = refresh.clone();
    monitor.connect_network_changed(move |_, _| network_changed());
    app.connect_change(refresh);
    window
}

pub fn list_box() -> gtk::ListBox {
    gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build()
}

pub fn flat_button(icon: &str, tooltip: &str) -> gtk::Button {
    gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tooltip)
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build()
}

fn row(app: &Rc<App>, entry: &Entry) -> gtk::ListBoxRow {
    let is_pending = entry.status == Status::Pending;
    let host = Url::parse(&entry.url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_default();

    let texts = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    texts.append(&label(
        entry.title.as_deref().unwrap_or(&host),
        1,
        &["heading"],
    ));
    if let Some(description) = &entry.description {
        texts.append(&label(description, 2, &["caption"]));
    }
    // Vor dem Bestätigen soll möglichst viel von der URL zu sehen sein.
    let lines = if is_pending { 4 } else { 1 };
    let url = label(
        &link::shorten(&entry.url, 400),
        lines,
        &["caption", "dimmed"],
    );
    url.set_tooltip_text(Some(&link::shorten(&entry.url, 1000)));
    texts.append(&url);
    let status = match entry.status {
        Status::Pending => "",
        Status::Opened => " · Geöffnet",
        Status::Rejected => " · Abgelehnt",
        Status::Blocked => " · Blockiert",
    };
    let details = format!("{}{status}", received_at(entry.id));
    texts.append(&label(&details, 1, &["caption", "dimmed"]));

    let content = gtk::Box::builder()
        .spacing(12)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    content.append(&thumbnail(entry));
    content.append(&texts);

    let id = entry.id;
    let open = if is_pending {
        let reject = gtk::Button::with_label("Ablehnen");
        reject.connect_clicked(glib::clone!(
            #[strong]
            app,
            move |_| app.reject(id)
        ));
        let open = gtk::Button::builder()
            .label("Öffnen")
            .css_classes(["suggested-action"])
            .build();
        let buttons = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .valign(gtk::Align::Center)
            .build();
        buttons.append(&open);
        buttons.append(&reject);
        content.append(&buttons);
        open
    } else {
        let open = flat_button("adw-external-link-symbolic", "Erneut öffnen");
        content.append(&open);
        open
    };
    open.connect_clicked(glib::clone!(
        #[strong]
        app,
        move |_| {
            let app = app.clone();
            glib::spawn_future_local(async move { app.open(id).await });
        }
    ));

    gtk::ListBoxRow::builder()
        .activatable(false)
        .child(&content)
        .build()
}

pub fn label(text: &str, lines: i32, classes: &[&str]) -> gtk::Label {
    // Beim Umbruch keine Trennstriche einfügen, sie sähen wie ein Teil der URL aus.
    let attributes = pango::AttrList::new();
    attributes.insert(pango::AttrInt::new_insert_hyphens(false));
    gtk::Label::builder()
        .label(text)
        .attributes(&attributes)
        .xalign(0.0)
        .lines(lines)
        .wrap(lines > 1)
        .wrap_mode(pango::WrapMode::WordChar)
        .ellipsize(pango::EllipsizeMode::End)
        .css_classes(classes.to_vec())
        .build()
}

fn thumbnail(entry: &Entry) -> gtk::Widget {
    let child: gtk::Widget = match &entry.image {
        Some(image) => {
            // Breite Vorschaubilder füllen die Fläche, Website-Symbole bleiben ganz.
            let is_wide = image.width() >= 96 && image.width() * 5 > image.height() * 6;
            gtk::Picture::builder()
                .paintable(image)
                .content_fit(if is_wide {
                    gtk::ContentFit::Cover
                } else {
                    gtk::ContentFit::ScaleDown
                })
                .build()
                .upcast()
        }
        None => gtk::Image::builder()
            .icon_name("web-browser-symbolic")
            .pixel_size(24)
            .css_classes(["dimmed"])
            .build()
            .upcast(),
    };
    child.set_size_request(96, 64);
    // Der Clamp hält große Bilder auf der Größe der Fläche.
    let width = adw::Clamp::builder().maximum_size(96).child(&child).build();
    adw::Clamp::builder()
        .orientation(gtk::Orientation::Vertical)
        .maximum_size(64)
        .valign(gtk::Align::Center)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["thumbnail"])
        .child(&width)
        .build()
        .upcast()
}

pub fn received_at(microseconds: i64) -> String {
    let format = || {
        let time = glib::DateTime::from_unix_local(microseconds / 1_000_000)?;
        let today = glib::DateTime::now_local()?;
        let is_today = time.ymd() == today.ymd();
        time.format(if is_today { "%H:%M" } else { "%d.%m.%Y, %H:%M" })
    };
    format().map(Into::into).unwrap_or_default()
}
