//! Doctor's check for macOS Local Network privacy on the memory server connection (#4456).
//!
//! macOS gives `EHOSTUNREACH` to a program without the Local Network permission, but not to Apple
//! tools such as `/usr/bin/curl`. So the check connects like llmenv, and on that error it asks
//! `/usr/bin/curl` to reach the same URL. A host that curl reaches and llmenv does not is the
//! sign of a privacy block.

use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

use super::{CheckLevel, print_check};
use crate::config::Config;
use crate::memory::MemoryEndpoint;
use llmenv_mcp::local_network::{
    MACOS_EHOSTUNREACH, bare_host, is_host_unreachable, may_be_local, note_text,
};

/// The longest wait for a connect, and for curl. A host that does not answer is not a privacy block.
const PROBE_SECS: u64 = 3;

/// Warn when llmenv cannot connect to the memory server and `/usr/bin/curl` can. Prints nothing
/// otherwise: a working connection, another platform, and a failure with another cause are the
/// business of the other checks.
pub(super) fn run_doctor_local_network(
    use_color: bool,
    config: &Config,
    config_dir: &Path,
    active: &crate::scope::ActiveScopes,
) {
    // A memory config that does not resolve is reported by the "ICM server" section.
    let Ok(MemoryEndpoint::Active { url, .. }) =
        crate::memory::memory_url(config, config_dir, active)
    else {
        return;
    };
    let term_program = std::env::var("TERM_PROGRAM").ok();
    let verdict = local_network_verdict(
        &url,
        cfg!(target_os = "macos"),
        term_program.as_deref(),
        own_connect,
        curl_reaches,
    );
    if let Some(verdict) = verdict {
        eprintln!();
        eprintln!("Local Network:");
        print_check(
            verdict,
            &super::super::doctor_pass(use_color),
            &super::super::doctor_warning(use_color),
            &super::super::doctor_info(use_color),
        );
    }
}

/// The verdict for `url`, with the two probes passed in so a test needs no network.
fn local_network_verdict(
    url: &str,
    macos: bool,
    term_program: Option<&str>,
    connect: impl Fn(&str, u16) -> std::io::Result<()>,
    curl: impl Fn(&str) -> bool,
) -> Option<(CheckLevel, String)> {
    if !macos {
        return None;
    }
    let parsed = reqwest::Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    let port = parsed.port_or_known_default()?;
    if !may_be_local(host) {
        return None;
    }
    let refused = connect(host, port).err()?;
    if !is_host_unreachable(&anyhow::Error::new(refused)) || !curl(url) {
        return None;
    }
    Some((
        CheckLevel::Warn,
        format!(
            "llmenv cannot connect to the memory server at {host}:{port} (No route to host), but \
             /usr/bin/curl can. {}",
            note_text(host, term_program)
        ),
    ))
}

/// A TCP connect to each address of `host` in turn, as llmenv makes it. The result is `Ok` when
/// one address connects. A name lookup is not bounded by [`PROBE_SECS`], so a `.local` name can
/// make doctor wait for the resolver. The error is `EHOSTUNREACH` only when every address gave it,
/// so one reachable family of a dual-stack host is not a privacy block.
fn own_connect(host: &str, port: u16) -> std::io::Result<()> {
    let mut unreachable = None;
    let mut other = None;
    for addr in (bare_host(host), port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(PROBE_SECS)) {
            Ok(_stream) => return Ok(()),
            Err(e) if e.raw_os_error() == Some(MACOS_EHOSTUNREACH) => unreachable = Some(e),
            Err(e) => other = other.or(Some(e)),
        }
    }
    Err(other.or(unreachable).unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "the name has no address")
    }))
}

/// The URL for the curl probe, with the user, the password, the query, and the fragment removed.
/// A process list shows the arguments of curl to every local user, and the memory URL can hold a
/// credential. `None` when the URL does not parse.
fn probe_url(url: &str) -> Option<String> {
    let mut parsed = reqwest::Url::parse(url).ok()?;
    parsed.set_username("").ok()?;
    parsed.set_password(None).ok()?;
    parsed.set_query(None);
    parsed.set_fragment(None);
    Some(parsed.to_string())
}

/// Whether `/usr/bin/curl` gets any reply from `url`. An HTTP error status counts, because it
/// proves the connect worked. `-q` comes first so a `.curlrc` cannot change the probe.
fn curl_reaches(url: &str) -> bool {
    let Some(url) = probe_url(url) else {
        return false;
    };
    std::process::Command::new("/usr/bin/curl")
        .args([
            "-q",
            "--silent",
            "--max-time",
            &PROBE_SECS.to_string(),
            "--output",
            "/dev/null",
            &url,
        ])
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unreachable(_: &str, _: u16) -> std::io::Result<()> {
        Err(std::io::Error::from_raw_os_error(65))
    }

    const URL: &str = "http://192.168.1.20:9092/mcp";

    #[test]
    fn the_curl_probe_url_holds_no_credential_query_or_fragment() {
        let url = probe_url("http://bob:s3cret@192.168.1.20:9092/mcp?token=abc#frag");
        assert_eq!(url.as_deref(), Some("http://192.168.1.20:9092/mcp"));
        assert_eq!(probe_url("not a url"), None);
    }

    #[test]
    fn a_block_that_curl_does_not_share_is_a_warning_that_names_the_fix() {
        let (level, text) =
            local_network_verdict(URL, true, Some("iTerm.app"), unreachable, |_| true)
                .unwrap_or((CheckLevel::Pass, String::new()));
        assert_eq!(level, CheckLevel::Warn);
        assert!(text.contains("/usr/bin/curl can"), "{text}");
        assert!(text.contains("Local Network"), "{text}");
        assert!(text.contains("192.168.1.20:9092"), "{text}");
    }

    #[test]
    fn nothing_is_reported_when_curl_fails_too_or_the_connect_works() {
        assert!(local_network_verdict(URL, true, None, unreachable, |_| false).is_none());
        assert!(local_network_verdict(URL, true, None, |_, _| Ok(()), |_| true).is_none());
    }

    #[test]
    fn nothing_is_reported_for_another_platform_error_or_a_public_host() {
        assert!(local_network_verdict(URL, false, None, unreachable, |_| true).is_none());
        let refused = |_: &str, _: u16| Err(std::io::Error::from_raw_os_error(61));
        assert!(local_network_verdict(URL, true, None, refused, |_| true).is_none());
        let public = "http://8.8.8.8:9092/mcp";
        assert!(local_network_verdict(public, true, None, unreachable, |_| true).is_none());
    }
}
