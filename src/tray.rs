//! Tray-Icon nach dem StatusNotifierItem-Protokoll, direkt über D-Bus.
//! Unter GNOME zeigt es die Erweiterung „AppIndicator and KStatusNotifierItem Support“ an.

use crate::APP_ID;
use adw::{gtk, prelude::*};
use gtk::{gio, glib};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

const ITEM_PATH: &str = "/StatusNotifierItem";
const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU_PATH: &str = "/StatusNotifierItem/Menu";
const MENU: &str = "com.canonical.dbusmenu";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";

const ROOT_ID: i32 = 0;
const OPEN_ID: i32 = 1;
const QUIT_ID: i32 = 2;

const INTERFACES: &str = r#"<node>
  <interface name="org.kde.StatusNotifierItem">
    <property name="Category" type="s" access="read"/>
    <property name="Id" type="s" access="read"/>
    <property name="Title" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="IconName" type="s" access="read"/>
    <property name="Menu" type="o" access="read"/>
    <property name="ItemIsMenu" type="b" access="read"/>
    <method name="Activate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
    <method name="SecondaryActivate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
    <method name="ProvideXdgActivationToken"><arg type="s" direction="in"/></method>
    <signal name="NewStatus"><arg type="s"/></signal>
  </interface>
  <interface name="com.canonical.dbusmenu">
    <property name="Version" type="u" access="read"/>
    <property name="Status" type="s" access="read"/>
    <method name="GetLayout">
      <arg type="i" direction="in"/><arg type="i" direction="in"/><arg type="as" direction="in"/>
      <arg type="u" direction="out"/><arg type="(ia{sv}av)" direction="out"/>
    </method>
    <method name="GetGroupProperties">
      <arg type="ai" direction="in"/><arg type="as" direction="in"/>
      <arg type="a(ia{sv})" direction="out"/>
    </method>
    <method name="GetProperty">
      <arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/>
    </method>
    <method name="Event">
      <arg type="i" direction="in"/><arg type="s" direction="in"/>
      <arg type="v" direction="in"/><arg type="u" direction="in"/>
    </method>
    <method name="EventGroup">
      <arg type="a(isvu)" direction="in"/><arg type="ai" direction="out"/>
    </method>
    <method name="AboutToShow"><arg type="i" direction="in"/><arg type="b" direction="out"/></method>
    <method name="AboutToShowGroup">
      <arg type="ai" direction="in"/><arg type="ai" direction="out"/><arg type="ai" direction="out"/>
    </method>
  </interface>
</node>"#;

pub struct Tray {
    connection: gio::DBusConnection,
    window: adw::ApplicationWindow,
    /// Erlaubt es dem Fenster unter Wayland, den Fokus zu bekommen.
    activation_token: RefCell<Option<String>>,
    has_host: Cell<bool>,
}

impl Tray {
    /// Das Icon ist genau dann zu sehen, wenn das Fenster geschlossen ist.
    pub fn new(window: &adw::ApplicationWindow) -> Result<Rc<Self>, glib::Error> {
        let connection = window
            .application()
            .and_then(|application| application.dbus_connection())
            .ok_or_else(|| glib::Error::new(gio::IOErrorEnum::NotConnected, "kein D-Bus"))?;
        let tray = Rc::new(Self {
            connection: connection.clone(),
            window: window.clone(),
            activation_token: RefCell::default(),
            has_host: Cell::new(false),
        });
        tray.export()?;

        // Meldet das Icon auch dann an, wenn die Leiste erst später startet.
        gio::bus_watch_name_on_connection(
            &connection,
            WATCHER,
            gio::BusNameWatcherFlags::NONE,
            glib::clone!(
                #[strong]
                tray,
                move |_, _, _| tray.register()
            ),
            glib::clone!(
                #[strong]
                tray,
                move |_, _| tray.has_host.set(false)
            ),
        );
        window.connect_visible_notify(glib::clone!(
            #[strong]
            tray,
            move |_| {
                let status = (tray.status(),).to_variant();
                let _ =
                    tray.connection
                        .emit_signal(None, ITEM_PATH, ITEM, "NewStatus", Some(&status));
            }
        ));
        Ok(tray)
    }

    /// Ob es eine Leiste gibt, die das Icon anzeigen kann.
    pub fn has_host(&self) -> bool {
        self.has_host.get()
    }

    fn status(&self) -> &'static str {
        if self.window.is_visible() {
            "Passive"
        } else {
            "Active"
        }
    }

    fn register(self: &Rc<Self>) {
        let tray = self.clone();
        glib::spawn_future_local(async move {
            let name = tray.connection.unique_name().unwrap_or_default();
            let result = tray
                .connection
                .call_future(
                    Some(WATCHER),
                    "/StatusNotifierWatcher",
                    WATCHER,
                    "RegisterStatusNotifierItem",
                    Some(&(name.as_str(),).to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    -1,
                )
                .await;
            tray.has_host.set(result.is_ok());
            if let Err(error) = result {
                eprintln!("Tray-Icon nicht verfügbar: {error}");
            }
        });
    }

    fn export(self: &Rc<Self>) -> Result<(), glib::Error> {
        let node = gio::DBusNodeInfo::for_xml(INTERFACES)?;
        for (path, name) in [(ITEM_PATH, ITEM), (MENU_PATH, MENU)] {
            let interface = node
                .lookup_interface(name)
                .expect("Schnittstelle steht im XML");
            let tray = self.clone();
            self.connection
                .register_object(path, &interface)
                .property(glib::clone!(
                    #[strong(rename_to = tray)]
                    self,
                    move |_, _, _, interface, property| tray.property(interface, property)
                ))
                .method_call(move |_, _, _, _, method, parameters, invocation| {
                    let result = tray.call(method, &parameters);
                    invocation.return_result(result);
                })
                .build()?;
        }
        Ok(())
    }

    fn property(&self, interface: &str, property: &str) -> glib::Variant {
        match (interface, property) {
            (MENU, "Version") => 3u32.to_variant(),
            (MENU, _) => "normal".to_variant(),
            (_, "Category") => "Communications".to_variant(),
            (_, "Title") => "Send to PC".to_variant(),
            (_, "Status") => self.status().to_variant(),
            (_, "Menu") => glib::variant::ObjectPath::try_from(MENU_PATH.to_owned())
                .expect("gültiger Pfad")
                .to_variant(),
            (_, "ItemIsMenu") => false.to_variant(),
            (_, "IconName") => format!("{APP_ID}-symbolic").to_variant(),
            _ => APP_ID.to_variant(), // Id
        }
    }

    fn call(
        &self,
        method: &str,
        parameters: &glib::Variant,
    ) -> Result<Option<glib::Variant>, glib::Error> {
        let argument = |index| parameters.child_value(index);
        let id = || argument(0).get::<i32>().unwrap_or_default();
        Ok(match method {
            "Activate" | "SecondaryActivate" => {
                self.open();
                None
            }
            "ProvideXdgActivationToken" => {
                self.activation_token.replace(argument(0).get());
                None
            }
            "GetLayout" => Some((1u32, layout(id())).to_variant()),
            "GetGroupProperties" => {
                let mut ids: Vec<i32> = argument(0).get().unwrap_or_default();
                if ids.is_empty() {
                    ids = vec![ROOT_ID, OPEN_ID, QUIT_ID];
                }
                let items: Vec<_> = ids.into_iter().map(|id| (id, properties(id))).collect();
                Some((items,).to_variant())
            }
            "GetProperty" => {
                let name: String = argument(1).get().unwrap_or_default();
                let value = properties(id()).remove(name.as_str()).ok_or_else(|| {
                    glib::Error::new(gio::DBusError::InvalidArgs, "unbekannte Eigenschaft")
                })?;
                Some((value,).to_variant())
            }
            "Event" => {
                self.event(id(), argument(1).str().unwrap_or_default());
                None
            }
            "EventGroup" => {
                for event in argument(0).iter() {
                    self.event(
                        event.child_value(0).get().unwrap_or_default(),
                        event.child_value(1).str().unwrap_or_default(),
                    );
                }
                Some((Vec::<i32>::new(),).to_variant())
            }
            "AboutToShow" => Some((false,).to_variant()),
            "AboutToShowGroup" => Some((Vec::<i32>::new(), Vec::<i32>::new()).to_variant()),
            _ => {
                let error = glib::Error::new(gio::DBusError::UnknownMethod, method);
                return Err(error);
            }
        })
    }

    fn event(&self, id: i32, event: &str) {
        match (id, event) {
            (OPEN_ID, "clicked") => self.open(),
            (QUIT_ID, "clicked") => {
                if let Some(application) = self.window.application() {
                    application.quit();
                }
            }
            _ => {}
        }
    }

    fn open(&self) {
        if let Some(token) = self.activation_token.take() {
            self.window.set_startup_id(&token);
        }
        self.window.present();
    }
}

fn properties(id: i32) -> HashMap<&'static str, glib::Variant> {
    match id {
        ROOT_ID => HashMap::from([("children-display", "submenu".to_variant())]),
        OPEN_ID => HashMap::from([("label", "Fenster öffnen".to_variant())]),
        QUIT_ID => HashMap::from([("label", "Beenden".to_variant())]),
        _ => HashMap::new(),
    }
}

type Layout = (
    i32,
    HashMap<&'static str, glib::Variant>,
    Vec<glib::Variant>,
);

fn layout(id: i32) -> Layout {
    let children = match id {
        ROOT_ID => vec![layout(OPEN_ID).to_variant(), layout(QUIT_ID).to_variant()],
        _ => Vec::new(),
    };
    (id, properties(id), children)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_match_the_protocol() {
        let reply = (1u32, layout(ROOT_ID)).to_variant();
        assert_eq!(reply.type_().as_str(), "(u(ia{sv}av))");
        assert_eq!(reply.child_value(1).child_value(2).n_children(), 2);
        let node = gio::DBusNodeInfo::for_xml(INTERFACES).unwrap();
        assert!(node.lookup_interface(ITEM).is_some());
        assert!(node.lookup_interface(MENU).is_some());
    }
}
