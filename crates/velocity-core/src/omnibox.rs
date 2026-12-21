//! Turning what the user typed into the address bar into a URL to load.
//!
//! Rules, in order:
//! 1. Empty input is nothing.
//! 2. Input with a supported scheme (`https:`, `http:`, `file:`, `about:`, `data:`,
//!    `velocity:`) loads as given.
//! 3. `localhost`, an IPv4/IPv6 address, or `host:port` loads over `http`.
//! 4. Something that looks like a domain (`example.com`, `example.com/path`) loads
//!    over `https`.
//! 5. Everything else is a search with the configured engine.

use serde::{Deserialize, Serialize};
use url::Url;

/// What the address bar resolved to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OmniboxInput {
    /// Load this URL directly.
    Navigate(Url),
    /// Search for these words.
    Search { query: String, url: Url },
}

impl OmniboxInput {
    pub fn url(&self) -> &Url {
        match self {
            OmniboxInput::Navigate(u) => u,
            OmniboxInput::Search { url, .. } => url,
        }
    }
}

/// A search engine, as a template where `%s` is replaced by the query.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchEngine {
    pub name: String,
    pub template: String,
}

impl SearchEngine {
    pub fn duckduckgo() -> Self {
        Self {
            name: "DuckDuckGo".into(),
            template: "https://duckduckgo.com/?q=%s".into(),
        }
    }
    pub fn google() -> Self {
        Self {
            name: "Google".into(),
            template: "https://www.google.com/search?q=%s".into(),
        }
    }
    pub fn bing() -> Self {
        Self {
            name: "Bing".into(),
            template: "https://www.bing.com/search?q=%s".into(),
        }
    }
    pub fn brave() -> Self {
        Self {
            name: "Brave Search".into(),
            template: "https://search.brave.com/search?q=%s".into(),
        }
    }
    pub fn builtin() -> Vec<Self> {
        vec![
            Self::duckduckgo(),
            Self::google(),
            Self::bing(),
            Self::brave(),
        ]
    }

    /// The search URL for `query`, percent-encoded as a form value.
    pub fn search_url(&self, query: &str) -> Option<Url> {
        let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
        Url::parse(&self.template.replace("%s", &encoded)).ok()
    }
}

impl Default for SearchEngine {
    fn default() -> Self {
        Self::duckduckgo()
    }
}

const DIRECT_SCHEMES: &[&str] = &[
    "http",
    "https",
    "file",
    "about",
    "data",
    "velocity",
    "view-source",
];

/// Resolve address-bar text. Returns `None` for blank input.
pub fn resolve_input(input: &str, engine: &SearchEngine) -> Option<OmniboxInput> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }

    if let Some(url) = with_known_scheme(text) {
        return Some(OmniboxInput::Navigate(url));
    }

    if !text.contains(char::is_whitespace) {
        if is_local_host(text)
            && let Ok(url) = Url::parse(&format!("http://{text}"))
        {
            return Some(OmniboxInput::Navigate(url));
        }
        if looks_like_domain(text)
            && let Ok(url) = Url::parse(&format!("https://{text}"))
        {
            return Some(OmniboxInput::Navigate(url));
        }
    }

    engine.search_url(text).map(|url| OmniboxInput::Search {
        query: text.to_string(),
        url,
    })
}

fn with_known_scheme(text: &str) -> Option<Url> {
    let (scheme, _) = text.split_once(':')?;
    let scheme = scheme.to_ascii_lowercase();
    if !DIRECT_SCHEMES.contains(&scheme.as_str()) {
        return None;
    }
    // `example.com:8080` parses with scheme "example.com"; the list above rules it out.
    Url::parse(text).ok()
}

fn host_part(text: &str) -> &str {
    let end = text.find(['/', '?', '#']).unwrap_or(text.len());
    &text[..end]
}

fn is_local_host(text: &str) -> bool {
    let host = host_part(text);
    // [::1]:8080 style
    if host.starts_with('[') {
        return host.contains(']');
    }
    let (name, port) = match host.rsplit_once(':') {
        Some((n, p)) => (n, Some(p)),
        None => (host, None),
    };
    if let Some(p) = port
        && (p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    let name = name.to_ascii_lowercase();
    name == "localhost"
        || name.ends_with(".localhost")
        || name.parse::<std::net::Ipv4Addr>().is_ok()
        || (port.is_some() && name.ends_with(".test"))
}

fn looks_like_domain(text: &str) -> bool {
    let host = host_part(text);
    let name = host.rsplit_once(':').map_or(host, |(n, p)| {
        if p.chars().all(|c| c.is_ascii_digit()) {
            n
        } else {
            host
        }
    });
    if name.starts_with('.') || name.ends_with('.') || !name.contains('.') {
        return false;
    }
    let labels_ok = name.split('.').all(|label| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_alphanumeric() || c == '-')
    });
    let tld = name.rsplit('.').next().unwrap_or("");
    labels_ok && tld.chars().all(|c| c.is_alphabetic()) && tld.chars().count() >= 2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nav(input: &str) -> String {
        match resolve_input(input, &SearchEngine::duckduckgo()) {
            Some(OmniboxInput::Navigate(u)) => u.to_string(),
            other => panic!("{input:?} should navigate, got {other:?}"),
        }
    }

    fn search(input: &str) -> String {
        match resolve_input(input, &SearchEngine::duckduckgo()) {
            Some(OmniboxInput::Search { url, .. }) => url.to_string(),
            other => panic!("{input:?} should search, got {other:?}"),
        }
    }

    #[test]
    fn full_urls_load_as_given() {
        assert_eq!(nav("https://servo.org/"), "https://servo.org/");
        assert_eq!(nav("http://example.com/a?b=c"), "http://example.com/a?b=c");
        assert_eq!(nav("about:blank"), "about:blank");
        assert_eq!(nav("file:///C:/Users/a.html"), "file:///C:/Users/a.html");
    }

    #[test]
    fn bare_domains_use_https() {
        assert_eq!(nav("github.com"), "https://github.com/");
        assert_eq!(
            nav("en.wikipedia.org/wiki/Rust"),
            "https://en.wikipedia.org/wiki/Rust"
        );
        assert_eq!(nav("example.com:8443/x"), "https://example.com:8443/x");
    }

    #[test]
    fn local_addresses_use_http() {
        assert_eq!(nav("localhost"), "http://localhost/");
        assert_eq!(nav("localhost:3000"), "http://localhost:3000/");
        assert_eq!(nav("127.0.0.1:8080/api"), "http://127.0.0.1:8080/api");
        assert_eq!(nav("app.localhost:5173"), "http://app.localhost:5173/");
        assert_eq!(nav("[::1]:8080"), "http://[::1]:8080/");
    }

    #[test]
    fn everything_else_searches() {
        assert_eq!(
            search("rust servo embedding"),
            "https://duckduckgo.com/?q=rust+servo+embedding"
        );
        assert_eq!(search("hello"), "https://duckduckgo.com/?q=hello");
        assert_eq!(
            search("c++ & rust"),
            "https://duckduckgo.com/?q=c%2B%2B+%26+rust"
        );
        assert_eq!(
            search("version 1.2"),
            "https://duckduckgo.com/?q=version+1.2"
        );
        assert_eq!(
            search("javascript:alert(1)"),
            "https://duckduckgo.com/?q=javascript%3Aalert%281%29"
        );
    }

    #[test]
    fn blank_input_is_nothing() {
        assert!(resolve_input("   ", &SearchEngine::default()).is_none());
    }

    #[test]
    fn numbers_with_dots_are_not_domains() {
        assert_eq!(search("3.14"), "https://duckduckgo.com/?q=3.14");
    }
}
