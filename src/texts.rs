//! Seite „Texte“: QR-Code für das Handy und Verlauf der empfangenen Texte.

use crate::{app::App, link, store::Text, window};
use adw::{gtk, prelude::*};
use gtk::{gdk, glib};
use qrcodegen::{QrCode, QrCodeEcc};
use std::rc::Rc;

/// So viele Zeilen zeigt ein eingeklappter Text.
const LINES: usize = 5;

#[derive(Clone)]
pub struct Page {
    pub widget: gtk::Box,
    toasts: adw::ToastOverlay,
    connect: adw::PreferencesGroup,
    qr_code: gtk::Picture,
    hint: gtk::Label,
    history: adw::PreferencesGroup,
    list: gtk::ListBox,
}

impl Page {
    pub fn new(app: &Rc<App>, toasts: &adw::ToastOverlay) -> Self {
        let qr_code = gtk::Picture::builder()
            .alternative_text("QR-Code zum Senden von Texten")
            .width_request(168)
            .height_request(168)
            .can_shrink(true)
            .css_classes(["qr-code"])
            .overflow(gtk::Overflow::Hidden)
            .build();
        // Der Clamp hält das Bild auf der gewünschten Größe.
        let qr_code_frame = adw::Clamp::builder()
            .maximum_size(168)
            .valign(gtk::Align::Center)
            .child(
                &adw::Clamp::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .maximum_size(168)
                    .child(&qr_code)
                    .build(),
            )
            .build();
        let hint = window::label("", 12, &["dimmed"]);
        let texts = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        texts.append(&window::label("Mit dem Handy scannen", 2, &["heading"]));
        texts.append(&hint);
        let card = gtk::Box::builder()
            .spacing(18)
            .margin_top(18)
            .margin_bottom(18)
            .margin_start(18)
            .margin_end(18)
            .build();
        card.append(&qr_code_frame);
        card.append(&texts);
        let card_list = window::list_box();
        card_list.append(
            &gtk::ListBoxRow::builder()
                .activatable(false)
                .child(&card)
                .build(),
        );
        let connect = adw::PreferencesGroup::new();
        connect.add(&card_list);

        let clear = window::flat_button("user-trash-symbolic", "Alle Texte löschen");
        clear.connect_clicked(glib::clone!(
            #[strong]
            app,
            move |_| app.clear_texts()
        ));
        let history = adw::PreferencesGroup::builder()
            .title("Zuletzt empfangen")
            .header_suffix(&clear)
            .build();
        let list = window::list_box();
        history.add(&list);

        let widget = gtk::Box::new(gtk::Orientation::Vertical, 24);
        widget.append(&connect);
        widget.append(&history);
        Self {
            widget,
            toasts: toasts.clone(),
            connect,
            qr_code,
            hint,
            history,
            list,
        }
    }

    /// `url` ist die Adresse des Servers, falls er läuft.
    pub fn refresh(&self, app: &Rc<App>, url: Option<&str>) {
        let vault = app.vault();
        let code = url
            .zip(vault.as_ref())
            .and_then(|(url, vault)| draw(&format!("{url}/text#{}", vault.public_key())));
        self.connect.set_visible(code.is_some());
        self.qr_code.set_paintable(code.as_ref());
        let is_temporary = vault.as_ref().is_some_and(|vault| !vault.persistent);
        self.hint.set_label(if is_temporary {
            "Der Schlüsselbund ist nicht verfügbar. Der Code und empfangene Texte bleiben \
             nur bis zum Beenden der App erhalten."
        } else {
            "Notizen und Passwörter werden auf dem Handy verschlüsselt und erst hier wieder \
             entschlüsselt."
        });

        self.list.remove_all();
        for text in app.texts().iter() {
            self.list.append(&row(app, &self.toasts, text));
        }
        self.history.set_visible(!app.texts().is_empty());
    }
}

fn row(app: &Rc<App>, toasts: &adw::ToastOverlay, text: &Text) -> gtk::ListBoxRow {
    // Sehr lange Texte bremsen die Anzeige. Kopiert wird immer der ganze Text.
    let shown = link::shorten(&text.text, 5000);
    // GTK zählt die Zeilengrenze je Absatz, daher hier auch die Absätze begrenzen.
    let mut collapsed = shown.lines().take(LINES).collect::<Vec<_>>().join("\n");
    if shown.lines().count() > LINES {
        collapsed.push_str(" …");
    }
    let content = window::label(&collapsed, LINES as i32, &[]);
    let time = window::label(&window::received_at(text.id), 1, &["caption", "dimmed"]);
    let texts = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    texts.append(&content);
    texts.append(&time);

    let id = text.id;
    let copy = window::flat_button("edit-copy-symbolic", "Text kopieren");
    copy.connect_clicked(glib::clone!(
        #[strong]
        app,
        #[weak]
        toasts,
        move |button| {
            if let Some(text) = app.texts().iter().find(|text| text.id == id) {
                button.clipboard().set_text(&text.text);
                toasts.add_toast(adw::Toast::new("Text kopiert"));
            }
        }
    ));
    let delete = window::flat_button("user-trash-symbolic", "Text löschen");
    delete.connect_clicked(glib::clone!(
        #[strong]
        app,
        move |_| app.delete_text(id)
    ));

    let line = gtk::Box::builder()
        .spacing(6)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    line.append(&texts);
    // Etwa 60 Zeichen passen in eine Zeile.
    let is_long = shown.lines().count() > LINES || shown.chars().count() > 240;
    if is_long {
        let expand = gtk::ToggleButton::builder()
            .icon_name("pan-down-symbolic")
            .tooltip_text("Ganzen Text anzeigen")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        expand.connect_toggled(move |button| {
            let expanded = button.is_active();
            content.set_label(if expanded { &shown } else { &collapsed });
            content.set_lines(if expanded { -1 } else { LINES as i32 });
            content.set_ellipsize(if expanded {
                gtk::pango::EllipsizeMode::None
            } else {
                gtk::pango::EllipsizeMode::End
            });
            button.set_icon_name(if expanded {
                "pan-up-symbolic"
            } else {
                "pan-down-symbolic"
            });
        });
        line.append(&expand);
    }
    line.append(&copy);
    line.append(&delete);
    gtk::ListBoxRow::builder()
        .activatable(false)
        .child(&line)
        .build()
}

/// Zeichnet den QR-Code schwarz auf weiß, mit dem vorgeschriebenen Rand.
fn draw(content: &str) -> Option<gdk::Texture> {
    const BORDER: i32 = 4;
    const SCALE: i32 = 8;
    let code = QrCode::encode_text(content, QrCodeEcc::Medium).ok()?;
    let size = (code.size() + 2 * BORDER) * SCALE;
    let mut pixels = Vec::new();
    for y in 0..size {
        for x in 0..size {
            let dark = code.get_module(x / SCALE - BORDER, y / SCALE - BORDER);
            pixels.extend([if dark { 0u8 } else { 255 }; 3]);
        }
    }
    let texture = gdk::MemoryTexture::new(
        size,
        size,
        gdk::MemoryFormat::R8g8b8,
        &glib::Bytes::from_owned(pixels),
        usize::try_from(size).ok()? * 3,
    );
    Some(texture.upcast())
}
