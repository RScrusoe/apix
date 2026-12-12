use apix_core::Method;
use url::Url;

use crate::SendError;

pub(crate) const MAX_REDIRECTS: usize = 10;

const CREDENTIAL_HEADERS: [&str; 2] = ["authorization", "proxy-authorization"];
const BODY_HEADERS: [&str; 4] = [
    "content-type",
    "content-length",
    "content-encoding",
    "transfer-encoding",
];

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Redirect {
    pub url: Url,
    pub method: Method,
    pub keeps_body: bool,
    pub cross_origin: bool,
}

/// Decides the follow-up request for a redirect response, or `None` when the response is not
/// a followable redirect.
pub(crate) fn plan_redirect(
    status: u16,
    method: &Method,
    current: &Url,
    location: Option<&str>,
) -> Result<Option<Redirect>, SendError> {
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return Ok(None);
    }
    let Some(location) = location else {
        return Ok(None);
    };
    let url = current.join(location.trim()).map_err(|error| {
        SendError::InvalidUrl(format!("bad redirect target {location:?}: {error}"))
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(SendError::InvalidUrl(format!(
            "redirect to unsupported scheme: {url}"
        )));
    }
    let becomes_get = match status {
        303 => *method != Method::Head,
        301 | 302 => *method == Method::Post,
        _ => false,
    };
    Ok(Some(Redirect {
        cross_origin: url.origin() != current.origin(),
        keeps_body: !becomes_get,
        method: if becomes_get {
            Method::Get
        } else {
            method.clone()
        },
        url,
    }))
}

pub(crate) fn adjust_headers(headers: &mut Vec<(String, String)>, redirect: &Redirect) {
    headers.retain(|(name, _)| {
        let name = name.to_ascii_lowercase();
        let strip_credentials =
            redirect.cross_origin && CREDENTIAL_HEADERS.contains(&name.as_str());
        let strip_body_header = !redirect.keeps_body && BODY_HEADERS.contains(&name.as_str());
        // The Host of the previous hop would be wrong for the new one.
        name != "host" && !strip_credentials && !strip_body_header
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(raw: &str) -> Url {
        Url::parse(raw).unwrap()
    }

    fn plan(status: u16, method: Method, location: &str) -> Option<Redirect> {
        plan_redirect(
            status,
            &method,
            &url("http://a.test:8080/x/y"),
            Some(location),
        )
        .unwrap()
    }

    #[test]
    fn non_redirect_statuses_and_missing_location_are_not_followed() {
        let current = url("http://a.test/");
        assert_eq!(
            plan_redirect(200, &Method::Get, &current, Some("/z")).unwrap(),
            None
        );
        assert_eq!(
            plan_redirect(304, &Method::Get, &current, Some("/z")).unwrap(),
            None
        );
        assert_eq!(
            plan_redirect(302, &Method::Get, &current, None).unwrap(),
            None
        );
    }

    #[test]
    fn relative_locations_resolve_against_the_current_url() {
        assert_eq!(
            plan(302, Method::Get, "z").unwrap().url,
            url("http://a.test:8080/x/z")
        );
        assert_eq!(
            plan(302, Method::Get, "/z?q=1").unwrap().url,
            url("http://a.test:8080/z?q=1")
        );
        assert_eq!(
            plan(302, Method::Get, "//b.test/z").unwrap().url,
            url("http://b.test/z")
        );
    }

    #[test]
    fn method_semantics_per_status() {
        let cases = [
            (301, Method::Post, Method::Get, false),
            (302, Method::Post, Method::Get, false),
            (303, Method::Post, Method::Get, false),
            (303, Method::Put, Method::Get, false),
            (303, Method::Head, Method::Head, true),
            (301, Method::Put, Method::Put, true),
            (307, Method::Post, Method::Post, true),
            (308, Method::Delete, Method::Delete, true),
        ];
        for (status, from, to, keeps_body) in cases {
            let redirect = plan(status, from.clone(), "/z").unwrap();
            assert_eq!(
                (redirect.method, redirect.keeps_body),
                (to, keeps_body),
                "{status} {from}"
            );
        }
    }

    #[test]
    fn origin_comparison_includes_scheme_host_and_port() {
        assert!(!plan(302, Method::Get, "/z").unwrap().cross_origin);
        assert!(
            plan(302, Method::Get, "http://a.test:9090/")
                .unwrap()
                .cross_origin
        );
        assert!(
            plan(302, Method::Get, "https://a.test:8080/")
                .unwrap()
                .cross_origin
        );
        assert!(
            plan(302, Method::Get, "http://b.test:8080/")
                .unwrap()
                .cross_origin
        );
    }

    #[test]
    fn unsupported_scheme_is_rejected() {
        let result = plan_redirect(302, &Method::Get, &url("http://a.test/"), Some("ftp://x/y"));
        assert!(matches!(result, Err(SendError::InvalidUrl(_))));
    }

    #[test]
    fn cross_origin_strips_credentials_and_method_change_strips_body_headers() {
        let mut headers = vec![
            ("Authorization".to_string(), "Bearer t".to_string()),
            ("Content-Type".to_string(), "text/plain".to_string()),
            ("Host".to_string(), "a.test".to_string()),
            ("X-Keep".to_string(), "1".to_string()),
        ];
        let redirect = plan(302, Method::Post, "http://b.test/z").unwrap();
        adjust_headers(&mut headers, &redirect);
        assert_eq!(headers, vec![("X-Keep".to_string(), "1".to_string())]);
    }

    #[test]
    fn same_origin_keeps_credentials() {
        let mut headers = vec![("Authorization".to_string(), "Bearer t".to_string())];
        let redirect = plan(307, Method::Post, "/z").unwrap();
        adjust_headers(&mut headers, &redirect);
        assert_eq!(headers.len(), 1);
    }
}
