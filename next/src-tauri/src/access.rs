pub(crate) fn trusted_sender(label: &str, url: &tauri::Url) -> bool {
    if label != "main" || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let bundled = url.port().is_none()
        && ((url.scheme() == "tauri" && url.host_str() == Some("localhost"))
            || (["http", "https"].contains(&url.scheme())
                && url.host_str() == Some("tauri.localhost")));
    let development = cfg!(debug_assertions)
        && url.scheme() == "http"
        && [Some("127.0.0.1"), Some("localhost")].contains(&url.host_str())
        && url.port() == Some(17420);
    bundled || development
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_main_local_or_development_origin_is_trusted() {
        for url in ["http://tauri.localhost/", "tauri://localhost/"] {
            assert!(trusted_sender("main", &tauri::Url::parse(url).unwrap()));
        }
        for (label, url) in [
            ("login", "http://tauri.localhost/"),
            ("main", "https://e-hentai.org/"),
            ("main", "https://tauri.localhost.evil.invalid/"),
            ("main", "http://user@tauri.localhost/"),
            ("main", "http://127.0.0.1:1420/"),
            ("main", "http://127.0.0.1:9876/"),
        ] {
            assert!(!trusted_sender(label, &tauri::Url::parse(url).unwrap()));
        }
        assert_eq!(
            trusted_sender(
                "main",
                &tauri::Url::parse("http://127.0.0.1:17420/").unwrap()
            ),
            cfg!(debug_assertions)
        );
    }
}
