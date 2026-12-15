//! Shell custom-protocol origin validation for NoralWeb.

/// Custom protocol scheme used to serve the desktop shell (`SHELL_HTML`).
pub const SHELL_SCHEME: &str = "noral";

/// Canonical host for the shell custom protocol.
pub const SHELL_HOST: &str = "localhost";

/// Host used by `wry` on Windows WebView2, which rewrites `<scheme>://<host>/...`
/// to `http://<scheme>.<host>/...` by default.
pub const SHELL_WIN_HOST: &str = "noral.localhost";

/// Entry URL loaded by `WebViewBuilder::with_url`.
pub const SHELL_URL: &str = "noral://localhost/";

/// Returns `true` only when `uri` matches the NoralWeb shell custom protocol origin
/// for the current platform.
pub fn is_shell_origin(uri: &str) -> bool {
    is_shell_origin_for_platform(uri, cfg!(target_os = "windows"))
}

/// Platform-parameterized origin check (exposed for cross-platform unit testing).
///
/// Matches exact scheme and authority (`<scheme>://<authority>[/|?|#...]`) without
/// userinfo (`@`), explicit ports (`:`), backslashes (`\`), subdomains, or trailing dots.
pub(crate) fn is_shell_origin_for_platform(uri: &str, allow_windows_http_origin: bool) -> bool {
    let Some((scheme, rest)) = uri.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if scheme.eq_ignore_ascii_case(SHELL_SCHEME) && authority.eq_ignore_ascii_case(SHELL_HOST) {
        return true;
    }
    if allow_windows_http_origin
        && scheme.eq_ignore_ascii_case("http")
        && authority.eq_ignore_ascii_case(SHELL_WIN_HOST)
    {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_shell_custom_protocol_uris() {
        for uri in [
            "noral://localhost",
            "noral://localhost/",
            "noral://localhost/index.html",
            "noral://localhost/?tab=1",
            "noral://localhost/#section",
            "NORAL://LOCALHOST/",
            "Noral://LocalHost/index.html?x=1#y",
        ] {
            assert!(
                is_shell_origin_for_platform(uri, false),
                "expected allowed on unix/macos: {uri}"
            );
            assert!(
                is_shell_origin_for_platform(uri, true),
                "expected allowed on windows: {uri}"
            );
        }
    }

    #[test]
    fn handles_windows_webview2_mapped_origin() {
        for uri in [
            "http://noral.localhost",
            "http://noral.localhost/",
            "http://noral.localhost/index.html",
            "HTTP://NORAL.LOCALHOST/?a=1#b",
        ] {
            assert!(
                is_shell_origin_for_platform(uri, true),
                "expected allowed on windows: {uri}"
            );
            assert!(
                !is_shell_origin_for_platform(uri, false),
                "expected rejected on non-windows: {uri}"
            );
        }
    }

    #[test]
    fn rejects_web_special_and_non_shell_origins() {
        for uri in [
            "",
            "about:blank",
            "javascript:alert(1)",
            "data:text/html,<h1>hi</h1>",
            "file:///etc/passwd",
            "blob:noral://localhost/1234",
            "http://example.com/",
            "https://example.com/",
            "http://localhost/",
            "https://localhost/",
            "https://noral.localhost/",
            "ws://localhost/",
        ] {
            assert!(
                !is_shell_origin_for_platform(uri, false),
                "expected rejected on unix/macos: {uri}"
            );
            assert!(
                !is_shell_origin_for_platform(uri, true),
                "expected rejected on windows: {uri}"
            );
        }
    }

    #[test]
    fn rejects_lookalike_and_authority_confusion_origins() {
        for uri in [
            "noral://localhost.evil.com/",
            "noral://evil.localhost/",
            "noral://localhost./",
            "noral://localhost:8080/",
            "noral://localhost:80/",
            "noral://user@localhost/",
            "noral://localhost@evil.com/",
            "noral://localhost\\@evil.com/",
            "noral:///localhost",
            "noral://",
            "noral-evil://localhost/",
            "evil-noral://localhost/",
            " noral://localhost/",
            "http://noral.localhost.evil.com/",
            "http://evil.noral.localhost/",
            "http://noral.localhost./",
            "http://noral.localhost:80/",
            "http://noral.localhost:8080/",
            "http://user@noral.localhost/",
            "http://noral.localhost@evil.com/",
            "http://noral.localhost\\@evil.com/",
            " http://noral.localhost/",
        ] {
            assert!(
                !is_shell_origin_for_platform(uri, false),
                "expected rejected on unix/macos: {uri}"
            );
            assert!(
                !is_shell_origin_for_platform(uri, true),
                "expected rejected on windows: {uri}"
            );
        }
    }
}
