//! Validation of provider `base_url` settings.
//!
//! A `base_url` makes the control plane send authenticated requests to a host
//! chosen by the connection owner, so it is a server-side request forgery
//! surface. These checks run when a connection is registered; callers that
//! contact the host must repeat them (and resolve DNS) at request time.

use std::net::{Ipv4Addr, Ipv6Addr};

use url::{Host, Url};

use crate::ConnectionProviderError;

/// Controls which hosts a provider `base_url` may name.
///
/// The default is strict: HTTPS to a publicly routable host. Development and
/// tests can allow loopback and private hosts over HTTP explicitly.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BaseUrlPolicy {
    /// Accept `http` and loopback, private, and link-local hosts.
    pub allow_private_hosts: bool,
}

/// Parses and validates a provider `base_url`.
pub fn validate_base_url(
    value: &str,
    policy: BaseUrlPolicy,
) -> Result<Url, ConnectionProviderError> {
    let url = Url::parse(value).map_err(|_| invalid("must be an absolute URL"))?;

    match url.scheme() {
        "https" => {}
        "http" if policy.allow_private_hosts => {}
        _ => return Err(invalid("must use https")),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid("must not embed credentials"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(invalid("must not include a query or fragment"));
    }
    let host = url.host().ok_or_else(|| invalid("must include a host"))?;
    if !policy.allow_private_hosts && !host_is_public(&host) {
        return Err(invalid("must name a publicly routable host"));
    }

    Ok(url)
}

fn invalid(reason: &'static str) -> ConnectionProviderError {
    ConnectionProviderError::InvalidBaseUrl(reason)
}

/// Reports whether a host is a name or address reachable on the public internet.
pub fn host_is_public(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(name) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            !(name == "localhost"
                || name.ends_with(".localhost")
                || name.ends_with(".local")
                || name.ends_with(".internal"))
        }
        Host::Ipv4(address) => ipv4_is_public(*address),
        Host::Ipv6(address) => ipv6_is_public(*address),
    }
}

/// Reports whether an IP address is publicly routable.
pub fn ip_is_public(address: std::net::IpAddr) -> bool {
    match address {
        std::net::IpAddr::V4(address) => ipv4_is_public(address),
        std::net::IpAddr::V6(address) => ipv6_is_public(address),
    }
}

fn ipv4_is_public(address: Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();
    let shared_address_space = first == 100 && (64..=127).contains(&second);
    !(address.is_unspecified()
        || address.is_loopback()
        || address.is_private()
        || address.is_link_local()
        || address.is_broadcast()
        || address.is_multicast()
        || address.is_documentation()
        || shared_address_space
        || first == 0
        || first >= 240)
}

fn ipv6_is_public(address: Ipv6Addr) -> bool {
    if let Some(mapped) = address.to_ipv4_mapped() {
        return ipv4_is_public(mapped);
    }
    !(address.is_unspecified()
        || address.is_loopback()
        || address.is_multicast()
        || address.is_unique_local()
        || address.is_unicast_link_local())
}

#[cfg(test)]
mod tests {
    use super::{BaseUrlPolicy, validate_base_url};
    use crate::ConnectionProviderError;

    const STRICT: BaseUrlPolicy = BaseUrlPolicy {
        allow_private_hosts: false,
    };
    const DEV: BaseUrlPolicy = BaseUrlPolicy {
        allow_private_hosts: true,
    };

    #[test]
    fn public_https_hosts_are_accepted() {
        for value in [
            "https://api.github.com",
            "https://example.atlassian.net/",
            "https://gitlab.example.com/api/v4",
            "https://8.8.8.8",
        ] {
            assert!(validate_base_url(value, STRICT).is_ok(), "{value}");
        }
    }

    #[test]
    fn non_https_and_malformed_urls_are_rejected() {
        for value in [
            "http://api.github.com",
            "ftp://example.com",
            "api.github.com",
            "",
        ] {
            assert!(
                matches!(
                    validate_base_url(value, STRICT),
                    Err(ConnectionProviderError::InvalidBaseUrl(_))
                ),
                "{value}"
            );
        }
    }

    #[test]
    fn private_loopback_and_metadata_hosts_are_rejected() {
        for value in [
            "https://localhost",
            "https://app.localhost",
            "https://printer.local",
            "https://db.internal",
            "https://127.0.0.1",
            "https://10.0.0.5",
            "https://172.16.0.1",
            "https://192.168.1.1",
            "https://169.254.169.254",
            "https://100.64.0.1",
            "https://0.0.0.0",
            "https://[::1]",
            "https://[fd00::1]",
            "https://[fe80::1]",
            "https://[::ffff:127.0.0.1]",
            "https://[::ffff:169.254.169.254]",
        ] {
            assert!(
                matches!(
                    validate_base_url(value, STRICT),
                    Err(ConnectionProviderError::InvalidBaseUrl(_))
                ),
                "{value}"
            );
        }
    }

    #[test]
    fn credentials_queries_and_fragments_are_rejected() {
        for value in [
            "https://user:pass@example.com",
            "https://user@example.com",
            "https://example.com?x=1",
            "https://example.com#frag",
        ] {
            assert!(validate_base_url(value, STRICT).is_err(), "{value}");
        }
    }

    #[test]
    fn the_development_policy_allows_http_and_private_hosts() {
        assert!(validate_base_url("http://127.0.0.1:8080", DEV).is_ok());
        assert!(validate_base_url("http://localhost:9000", DEV).is_ok());
        assert!(validate_base_url("ftp://localhost", DEV).is_err());
        assert!(validate_base_url("https://user:pass@localhost", DEV).is_err());
    }
}
