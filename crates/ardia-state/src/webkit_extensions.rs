use serde::{Deserialize, Serialize};
use url::Url;

pub const SUPPORTED_PERMISSIONS: [&str; 6] = [
    "activeTab",
    "contextMenus",
    "scripting",
    "storage",
    "tabs",
    "unlimitedStorage",
];
pub const ALL_WEBSITES: [&str; 2] = ["http://*/*", "https://*/*"];

const ANY_URL: &str = "<all_urls>";
const LOOPBACK_HOSTS: [&str; 2] = ["localhost", "127.0.0.1"];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebKitGrants {
    pub permissions: Vec<String>,
    pub origins: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebKitChoice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebKitInspection {
    pub path: String,
    pub fingerprint: String,
    pub name: String,
    pub version: String,
    pub requested_permissions: Vec<String>,
    pub requested_origins: Vec<String>,
    pub supported_permissions: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebKitExtensionRow {
    pub id: String,
    pub name: String,
    pub version: String,
    pub path: String,
    pub fingerprint: String,
    pub enabled: bool,
    pub loaded: bool,
    pub requested_permissions: Vec<String>,
    pub requested_origins: Vec<String>,
    pub granted_permissions: Vec<String>,
    pub granted_origins: Vec<String>,
    pub errors: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebKitExtensionList {
    pub available: bool,
    pub extensions: Vec<WebKitExtensionRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebKitChange {
    pub row: WebKitExtensionRow,
    pub pages_reloaded: u32,
}

struct Pattern<'a> {
    scheme: &'a str,
    host: &'a str,
}

fn whole_host_pattern(pattern: &str) -> Option<Pattern<'_>> {
    let (scheme, rest) = pattern.split_once("://")?;
    let host = rest.strip_suffix("/*")?;
    (!host.is_empty() && !host.contains(['/', ':', '?', '#', '@']))
        .then_some(Pattern { scheme, host })
}

fn loopback_http(scheme: &str, host: &str) -> bool {
    scheme == "http" && LOOPBACK_HOSTS.contains(&host)
}

pub fn exact_host(pattern: &str, loopback: bool) -> bool {
    let Some(without_star) = pattern
        .strip_suffix('*')
        .filter(|_| pattern.ends_with("/*"))
    else {
        return false;
    };
    let Ok(url) = Url::parse(without_star) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    !host.is_empty()
        && !host.contains(['*', '%'])
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.path() == "/"
        && pattern == format!("{}://{host}/*", url.scheme())
        && (url.scheme() == "https" || (loopback && loopback_http(url.scheme(), host)))
}

fn covers_every_host(requested: &str, scheme: &str) -> bool {
    requested == ANY_URL
        || whole_host_pattern(requested).is_some_and(|wanted| {
            wanted.host == "*" && (wanted.scheme == "*" || wanted.scheme == scheme)
        })
}

fn covers_host(requested: &str, scheme: &str, host: &str) -> bool {
    if requested == ANY_URL {
        return true;
    }
    let Some(wanted) = whole_host_pattern(requested) else {
        return false;
    };
    if wanted.scheme != "*" && wanted.scheme != scheme {
        return false;
    }
    let name = wanted.host.to_lowercase();
    if name == "*" || name == host {
        return true;
    }
    name.strip_prefix("*.").is_some_and(|suffix| {
        host == suffix
            || host
                .strip_suffix(suffix)
                .is_some_and(|front| front.ends_with('.'))
    })
}

pub fn grantable(pattern: &str, requested: &[String], loopback: bool) -> bool {
    if ALL_WEBSITES.contains(&pattern) {
        return whole_host_pattern(pattern).is_some_and(|every| {
            requested
                .iter()
                .any(|wanted| covers_every_host(wanted, every.scheme))
        });
    }
    exact_host(pattern, loopback)
        && whole_host_pattern(pattern).is_some_and(|exact| {
            requested
                .iter()
                .any(|wanted| covers_host(wanted, exact.scheme, exact.host))
        })
}

pub fn typed_host(input: &str, requested: &[String]) -> Option<String> {
    let typed = input.trim();
    let rest = typed.strip_prefix("https://").unwrap_or(typed);
    let host = rest
        .strip_suffix("/*")
        .or_else(|| rest.strip_suffix('/'))
        .unwrap_or(rest);
    if host.is_empty() || host.contains(['/', ':', '?', '#', '@']) {
        return None;
    }
    let url = Url::parse(&format!("https://{host}/")).ok()?;
    let pattern = format!("https://{}/*", url.host_str()?);
    (exact_host(&pattern, false) && grantable(&pattern, requested, false)).then_some(pattern)
}

pub fn allows(url: &str, origins: &[String], loopback: bool) -> bool {
    let Ok(url) = Url::parse(url) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let scheme = url.scheme();
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let granted = |pattern: &str| origins.iter().any(|origin| origin == pattern);
    if ALL_WEBSITES.contains(&format!("{scheme}://*/*").as_str())
        && granted(&format!("{scheme}://*/*"))
    {
        return true;
    }
    (url.port().is_none() || (loopback && loopback_http(scheme, host)))
        && granted(&format!("{scheme}://{host}/*"))
}

pub fn carried_grants(
    installed: Option<&WebKitExtensionRow>,
    pkg: &WebKitInspection,
) -> WebKitGrants {
    let Some(row) = installed.filter(|row| row.path == pkg.path) else {
        return WebKitGrants::default();
    };
    WebKitGrants {
        permissions: row
            .granted_permissions
            .iter()
            .filter(|permission| {
                pkg.requested_permissions.contains(permission)
                    && pkg.supported_permissions.contains(permission)
            })
            .cloned()
            .collect(),
        origins: row
            .granted_origins
            .iter()
            .filter(|origin| grantable(origin, &pkg.requested_origins, false))
            .cloned()
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn only_a_bare_https_host_is_exact_outside_a_test_instance() {
        for pattern in [
            "https://www.netflix.com/*",
            "https://xn--bcher-kva.example/*",
            "https://[::1]/*",
        ] {
            assert!(exact_host(pattern, false), "{pattern}");
        }
        for pattern in [
            "https://*.netflix.com/*",
            "https://*/*",
            "http://www.netflix.com/*",
            "https://www.netflix.com/",
            "https://www.netflix.com/watch/*",
            "https://www.netflix.com:443/*",
            "https://www.netflix.com:8443/*",
            "https://user@www.netflix.com/*",
            "https://:pass@www.netflix.com/*",
            "https://www.netflix.com/?a=1/*",
            "https://www.netflix.com/#/*",
            "https://WWW.netflix.com/*",
            "https://bücher.example/*",
            "https://ex%41mple.com/*",
            "https:///*",
            "ftp://example.com/*",
            "file:///*",
            "<all_urls>",
            "*",
            "",
            "https://exa\tmple.com/*",
            "https://exa mple.com/*",
        ] {
            assert!(!exact_host(pattern, false), "{pattern:?}");
            assert!(!exact_host(pattern, true), "{pattern:?}");
        }
    }

    #[test]
    fn loopback_http_hosts_are_exact_only_in_a_test_instance() {
        for pattern in ["http://127.0.0.1/*", "http://localhost/*"] {
            assert!(exact_host(pattern, true), "{pattern}");
            assert!(!exact_host(pattern, false), "{pattern}");
        }
        for pattern in [
            "http://127.0.0.2/*",
            "http://localhost.evil.test/*",
            "http://127.0.0.1:8080/*",
            "http://[::1]/*",
        ] {
            assert!(!exact_host(pattern, true), "{pattern}");
        }
    }

    #[test]
    fn an_exact_host_needs_a_request_that_covers_it() {
        let requested = owned(&[
            "https://www.netflix.com/*",
            "https://*.example.com/*",
            "http://plain.example/*",
            "https://limited.example/private/*",
            "https://PORT.example:8443/*",
            "*://both.example/*",
        ]);
        for pattern in [
            "https://www.netflix.com/*",
            "https://example.com/*",
            "https://player.example.com/*",
            "https://a.b.example.com/*",
            "https://both.example/*",
        ] {
            assert!(grantable(pattern, &requested, false), "{pattern}");
        }
        for pattern in [
            "https://netflix.com/*",
            "https://notexample.com/*",
            "https://example.com.evil.test/*",
            "https://plain.example/*",
            "http://plain.example/*",
            "https://limited.example/*",
            "https://port.example/*",
            "https://other.test/*",
        ] {
            assert!(!grantable(pattern, &requested, false), "{pattern}");
        }
        for any in ["<all_urls>", "*://*/*", "https://*/*"] {
            assert!(
                grantable("https://other.test/*", &owned(&[any]), false),
                "{any}"
            );
        }
        assert!(!grantable(
            "https://other.test/*",
            &owned(&["http://*/*"]),
            false
        ));
        let local = owned(&["http://127.0.0.1/*"]);
        assert!(grantable("http://127.0.0.1/*", &local, true));
        assert!(!grantable("http://127.0.0.1/*", &local, false));
        assert!(!grantable("http://localhost/*", &local, true));
    }

    #[test]
    fn all_websites_needs_a_request_for_every_host_and_never_all_urls() {
        for (requested, http, https) in [
            (owned(&["<all_urls>"]), true, true),
            (owned(&["*://*/*"]), true, true),
            (owned(&["https://*/*"]), false, true),
            (owned(&["http://*/*"]), true, false),
            (owned(&["http://*/*", "https://*/*"]), true, true),
            (owned(&["https://*.example.com/*"]), false, false),
            (owned(&["https://*/private/*"]), false, false),
            (owned(&["file:///*"]), false, false),
            (Vec::new(), false, false),
        ] {
            assert_eq!(
                grantable(ALL_WEBSITES[0], &requested, false),
                http,
                "{requested:?}"
            );
            assert_eq!(
                grantable(ALL_WEBSITES[1], &requested, false),
                https,
                "{requested:?}"
            );
        }
        for loopback in [false, true] {
            let requested = owned(&["<all_urls>"]);
            assert!(!grantable("<all_urls>", &requested, loopback));
            assert!(!grantable("*://*/*", &requested, loopback));
        }
    }

    #[test]
    fn a_typed_host_narrows_a_requested_https_rule() {
        let requested = owned(&[
            "https://*.example.com/*",
            "http://plain.example/*",
            "https://limited.example/private/*",
        ]);
        for (typed, pattern) in [
            ("player.example.com", "https://player.example.com/*"),
            ("  Player.Example.COM  ", "https://player.example.com/*"),
            ("https://example.com", "https://example.com/*"),
            ("https://example.com/", "https://example.com/*"),
            ("example.com/*", "https://example.com/*"),
        ] {
            assert_eq!(
                typed_host(typed, &requested).as_deref(),
                Some(pattern),
                "{typed}"
            );
        }
        for typed in [
            "",
            "other.test",
            "notexample.com",
            "example.com.evil.test",
            "plain.example",
            "limited.example",
            "user@example.com",
            "example.com?secret=yes",
            "example.com#part",
            "player.example.com:443",
            "https://player.example.com/private",
            "http://player.example.com",
            "*.example.com",
            "exa mple.com",
        ] {
            assert_eq!(typed_host(typed, &requested), None, "{typed}");
        }
        let everything = owned(&["<all_urls>"]);
        assert_eq!(typed_host("*", &everything), None);
        assert_eq!(
            typed_host("bücher.example", &everything).as_deref(),
            Some("https://xn--bcher-kva.example/*")
        );
    }

    #[test]
    fn a_page_is_allowed_only_by_its_own_granted_host_or_all_websites() {
        let exact = owned(&["https://www.netflix.com/*"]);
        assert!(allows(
            "https://www.netflix.com/watch/1?x=2#y",
            &exact,
            false
        ));
        assert!(allows("https://WWW.Netflix.com/", &exact, false));
        assert!(allows("https://www.netflix.com:443/", &exact, false));
        for url in [
            "http://www.netflix.com/",
            "https://netflix.com/",
            "https://www.netflix.com.evil.test/",
            "https://www.netflix.com:8443/",
            "https://user@www.netflix.com/",
            "https://:secret@www.netflix.com/",
            "file:///etc/hosts",
            "data:text/html,hi",
            "not a url",
        ] {
            assert!(!allows(url, &exact, false), "{url}");
        }
        let every_https = owned(&["https://*/*"]);
        assert!(allows("https://any.test:8443/x", &every_https, false));
        assert!(!allows("http://any.test/", &every_https, false));
        assert!(!allows("https://user@any.test/", &every_https, false));
        let both = owned(&ALL_WEBSITES);
        assert!(allows("http://any.test/", &both, false));
        for url in ["ftp://any.test/", "file:///x", "about:blank"] {
            assert!(!allows(url, &both, false), "{url}");
        }
        assert!(!allows("https://any.test/", &owned(&["<all_urls>"]), false));
        let local = owned(&["http://127.0.0.1/*"]);
        assert!(allows("http://127.0.0.1:47000/p", &local, true));
        assert!(!allows("http://127.0.0.1:47000/p", &local, false));
    }

    fn inspection() -> WebKitInspection {
        WebKitInspection {
            path: "/fixtures/kimchi".into(),
            fingerprint: "b".repeat(64),
            requested_permissions: owned(&["storage", "tabs", "tabCapture"]),
            supported_permissions: owned(&SUPPORTED_PERMISSIONS),
            requested_origins: owned(&["https://www.netflix.com/*", "https://*.example.com/*"]),
            ..WebKitInspection::default()
        }
    }

    #[test]
    fn a_new_review_starts_from_saved_grants_still_requested_and_supported() {
        let installed = WebKitExtensionRow {
            path: "/fixtures/kimchi".into(),
            granted_permissions: owned(&["storage", "tabCapture", "dropped"]),
            granted_origins: owned(&[
                "https://gone.test/*",
                "https://player.example.com/*",
                "https://www.netflix.com/*",
                "<all_urls>",
                "https://*/*",
                "http://127.0.0.1/*",
            ]),
            ..WebKitExtensionRow::default()
        };
        assert_eq!(
            carried_grants(Some(&installed), &inspection()),
            WebKitGrants {
                permissions: owned(&["storage"]),
                origins: owned(&["https://player.example.com/*", "https://www.netflix.com/*",]),
            }
        );
    }

    #[test]
    fn saved_grants_belong_to_one_folder() {
        let installed = WebKitExtensionRow {
            path: "/fixtures/another".into(),
            granted_permissions: owned(&["storage"]),
            granted_origins: owned(&["https://www.netflix.com/*"]),
            ..WebKitExtensionRow::default()
        };
        assert_eq!(
            carried_grants(Some(&installed), &inspection()),
            WebKitGrants::default()
        );
        assert_eq!(carried_grants(None, &inspection()), WebKitGrants::default());
    }

    #[test]
    fn the_wire_names_are_camel_case() {
        let change = WebKitChange {
            row: WebKitExtensionRow {
                id: "a".into(),
                granted_origins: owned(&["https://a.test/*"]),
                ..WebKitExtensionRow::default()
            },
            pages_reloaded: 2,
        };
        let wire = serde_json::to_value(&change).expect("serializes");
        assert_eq!(wire["pagesReloaded"], 2);
        assert_eq!(wire["row"]["grantedOrigins"][0], "https://a.test/*");
        assert!(wire["row"].get("requestedPermissions").is_some());
        assert!(wire["row"].get("icon").is_none());
        assert_eq!(
            serde_json::from_value::<WebKitChange>(wire).expect("reads back"),
            change
        );
        assert_eq!(
            serde_json::from_value::<WebKitChoice>(serde_json::json!({})).expect("cancelled"),
            WebKitChoice::default()
        );
        let inspected = serde_json::to_value(inspection()).expect("serializes");
        assert!(inspected.get("supportedPermissions").is_some());
    }
}
