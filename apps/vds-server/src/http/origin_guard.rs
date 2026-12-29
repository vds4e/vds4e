//! Refuses browser requests that other websites send to the control API.
//!
//! The control API has no authentication, so a page on any website could
//! otherwise drive it through the visitor's browser. Two checks prevent that:
//!
//! - The `Host` check covers every route. A website that points its own DNS name
//!   at this machine (DNS rebinding) still sends that name as `Host`.
//! - The `Origin` check covers `/api`, including the WebSocket upgrade. Browsers
//!   send `Origin` with every cross-origin POST, PUT, DELETE and WebSocket.

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::Arc,
};

use axum::{
    extract::{Request, State},
    http::{HeaderMap, HeaderName, Method, StatusCode, Uri, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

use super::{ApiError, is_api_path};

/// Environment variable that lists additional names and origins.
const ALLOWED_ORIGINS_VARIABLE: &str = "VDS4E_ALLOWED_ORIGINS";

const SEC_FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");
const SEC_FETCH_MODE: HeaderName = HeaderName::from_static("sec-fetch-mode");
const SEC_FETCH_DEST: HeaderName = HeaderName::from_static("sec-fetch-dest");

/// Names and origins that are accepted besides localhost and IP addresses.
///
/// A plain name such as `vds.example.com` is accepted as `Host`. An origin such
/// as `https://vds.example.com` is accepted as `Origin`, and its name as `Host`.
#[derive(Clone, Debug, Default)]
pub struct AllowedOrigins(Arc<Allowed>);

#[derive(Debug, Default)]
struct Allowed {
    hosts: Vec<Host>,
    origins: Vec<Origin>,
}

impl AllowedOrigins {
    /// Parses a list separated by commas or whitespace.
    ///
    /// # Errors
    /// Returns a message for an entry that is neither a host name nor an HTTP
    /// origin. Wildcards are not supported.
    pub fn parse(list: &str) -> Result<Self, String> {
        let mut allowed = Allowed::default();
        for entry in list
            .split(|character: char| character == ',' || character.is_whitespace())
            .filter(|entry| !entry.is_empty())
        {
            let invalid = || {
                format!(
                    "{ALLOWED_ORIGINS_VARIABLE} entry '{entry}' is neither a host name such as 'vds.example.com' nor an origin such as 'https://vds.example.com'"
                )
            };
            if entry.contains("://") {
                let origin =
                    Origin::parse(entry.strip_suffix('/').unwrap_or(entry)).ok_or_else(invalid)?;
                allowed.hosts.push(origin.host.clone());
                allowed.origins.push(origin);
            } else if entry.eq_ignore_ascii_case("null") {
                return Err(invalid());
            } else {
                allowed
                    .hosts
                    .push(Authority::parse(entry).ok_or_else(invalid)?.host);
            }
        }
        Ok(Self(Arc::new(allowed)))
    }

    /// Reads `VDS4E_ALLOWED_ORIGINS`; an unset variable allows nothing extra.
    pub(super) fn from_environment() -> Result<Self, String> {
        match std::env::var(ALLOWED_ORIGINS_VARIABLE) {
            Ok(list) => Self::parse(&list),
            Err(std::env::VarError::NotPresent) => Ok(Self::default()),
            Err(error) => Err(format!("{ALLOWED_ORIGINS_VARIABLE}: {error}")),
        }
    }

    fn permits_host(&self, host: &Host) -> bool {
        match host {
            Host::Ip(_) => true,
            Host::Name(name) => {
                name == "localhost" || name.ends_with(".localhost") || self.0.hosts.contains(host)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Host {
    Ip(IpAddr),
    /// Lowercase, without the trailing dot of a fully qualified name.
    Name(String),
}

/// `host[:port]`, as in the `Host` header.
#[derive(Debug, PartialEq, Eq)]
struct Authority {
    host: Host,
    port: Option<u16>,
}

impl Authority {
    fn parse(value: &str) -> Option<Self> {
        let (host, port) = if let Some(rest) = value.strip_prefix('[') {
            let (address, port) = rest.split_once(']')?;
            (Host::Ip(address.parse::<Ipv6Addr>().ok()?.into()), port)
        } else {
            let end = value.find(':').unwrap_or(value.len());
            let (name, port) = value.split_at(end);
            let host = if let Ok(address) = name.parse::<Ipv4Addr>() {
                Host::Ip(address.into())
            } else {
                let name = name.strip_suffix('.').unwrap_or(name);
                let valid = name.split('.').all(|label| {
                    !label.is_empty()
                        && label
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
                });
                if !valid {
                    return None;
                }
                Host::Name(name.to_ascii_lowercase())
            };
            (host, port)
        };
        let port = match port.strip_prefix(':') {
            _ if port.is_empty() || port == ":" => None,
            Some(digits) if digits.bytes().all(|byte| byte.is_ascii_digit()) => {
                Some(digits.parse().ok()?)
            }
            _ => return None,
        };
        Some(Self { host, port })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Origin {
    https: bool,
    host: Host,
    port: u16,
}

impl Origin {
    fn parse(value: &str) -> Option<Self> {
        let (scheme, authority) = value.split_once("://")?;
        let https = if scheme.eq_ignore_ascii_case("https") {
            true
        } else if scheme.eq_ignore_ascii_case("http") {
            false
        } else {
            return None;
        };
        let Authority { host, port } = Authority::parse(authority)?;
        Some(Self {
            https,
            host,
            port: port.unwrap_or(if https { 443 } else { 80 }),
        })
    }

    /// The server speaks plain HTTP only. An HTTPS origin therefore belongs to a
    /// proxy or to another program, and has to be listed.
    fn is_same_origin(&self, target: &Authority) -> bool {
        !self.https && self.host == target.host && self.port == target.port.unwrap_or(80)
    }
}

pub(super) async fn guard(
    State(allowed): State<AllowedOrigins>,
    request: Request,
    next: Next,
) -> Response {
    match check(&allowed, request.method(), request.uri(), request.headers()) {
        Ok(()) => next.run(request).await,
        Err(error) => error.into_response(),
    }
}

fn check(
    allowed: &AllowedOrigins,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
) -> Result<(), ApiError> {
    let target = requested_authority(uri, headers)?;
    if let Some(target) = &target
        && !allowed.permits_host(&target.host)
    {
        let Host::Name(name) = &target.host else {
            return Err(malformed_host());
        };
        return Err(forbidden(
            "host_not_allowed",
            format!(
                "host '{name}' is not allowed; use localhost or the IP address, or, if this is a name of your own machine or proxy, start vds-server with {ALLOWED_ORIGINS_VARIABLE}={name}"
            ),
        ));
    }
    if !is_api_path(uri.path()) {
        return Ok(());
    }

    let mut origins = headers.get_all(header::ORIGIN).iter();
    let Some(value) = origins.next() else {
        return check_fetch_site(method, headers);
    };
    let origin = value
        .to_str()
        .ok()
        .filter(|_| origins.next().is_none())
        .and_then(Origin::parse)
        .ok_or_else(|| {
            forbidden(
                "origin_not_allowed",
                format!(
                    "the Origin header is not an HTTP origin; open the Web UI from vds-server itself, or serve the page from an origin listed in {ALLOWED_ORIGINS_VARIABLE}"
                ),
            )
        })?;
    if allowed.0.origins.contains(&origin)
        || target.is_some_and(|target| origin.is_same_origin(&target))
    {
        return Ok(());
    }
    let origin = value.to_str().unwrap_or_default();
    Err(forbidden(
        "origin_not_allowed",
        format!(
            "origin '{origin}' is not allowed to use the control API; if you trust it, start vds-server with {ALLOWED_ORIGINS_VARIABLE}={origin}"
        ),
    ))
}

/// Finds the authority the client asked for.
///
/// It is the `Host` header in HTTP/1.1, and the URI authority for `:authority`
/// in HTTP/2 and for an absolute HTTP/1.1 request target. `None` means that the
/// request has neither. No browser sends such a request, so it is not refused
/// here, but it can never be same-origin.
fn requested_authority(uri: &Uri, headers: &HeaderMap) -> Result<Option<Authority>, ApiError> {
    let mut found = None;
    let hosts = headers.get_all(header::HOST).iter();
    for value in uri
        .authority()
        .map(|authority| Some(authority.as_str()))
        .into_iter()
        .chain(hosts.map(|value| value.to_str().ok()))
    {
        let authority = value
            .and_then(Authority::parse)
            .ok_or_else(malformed_host)?;
        if found.as_ref().is_some_and(|found| *found != authority) {
            return Err(malformed_host());
        }
        found = Some(authority);
    }
    Ok(found)
}

/// Refuses requests without `Origin` that a browser marks as cross-site, such as
/// an image or script tag on another website. Following a link stays possible: it
/// only shows the response to the user.
fn check_fetch_site(method: &Method, headers: &HeaderMap) -> Result<(), ApiError> {
    let is = |name: HeaderName, expected: &str| {
        headers
            .get(name)
            .is_some_and(|value| value.as_bytes() == expected.as_bytes())
    };
    let followed_link =
        method == Method::GET && is(SEC_FETCH_MODE, "navigate") && is(SEC_FETCH_DEST, "document");
    if is(SEC_FETCH_SITE, "cross-site") && !followed_link {
        return Err(forbidden(
            "cross_site_request",
            "another website sent this request; open the Web UI from vds-server itself, or call the control API from a program instead of a web page".to_owned(),
        ));
    }
    Ok(())
}

fn malformed_host() -> ApiError {
    forbidden(
        "host_not_allowed",
        "the request must name exactly one valid host; use localhost, the IP address, or a name listed in VDS4E_ALLOWED_ORIGINS".to_owned(),
    )
}

fn forbidden(code: &'static str, message: String) -> ApiError {
    ApiError {
        status: StatusCode::FORBIDDEN,
        code,
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(
        allowed: &str,
        method: &Method,
        uri: &str,
        headers: &[(&'static str, &str)],
    ) -> Result<(), &'static str> {
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            map.append(*name, value.parse().unwrap());
        }
        check(
            &AllowedOrigins::parse(allowed).unwrap(),
            method,
            &uri.parse().unwrap(),
            &map,
        )
        .map_err(|error| {
            assert_eq!(error.status, StatusCode::FORBIDDEN);
            error.code
        })
    }

    #[test]
    fn local_names_and_addresses_are_accepted_with_any_port() {
        for host in [
            "localhost",
            "LOCALHOST:8080",
            "localhost.:8080",
            "ui.localhost:1",
            "127.0.0.1:8080",
            "192.168.1.5",
            "[::1]:8080",
            "[fe80::1]",
        ] {
            assert_eq!(
                verdict("", &Method::GET, "/", &[("host", host)]),
                Ok(()),
                "{host}"
            );
        }
    }

    #[test]
    fn other_and_malformed_hosts_are_refused() {
        for host in [
            "evil.example",
            "evil.example:8080",
            "localhost.evil.example",
            "notlocalhost",
            "127.0.0.1.evil.example",
            "127.0.0.1@evil.example",
            "evil.example@127.0.0.1",
            "::1",
            "[::1",
            "[::1]evil.example",
            "[evil.example]",
            "localhost:80:80",
            "localhost:+80",
            "localhost:65536",
            ":8080",
            ".",
            "",
        ] {
            assert_eq!(
                verdict("", &Method::GET, "/", &[("host", host)]),
                Err("host_not_allowed"),
                "{host}"
            );
        }
    }

    #[test]
    fn uri_authority_is_checked_like_host() {
        let get = |uri, headers: &[_]| verdict("", &Method::GET, uri, headers);
        assert_eq!(get("http://localhost:8080/", &[]), Ok(()));
        assert_eq!(get("http://evil.example/", &[]), Err("host_not_allowed"));
        assert_eq!(
            get("http://evil.example/", &[("host", "localhost")]),
            Err("host_not_allowed")
        );
        assert_eq!(
            get("/", &[("host", "localhost"), ("host", "127.0.0.1")]),
            Err("host_not_allowed")
        );
    }

    #[test]
    fn missing_host_is_accepted_only_without_a_foreign_origin() {
        assert_eq!(verdict("", &Method::POST, "/api/x", &[]), Ok(()));
        assert_eq!(
            verdict(
                "",
                &Method::POST,
                "/api/x",
                &[("origin", "http://localhost")]
            ),
            Err("origin_not_allowed")
        );
    }

    #[test]
    fn origin_must_match_scheme_host_and_port() {
        let post = |host, origin| {
            verdict(
                "",
                &Method::POST,
                "/api/x",
                &[("host", host), ("origin", origin)],
            )
        };
        assert_eq!(post("localhost:8080", "http://localhost:8080"), Ok(()));
        assert_eq!(post("localhost", "http://localhost:80"), Ok(()));
        assert_eq!(post("127.0.0.1:80", "http://127.0.0.1"), Ok(()));
        assert_eq!(post("[::1]:8080", "http://[0:0::1]:8080"), Ok(()));
        for origin in [
            "null",
            "",
            "http://localhost:3000",
            "http://127.0.0.1:8080",
            "https://localhost:8080",
            "http://evil.example",
            "http://localhost:8080.evil.example",
            "http://localhost:8080/",
            "file://localhost:8080",
        ] {
            assert_eq!(
                post("localhost:8080", origin),
                Err("origin_not_allowed"),
                "{origin}"
            );
        }
    }

    #[test]
    fn cross_site_requests_without_origin_are_refused_except_followed_links() {
        let api = |method: &Method, headers: &[_]| verdict("", method, "/api/x", headers);
        let site = ("sec-fetch-site", "cross-site");
        let navigate = ("sec-fetch-mode", "navigate");
        let document = ("sec-fetch-dest", "document");
        assert_eq!(api(&Method::GET, &[site]), Err("cross_site_request"));
        assert_eq!(
            api(
                &Method::GET,
                &[site, navigate, ("sec-fetch-dest", "iframe")]
            ),
            Err("cross_site_request")
        );
        assert_eq!(
            api(&Method::POST, &[site, navigate, document]),
            Err("cross_site_request")
        );
        assert_eq!(api(&Method::GET, &[site, navigate, document]), Ok(()));
        assert_eq!(
            api(&Method::GET, &[("sec-fetch-site", "same-origin")]),
            Ok(())
        );
        assert_eq!(verdict("", &Method::GET, "/", &[site]), Ok(()));
    }

    #[test]
    fn allow_list_accepts_names_and_exact_origins() {
        let list = "box.lan, https://vds.example.com/";
        let post = |host, origin| {
            verdict(
                list,
                &Method::POST,
                "/api/x",
                &[("host", host), ("origin", origin)],
            )
        };
        assert_eq!(post("box.lan:8080", "http://box.lan:8080"), Ok(()));
        assert_eq!(post("vds.example.com", "https://vds.example.com"), Ok(()));
        assert_eq!(post("127.0.0.1:8080", "https://vds.example.com"), Ok(()));
        assert_eq!(
            post("127.0.0.1:8080", "http://box.lan:8080"),
            Err("origin_not_allowed")
        );
        assert_eq!(
            post("vds.example.com", "https://vds.example.com:444"),
            Err("origin_not_allowed")
        );
        assert_eq!(
            post("sub.box.lan", "http://sub.box.lan"),
            Err("host_not_allowed")
        );
    }

    #[test]
    fn allow_list_refuses_wildcards_and_malformed_entries() {
        assert!(AllowedOrigins::parse(" , ").is_ok());
        for entry in [
            "*",
            "null",
            ".box.lan",
            "https://*",
            "ftp://box.lan",
            "http://box.lan/x",
        ] {
            let error = AllowedOrigins::parse(entry).unwrap_err();
            assert!(error.contains(entry), "{error}");
        }
    }
}
