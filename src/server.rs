//! HTTP-Schnittstelle im lokalen Netz.

use crate::{app::App, link};
use adw::gtk::{gio, gio::prelude::*, glib};
use soup::prelude::*;
use std::{
    cell::Cell,
    net::{IpAddr, Ipv4Addr, UdpSocket},
    rc::Rc,
};
use url::{Host, Url};

const MAX_LINK: i64 = 64 * 1024;
const MAX_TEXT: i64 = 1024 * 1024;

const LINK_PAGE: &str = include_str!("page.html");
const TEXT_PAGE: &str = include_str!("text.html");
/// TweetNaCl. Safari bietet auf HTTP-Seiten keine eigene Verschlüsselung an.
const NACL: &str = include_str!("../vendor/tweetnacl/nacl-fast.min.js");
const CONTENT_POLICY: &str = "default-src 'none'; script-src 'self' 'unsafe-inline'; \
    style-src 'unsafe-inline'; img-src data:; connect-src 'self'; \
    base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

pub struct Reply {
    pub code: u32,
    pub status: &'static str,
    pub message: String,
}

impl Reply {
    pub fn new(code: u32, status: &'static str, message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            code,
            status,
            message,
        }
    }

    fn send(&self, message: &soup::ServerMessage) {
        let json = serde_json::json!({ "status": self.status, "message": self.message });
        message.set_status(self.code, None);
        message.set_response(
            Some("application/json; charset=utf-8"),
            soup::MemoryUse::Copy,
            json.to_string().as_bytes(),
        );
    }
}

pub fn start(app: &Rc<App>, port: u16) -> Result<soup::Server, glib::Error> {
    let server: soup::Server = glib::Object::new();

    // Läuft, bevor der Inhalt der Anfrage gelesen wird.
    server.add_early_handler(None, |_, message, path, _| {
        if let Err(reply) = check_headers(message, path) {
            if let Some(body) = message.request_body() {
                body.set_accumulate(false);
            }
            if let Some(headers) = message.response_headers() {
                headers.replace("Connection", "close");
            }
            reply.send(message);
        }
    });

    server.add_handler(
        None,
        glib::clone!(
            #[weak]
            app,
            move |_, message, path, _| handle(&app, message, path)
        ),
    );
    server.listen_all(port.into(), soup::ServerListenOptions::IPV4_ONLY)?;
    Ok(server)
}

fn check_headers(message: &soup::ServerMessage, path: &str) -> Result<(), Reply> {
    let remote = message
        .remote_address()
        .and_downcast::<gio::InetSocketAddress>()
        .map(|address| IpAddr::from(address.address()));
    if !remote.is_some_and(is_local) {
        return Err(Reply::new(
            403,
            "forbidden",
            "Nur im lokalen Netz erreichbar.",
        ));
    }
    let Some(headers) = message.request_headers() else {
        return Err(Reply::new(400, "invalid", "Die Anfrage ist ungültig."));
    };
    if let Some(origin) = headers.one("Origin")
        && !is_own_page(&origin, headers.one("Host").as_deref())
    {
        return Err(Reply::new(
            403,
            "forbidden",
            "Andere Websites dürfen nichts senden.",
        ));
    }
    if message.method().as_deref() == Some("POST") {
        if headers.encoding() != soup::Encoding::ContentLength {
            return Err(Reply::new(411, "invalid", "Content-Length fehlt."));
        }
        let (limit, error) = match path {
            "/text" => (MAX_TEXT, "Der Text ist zu lang."),
            _ => (MAX_LINK, "Die URL ist zu lang."),
        };
        if headers.content_length() > limit {
            return Err(Reply::new(413, "invalid", error));
        }
    }
    Ok(())
}

fn is_local(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(_) => false, // Der Server lauscht nur auf IPv4.
    }
}

/// Verhindert, dass fremde Websites über den Browser eines Geräts im Netz Links
/// senden. Bei Zugriffen über einen Domainnamen könnte „DNS Rebinding“ diese
/// Prüfung umgehen, daher gelten nur IP-Adressen und localhost.
fn is_own_page(origin: &str, host: Option<&str>) -> bool {
    let Ok(origin_url) = Url::parse(origin) else {
        return false; // zum Beispiel „null“
    };
    if !matches!(origin_url.scheme(), "http" | "https") {
        return true; // Browser-Erweiterungen
    }
    let trusted_host = match origin_url.host() {
        Some(Host::Domain(domain)) => domain == "localhost",
        Some(_) => true,
        None => false,
    };
    trusted_host && origin.strip_prefix("http://") == host
}

fn handle(app: &Rc<App>, message: &soup::ServerMessage, path: &str) {
    let method = message.method().unwrap_or_default();
    match (method.as_str(), path) {
        ("GET" | "HEAD", "/") => send_file(message, "text/html", LINK_PAGE),
        ("GET" | "HEAD", "/text") => send_file(message, "text/html", TEXT_PAGE),
        ("GET" | "HEAD", "/nacl.js") => send_file(message, "text/javascript", NACL),
        ("POST", "/text") => {
            let body = message.request_body().and_then(|body| body.flatten());
            app.receive_text(body.as_deref().unwrap_or_default())
                .send(message);
        }
        ("POST", "/") => {
            let body = message.request_body().and_then(|body| body.flatten());
            let input = link::from_body(body.as_deref().unwrap_or_default());

            // Die Antwort folgt, sobald die URL geprüft ist.
            let finished = Rc::new(Cell::new(false));
            message.connect_finished(glib::clone!(
                #[strong]
                finished,
                move |_| finished.set(true)
            ));
            message.pause();
            glib::spawn_future_local(glib::clone!(
                #[strong]
                app,
                #[strong]
                message,
                async move {
                    let reply = app.receive(input).await;
                    if !finished.get() {
                        reply.send(&message);
                        message.unpause();
                    }
                }
            ));
        }
        (_, "/" | "/text") => {
            if let Some(headers) = message.response_headers() {
                headers.replace("Allow", "GET, HEAD, POST");
            }
            Reply::new(405, "invalid", "Bitte per POST senden.").send(message);
        }
        _ => Reply::new(404, "invalid", "Diese Adresse gibt es nicht.").send(message),
    }
}

fn send_file(message: &soup::ServerMessage, content_type: &str, content: &'static str) {
    if let Some(headers) = message.response_headers() {
        headers.replace("Content-Security-Policy", CONTENT_POLICY);
        headers.replace("X-Content-Type-Options", "nosniff");
        headers.replace("Cache-Control", "no-store");
    }
    message.set_status(200, None);
    message.set_response(
        Some(&format!("{content_type}; charset=utf-8")),
        soup::MemoryUse::Copy,
        content.as_bytes(),
    );
}

/// IPv4-Adresse der Netzwerkschnittstelle, über die der PC nach außen geht.
pub fn local_ip() -> Option<Ipv4Addr> {
    // „Verbinden“ wählt bei UDP nur die Route aus, es wird nichts gesendet.
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_own_page_may_send_from_a_browser() {
        let host = Some("192.168.2.10:8765");
        assert!(is_own_page("http://192.168.2.10:8765", host));
        assert!(is_own_page("http://localhost:8765", Some("localhost:8765")));
        assert!(is_own_page("moz-extension://abc", host));
        assert!(!is_own_page("https://evil.example", host));
        assert!(!is_own_page(
            "http://evil.example:8765",
            Some("evil.example:8765")
        ));
        assert!(!is_own_page("null", host));
    }

    #[test]
    fn only_local_addresses() {
        for (ip, local) in [
            ("192.168.1.2", true),
            ("10.0.0.1", true),
            ("127.0.0.1", true),
            ("8.8.8.8", false),
        ] {
            assert_eq!(is_local(ip.parse().unwrap()), local, "{ip}");
        }
    }
}
