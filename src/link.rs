//! Prüfen von URLs und Auslesen der URL aus einer API-Anfrage.

use adw::gtk::{gio, gio::prelude::*, glib};
use std::time::Duration;
use url::{Host, Url};

/// Prüft die Schreibweise und liefert die URL so, wie ein Browser sie versteht.
pub fn parse(input: &str) -> Result<Url, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("Es wurde keine URL übermittelt.".into());
    }
    if input.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Die URL enthält Leerzeichen oder Steuerzeichen.".into());
    }
    let has_scheme = |scheme: &str| {
        input
            .get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    };
    if !has_scheme("http://") && !has_scheme("https://") {
        return Err("Die URL muss mit http:// oder https:// beginnen.".into());
    }
    let url = Url::parse(input).map_err(|error| format!("Die URL ist ungültig ({error})."))?;
    if let Some(Host::Domain(domain)) = url.host() {
        let domain = domain.strip_suffix('.').unwrap_or(domain);
        if domain
            .split('.')
            .any(|label| label.is_empty() || label.len() > 63)
        {
            return Err("Die Domain in der URL ist ungültig.".into());
        }
    }
    Ok(url)
}

/// Prüft, ob es den Server der URL überhaupt gibt.
pub async fn resolve(url: &Url) -> Result<(), String> {
    let Some(Host::Domain(domain)) = url.host() else {
        return Ok(()); // IP-Adressen brauchen keine Namensauflösung.
    };
    let lookup = gio::Resolver::default().lookup_by_name_future(domain);
    match glib::future_with_timeout(Duration::from_secs(5), lookup).await {
        Ok(Err(error)) if error.matches(gio::ResolverError::NotFound) => {
            Err(format!("Die Website „{domain}“ wurde nicht gefunden."))
        }
        // Andere Störungen sagen nichts über die URL aus, die zeigt der Browser.
        _ => Ok(()),
    }
}

/// Macht aus einer Eingabe wie `https://www.example.com/x` die Domain `example.com`.
pub fn normalize_domain(input: &str) -> Option<String> {
    let input = input.trim();
    let input = input.strip_prefix("*.").unwrap_or(input);
    let url = if input.contains("://") {
        parse(input)
    } else {
        parse(&format!("https://{input}"))
    };
    let url = url.ok()?;
    let host = url.host_str()?.trim_end_matches('.');
    Some(host.strip_prefix("www.").unwrap_or(host).to_owned())
}

/// Eine blockierte Domain gilt auch für alle ihre Subdomains.
pub fn is_blocked(url: &Url, domains: &[String]) -> bool {
    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    domains.iter().any(|domain| {
        host.strip_suffix(domain.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    })
}

/// Akzeptiert JSON (`{"url": "…"}`), Formulardaten (`url=…`) und reinen Text.
pub fn from_body(body: &[u8]) -> Result<String, String> {
    let text = std::str::from_utf8(body)
        .map_err(|_| "Die Anfrage ist kein gültiger UTF-8-Text.")?
        .trim();
    if text.starts_with('{') {
        return serde_json::from_str::<serde_json::Value>(text)
            .ok()
            .and_then(|json| json.get("url")?.as_str().map(str::to_owned))
            .ok_or_else(|| "Im JSON fehlt das Textfeld „url“.".into());
    }
    if let Some(value) = text.strip_prefix("url=") {
        // Unkodiert gesendet: Jedes „&“ gehört dann zur URL selbst.
        if value.contains("://") {
            return Ok(value.to_owned());
        }
        return Ok(url::form_urlencoded::parse(text.as_bytes())
            .next()
            .map(|(_, value)| value.into_owned())
            .unwrap_or_default());
    }
    Ok(text.to_owned())
}

/// Kürzt lange Texte für die Anzeige.
pub fn shorten(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_long_urls_with_parameters() {
        let long = format!("https://example.com/a?q={}&b=%26x#frag", "x".repeat(20_000));
        assert_eq!(parse(&long).unwrap().as_str(), long);
        assert!(parse(" HTTP://nas:8080/ ").is_ok());
        assert!(parse("http://[::1]/").is_ok());
    }

    #[test]
    fn rejects_faulty_urls() {
        for bad in [
            "",
            "example.com",
            "https://",
            "https:/example.com",
            "https://exa mple.com",
            "https://a..b/",
            "https://example.com:99999/",
            "https://256.1.1.1/",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "ä",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn blocks_domain_and_subdomains() {
        let domain = normalize_domain("https://www.Example.com/path").unwrap();
        assert_eq!(domain, "example.com");
        assert_eq!(normalize_domain("*.example.com").unwrap(), domain);
        assert_eq!(normalize_domain("bücher.de").unwrap(), "xn--bcher-kva.de");
        assert_eq!(normalize_domain("  "), None);
        let list = [domain];
        for (url, blocked) in [
            ("https://example.com/", true),
            ("https://EXAMPLE.com./", true),
            ("https://a.b.example.com/", true),
            ("https://x@example.com\\@other.org/", true),
            ("https://notexample.com/", false),
            ("https://example.com.org/", false),
        ] {
            assert_eq!(is_blocked(&parse(url).unwrap(), &list), blocked, "{url}");
        }
    }

    #[test]
    fn reads_all_body_formats() {
        let url = "https://example.com/?a=1&b=2";
        for body in [
            url.to_owned(),
            format!("{url}\n"),
            format!("url={url}"),
            "url=https%3A%2F%2Fexample.com%2F%3Fa%3D1%26b%3D2&x=y".to_owned(),
            format!(r#"{{"url": "{url}"}}"#),
        ] {
            assert_eq!(from_body(body.as_bytes()).unwrap(), url, "{body}");
        }
        assert!(from_body(b"{\"link\": 1}").is_err());
        assert!(from_body(b"\xff").is_err());
    }
}
