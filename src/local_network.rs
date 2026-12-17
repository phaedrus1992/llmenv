//! The note that a failed request gets when macOS Local Network privacy is the likely cause
//! (#4456).
//!
//! macOS gives `EHOSTUNREACH` ("No route to host") to every non-Apple program that connects to a
//! local-network address without the Local Network permission. The permission belongs to the
//! responsible app, which is the app that launched the session, not llmenv. Apple's own tools,
//! such as `/usr/bin/curl`, are exempt, so the network looks fine from a shell.

use std::net::{IpAddr, Ipv4Addr};

/// `EHOSTUNREACH` on macOS.
pub(crate) const MACOS_EHOSTUNREACH: i32 = 65;

/// Add the Local Network note to a failed send to `url`, when the failure matches. The note goes
/// last on one line, as the proxy note does, and the original error stays in the chain, so a
/// caller can still classify the cause (#4338).
pub(crate) fn with_local_network_note(error: anyhow::Error, url: &str) -> anyhow::Error {
    let host = reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned));
    let term_program = std::env::var("TERM_PROGRAM").ok();
    match note_for(
        &error,
        host.as_deref(),
        cfg!(target_os = "macos"),
        term_program.as_deref(),
    ) {
        Some(note) => anyhow::Error::new(crate::proxy_note::ProxyNoted::new(error, &note)),
        None => error,
    }
}

/// The note for a failure, or `None` when the failure is not a probable Local Network denial.
/// `host` is the host of the request URL, and `term_program` names the terminal when the
/// environment does.
fn note_for(
    error: &anyhow::Error,
    host: Option<&str>,
    macos: bool,
    term_program: Option<&str>,
) -> Option<String> {
    let host = host?;
    if !macos || !is_host_unreachable(error) || !may_be_local(host) {
        return None;
    }
    Some(note_text(host, term_program))
}

/// The text of the note. A terminal name is the best guess for the responsible app, but the app
/// that launched the session can be another program, such as a multiplexer or a launcher.
pub(crate) fn note_text(host: &str, term_program: Option<&str>) -> String {
    let app = match term_program.filter(|name| !name.is_empty()) {
        Some(name) => format!("the app that started this session (your terminal is {name})"),
        None => "the app that started this session, such as your terminal".to_string(),
    };
    format!(
        "macOS Local Network privacy probably blocked this connection to {host}. Allow Local \
         Network access for {app} in System Settings > Privacy & Security > Local Network, then \
         start the session again. Apple tools such as /usr/bin/curl are exempt, so they can reach \
         the host while llmenv cannot"
    )
}

/// Whether the chain holds a macOS `EHOSTUNREACH` io error. A `ProxyNoted` wrapper keeps its
/// cause out of `source()`, so the walk reads the cause through it.
pub(crate) fn is_host_unreachable(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            return io.raw_os_error() == Some(MACOS_EHOSTUNREACH);
        }
        cause
            .downcast_ref::<crate::proxy_note::ProxyNoted>()
            .is_some_and(|noted| is_host_unreachable(noted.inner()))
    })
}

/// The host without the brackets of an IPv6 literal.
pub(crate) fn bare_host(host: &str) -> &str {
    host.trim_start_matches('[').trim_end_matches(']')
}

/// Whether an IPv4 address is private or link-local.
fn v4_is_local(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

/// Whether a connect to `host` is subject to Local Network privacy: a private or link-local
/// address, a `.local` name, or a name that resolves to one. A public address is not subject to
/// it. A name other than `localhost` is not resolved here, so it counts, and the note says
/// "probably". The doctor check settles the doubt, because it asks `/usr/bin/curl` too.
pub(crate) fn may_be_local(host: &str) -> bool {
    let bare = bare_host(host);
    match bare.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => v4_is_local(ip),
        Ok(IpAddr::V6(ip)) => match ip.to_ipv4_mapped() {
            Some(mapped) => v4_is_local(mapped),
            None => {
                let first = ip.segments()[0];
                // fc00::/7 is unique-local, and fe80::/10 is link-local.
                (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
            }
        },
        Err(_) => {
            let name = bare.trim_end_matches('.').to_ascii_lowercase();
            name != "localhost" && !name.ends_with(".localhost")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unreachable_error() -> anyhow::Error {
        anyhow::Error::new(std::io::Error::from_raw_os_error(MACOS_EHOSTUNREACH))
            .context("tcp connect error")
            .context("POST http://host:9092/mcp for MCP initialize")
    }

    #[test]
    fn a_macos_ehostunreach_to_a_private_address_gets_the_note() {
        let note = note_for(
            &unreachable_error(),
            Some("192.168.1.20"),
            true,
            Some("iTerm.app"),
        );
        let text = note.unwrap_or_default();
        assert!(text.contains("Local Network"), "{text}");
        assert!(text.contains("192.168.1.20"), "{text}");
        assert!(text.contains("iTerm.app"), "{text}");
        assert!(text.contains("/usr/bin/curl"), "{text}");
    }

    #[test]
    fn a_local_name_and_a_link_local_address_get_the_note() {
        for host in [
            "still.local",
            "STILL.LOCAL.",
            "169.254.3.4",
            "fe80::1",
            "fd00::5",
            "[fd00::5]",
        ] {
            assert!(
                note_for(&unreachable_error(), Some(host), true, None).is_some(),
                "{host}"
            );
        }
    }

    #[test]
    fn a_public_address_and_loopback_get_no_note() {
        for host in [
            "8.8.8.8",
            "2001:4860:4860::8888",
            "127.0.0.1",
            "::1",
            "localhost",
        ] {
            assert!(
                note_for(&unreachable_error(), Some(host), true, None).is_none(),
                "{host}"
            );
        }
    }

    #[test]
    fn another_platform_or_another_error_gets_no_note() {
        assert!(note_for(&unreachable_error(), Some("10.0.0.2"), false, None).is_none());
        let refused = anyhow::Error::new(std::io::Error::from_raw_os_error(61)).context("connect");
        assert!(note_for(&refused, Some("10.0.0.2"), true, None).is_none());
        assert!(note_for(&unreachable_error(), None, true, None).is_none());
    }

    #[test]
    fn the_note_keeps_the_cause_through_a_proxy_note_wrapper() {
        let wrapped = crate::proxy_note::ProxyNoted::new(unreachable_error(), "proxy note");
        assert!(is_host_unreachable(&anyhow::Error::new(wrapped)));
    }

    // The chain of a real reqwest connect failure holds the io error, so the check can read the
    // errno of a failure that this test cannot produce (EHOSTUNREACH needs a macOS privacy block).
    #[tokio::test]
    async fn a_reqwest_connect_failure_exposes_its_errno_in_the_chain() {
        let failure = reqwest::Client::new()
            .get("http://127.0.0.1:1/")
            .send()
            .await
            .map_err(reqwest::Error::without_url);
        let error = anyhow::Error::new(failure.err().unwrap_or_else(|| unreachable!()));
        let errno = error
            .chain()
            .find_map(|cause| cause.downcast_ref::<std::io::Error>())
            .and_then(std::io::Error::raw_os_error);
        assert!(errno.is_some(), "{error:#}");
    }

    #[test]
    fn an_ipv4_mapped_ipv6_address_follows_its_ipv4_range() {
        assert!(may_be_local("::ffff:192.168.1.20"));
        assert!(!may_be_local("::ffff:8.8.8.8"));
    }

    proptest::proptest! {
        // The ranges come from RFC 4193 (fc00::/7) and RFC 4291 (fe80::/10), not from the code.
        #[test]
        fn an_ipv6_literal_is_local_in_the_two_rfc_ranges_only(segments in proptest::array::uniform8(0u16..)) {
            let ip = std::net::Ipv6Addr::from(segments);
            proptest::prop_assume!(ip.to_ipv4_mapped().is_none());
            let first = segments[0];
            let expected = (0xfc00..=0xfdff).contains(&first) || (0xfe80..=0xfebf).contains(&first);
            proptest::prop_assert_eq!(may_be_local(&ip.to_string()), expected);
        }
    }

    #[test]
    fn a_name_without_the_terminal_still_names_the_app_to_fix() {
        let text = note_text("still.local", None);
        assert!(text.contains("the app that started this session"), "{text}");
    }
}
