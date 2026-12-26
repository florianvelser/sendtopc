//! Lädt Titel, Beschreibung und Vorschaubild einer Website.

use adw::gtk::{gdk, gdk_pixbuf, gio, gio::prelude::*, glib, glib::translate::IntoGlib};
use soup::prelude::*;
use url::Url;

const MAX_HTML: usize = 2 * 1024 * 1024;
const MAX_IMAGE: usize = 8 * 1024 * 1024;
const IMAGE_SIZE: i32 = 256;
const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) sendtopc";

#[derive(Default)]
pub struct Preview {
    pub title: Option<String>,
    pub description: Option<String>,
    pub image: Option<gdk::Texture>,
}

pub fn session() -> soup::Session {
    glib::Object::builder()
        .property("timeout", 10u32)
        .property("user-agent", USER_AGENT)
        .build()
}

pub async fn load(session: &soup::Session, url: &Url) -> Option<Preview> {
    let page = fetch(session, url, MAX_HTML).await?;
    if page.content_type.starts_with("image/") {
        let image = decode_image(page.body).await;
        return Some(Preview {
            image,
            ..Default::default()
        });
    }
    if !page.content_type.contains("html") {
        return None;
    }
    let meta = parse_html(&to_utf8(&page.body, page.charset.as_deref()));
    let mut image = None;
    for link in [meta.image, meta.icon, Some("/favicon.ico".into())]
        .into_iter()
        .flatten()
    {
        let Ok(link) = page.url.join(&link) else {
            continue;
        };
        if let Some(response) = fetch(session, &link, MAX_IMAGE).await {
            image = decode_image(response.body).await;
        }
        if image.is_some() {
            break;
        }
    }
    Some(Preview {
        title: meta.title,
        description: meta.description,
        image,
    })
}

struct Response {
    /// Adresse nach allen Weiterleitungen.
    url: Url,
    content_type: String,
    charset: Option<String>,
    body: Vec<u8>,
}

async fn fetch(session: &soup::Session, url: &Url, limit: usize) -> Option<Response> {
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let message = soup::Message::new("GET", url.as_str()).ok()?;
    let stream = session
        .send_future(&message, glib::Priority::LOW)
        .await
        .ok()?;
    if !(200..300).contains(&message.status().into_glib()) {
        return None;
    }
    let (content_type, parameters) = message.response_headers()?.content_type()?;
    let mut body = Vec::new();
    while body.len() < limit {
        let chunk = stream
            .read_bytes_future(64 * 1024, glib::Priority::LOW)
            .await
            .ok()?;
        if chunk.is_empty() {
            break;
        }
        body.extend_from_slice(&chunk);
    }
    Some(Response {
        url: Url::parse(&message.uri()?.to_str()).ok()?,
        content_type: content_type.to_ascii_lowercase(),
        charset: parameters.get("charset").cloned(),
        body,
    })
}

async fn decode_image(data: Vec<u8>) -> Option<gdk::Texture> {
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(data));
    let image = gdk_pixbuf::Pixbuf::from_stream_future(&stream).await.ok()?;
    let (width, height) = (image.width(), image.height());
    let scale = f64::from(IMAGE_SIZE) / f64::from(width.max(height));
    let image = if scale < 1.0 {
        let scaled = |size: i32| ((f64::from(size) * scale) as i32).max(1);
        image.scale_simple(
            scaled(width),
            scaled(height),
            gdk_pixbuf::InterpType::Bilinear,
        )?
    } else {
        image
    };
    Some(gdk::Texture::for_pixbuf(&image))
}

fn to_utf8(data: &[u8], charset: Option<&str>) -> String {
    let start = String::from_utf8_lossy(&data[..data.len().min(1024)]).to_ascii_lowercase();
    let from_meta = start.split_once("charset=").map(|(_, rest)| {
        rest.trim_start_matches(['"', '\''])
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || "-_".contains(*c))
            .collect::<String>()
    });
    charset
        .map(str::to_owned)
        .or(from_meta)
        .filter(|charset| !charset.eq_ignore_ascii_case("utf-8"))
        .and_then(|charset| glib::convert(data, "UTF-8", &charset).ok())
        .and_then(|(text, _)| String::from_utf8(text.to_vec()).ok())
        .unwrap_or_else(|| String::from_utf8_lossy(data).into_owned())
}

#[derive(Default)]
struct Meta {
    title: Option<String>,
    description: Option<String>,
    image: Option<String>,
    icon: Option<String>,
}

/// Liest nur `<title>`, `<meta>` und `<link>`. Dafür braucht es keinen HTML-Parser.
fn parse_html(html: &str) -> Meta {
    let lower = html.to_ascii_lowercase(); // gleiche Byte-Positionen wie `html`
    let mut open_graph = Meta::default();
    let mut plain = Meta::default();
    let mut position = 0;

    while let Some(found) = lower[position..].find('<') {
        let start = position + found + 1;
        let rest = &lower[start..];
        if rest.starts_with("!--") {
            position = rest.find("-->").map_or(html.len(), |end| start + end);
            continue;
        }
        let name_length = rest
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(rest.len());
        let name = &rest[..name_length];
        let (attributes, end) = parse_attributes(html, start + name_length);
        position = end;
        let get = |wanted: &str| {
            attributes
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
                .map(|(_, value)| *value)
        };

        match name {
            "script" | "style" | "title" => {
                let length = lower[end..]
                    .find(&format!("</{name}"))
                    .unwrap_or(html.len() - end);
                if name == "title" {
                    set(&mut plain.title, &html[end..end + length]);
                }
                position = end + length;
            }
            "meta" => {
                let key = get("property").or(get("name")).unwrap_or_default();
                let content = get("content").unwrap_or_default();
                match key.to_ascii_lowercase().as_str() {
                    "og:title" => set(&mut open_graph.title, content),
                    "og:description" => set(&mut open_graph.description, content),
                    "og:image" | "og:image:url" => set(&mut open_graph.image, content),
                    "description" => set(&mut plain.description, content),
                    "twitter:image" => set(&mut plain.image, content),
                    _ => {}
                }
            }
            "link" => {
                let rel = get("rel").unwrap_or_default().to_ascii_lowercase();
                let href = get("href").unwrap_or_default();
                match rel.as_str() {
                    "apple-touch-icon" => set(&mut open_graph.icon, href),
                    "icon" | "shortcut icon" => set(&mut plain.icon, href),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Meta {
        title: open_graph.title.or(plain.title),
        description: open_graph.description.or(plain.description),
        image: open_graph.image.or(plain.image),
        icon: open_graph.icon.or(plain.icon),
    }
}

/// Der erste nicht leere Wert gilt.
fn set(target: &mut Option<String>, value: &str) {
    if target.is_none() {
        let value = decode_entities(value);
        let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
        *target = Some(value).filter(|value| !value.is_empty());
    }
}

/// Liefert die Attribute und die Position hinter dem schließenden `>`.
fn parse_attributes(html: &str, mut position: usize) -> (Vec<(&str, &str)>, usize) {
    let mut attributes = Vec::new();
    loop {
        let skipped = html[position..]
            .trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/' || c == '=');
        position = html.len() - skipped.len();
        if skipped.is_empty() {
            return (attributes, position);
        }
        if skipped.starts_with('>') {
            return (attributes, position + 1);
        }
        let length = skipped
            .find(|c: char| c.is_ascii_whitespace() || matches!(c, '=' | '>' | '/'))
            .unwrap_or(skipped.len());
        let name = &skipped[..length];
        let after = skipped[length..].trim_start();
        let Some(value) = after.strip_prefix('=').map(str::trim_start) else {
            position += length;
            continue;
        };
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''));
        let (value, rest) = match quote {
            Some(quote) => value[1..].split_once(quote).unwrap_or((&value[1..], "")),
            None => value.split_at(
                value
                    .find(|c: char| c.is_ascii_whitespace() || c == '>')
                    .unwrap_or(value.len()),
            ),
        };
        attributes.push((name, value));
        position = html.len() - rest.len();
    }
}

fn decode_entities(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        result.push_str(&rest[..start]);
        rest = &rest[start..];
        let decoded = rest
            .find(';')
            .and_then(|end| Some((decode_entity(&rest[1..end])?, end + 1)));
        let (character, length) = decoded.unwrap_or(('&', 1));
        result.push(character);
        rest = &rest[length..];
    }
    result + rest
}

fn decode_entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => number.parse(),
        };
        return char::from_u32(code.ok()?).filter(|c| *c != '\0');
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "auml" => 'ä',
        "ouml" => 'ö',
        "uuml" => 'ü',
        "Auml" => 'Ä',
        "Ouml" => 'Ö',
        "Uuml" => 'Ü',
        "szlig" => 'ß',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "middot" => '·',
        "bull" => '•',
        "raquo" => '»',
        "laquo" => '«',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_metadata() {
        let meta = parse_html(
            r#"<!doctype html><!-- <title>no</title> --><html><head>
            <script>var x = "<title>no</title>";</script>
            <TITLE>Plain</TITLE><meta name=description content='A &amp; B &#8211; &foo; "x"'>
            <meta content="Größe > alles" property="og:title"/>
            <meta property="og:image" content="/i.png?a=1&amp;b=2">
            <link rel="icon" href=/f.ico></head><svg><title>no</title></svg>"#,
        );
        assert_eq!(meta.title.unwrap(), "Größe > alles");
        assert_eq!(meta.description.unwrap(), "A & B – &foo; \"x\"");
        assert_eq!(meta.image.unwrap(), "/i.png?a=1&b=2");
        assert_eq!(meta.icon.unwrap(), "/f.ico");
    }

    #[test]
    fn survives_broken_html() {
        let html = r#"<<title>ä&#xfffffff;&</title><meta name="x content=é><p a='ü"#;
        for (end, _) in html.char_indices() {
            parse_html(&html[..end]);
        }
        parse_html("<script>");
        parse_html("<!--");
    }

    #[test]
    fn converts_charsets() {
        assert_eq!(to_utf8(b"\xe4", Some("ISO-8859-1")), "ä");
        assert!(to_utf8(b"<meta charset=\"iso-8859-1\">\xe4", None).ends_with('ä'));
        assert_eq!(to_utf8("ä".as_bytes(), Some("unknown")), "ä");
    }
}
