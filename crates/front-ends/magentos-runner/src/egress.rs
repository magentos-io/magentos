//! The egress proxy: the only way a sandbox reaches the network.
//!
//! A sandbox that holds `io.magentos.exec.network` gets the hosts the grant
//! names, as far as its kit allows them. The runner starts one proxy per
//! sandbox that serves exactly those hosts, and points the package managers
//! at it through `HTTP_PROXY` and `HTTPS_PROXY`. Every request, allowed or
//! refused, is recorded, so a failed `pip install` has a reason.
//!
//! The proxy refuses what it should not serve whatever the allowlist says:
//! a client without the sandbox's random credential, a port other than 80 and
//! 443, and a host that resolves to a private, loopback, or link-local
//! address, so a name cannot lead the sandbox into the host's own network.
//!
//! A proxy is as strong as the sandbox is closed. In a container on a network
//! with no other way out (`--network none` has none, and the proxy is not
//! reachable from it, so a container that may reach hosts is put on the
//! default bridge and told about the proxy), a program that ignores the
//! proxy variables can still go around it. The record shows what went through
//! the proxy; a deployment that needs a hard boundary points
//! `runner.executor.network` at a network that only the proxy leaves.

use std::{
    collections::BTreeSet,
    io,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use rand::RngCore;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};

/// The most a request's head may be.
const MAX_HEAD: usize = 16 * 1024;
/// How long a client has to send its request.
const HEAD_TIMEOUT: Duration = Duration::from_secs(15);

/// One request the proxy served or refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EgressEvent {
    /// The host asked for.
    pub host: String,
    /// The port.
    pub port: u16,
    /// Whether it was served.
    pub allowed: bool,
    /// Why not, when it was refused.
    pub reason: Option<String>,
}

/// A running proxy.
pub struct Egress {
    address: SocketAddr,
    credential: String,
    events: Arc<Mutex<Vec<EgressEvent>>>,
    _stop: oneshot::Sender<()>,
}

impl Egress {
    /// Starts a proxy that serves `allowed`, on a free port of every interface
    /// of the host, so a container can reach it.
    pub async fn start(allowed: BTreeSet<String>) -> io::Result<Self> {
        let listener = TcpListener::bind(("0.0.0.0", 0)).await?;
        let address = listener.local_addr()?;
        let mut random = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut random);
        let credential = random
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let events = Arc::new(Mutex::new(Vec::new()));
        let (stop, stopped) = oneshot::channel::<()>();
        let allowed = Arc::new(allowed);
        let expected = format!(
            "Basic {}",
            STANDARD.encode(format!("magentos:{credential}"))
        );
        let seen = events.clone();
        tokio::spawn(async move {
            tokio::pin!(stopped);
            loop {
                tokio::select! {
                    _ = &mut stopped => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { continue };
                        let (allowed, expected, seen) =
                            (allowed.clone(), expected.clone(), seen.clone());
                        tokio::spawn(async move {
                            let _ = serve(stream, &allowed, &expected, &seen).await;
                        });
                    }
                }
            }
        });
        Ok(Self {
            address,
            credential,
            events,
            _stop: stop,
        })
    }

    /// The port it listens on.
    pub fn port(&self) -> u16 {
        self.address.port()
    }

    /// The variables that point a program at the proxy, as seen from where
    /// the program runs: `host` is the proxy's name there.
    pub fn environment(&self, host: &str) -> Vec<(String, String)> {
        let url = format!("http://magentos:{}@{host}:{}", self.credential, self.port());
        let mut variables = Vec::new();
        for name in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
            variables.push((name.to_owned(), url.clone()));
        }
        for name in ["NO_PROXY", "no_proxy"] {
            variables.push((name.to_owned(), "localhost,127.0.0.1".to_owned()));
        }
        variables
    }

    /// The credential, which a redactor must keep out of output.
    pub fn credential(&self) -> &str {
        &self.credential
    }

    /// Every request so far.
    pub fn events(&self) -> Vec<EgressEvent> {
        self.events
            .lock()
            .expect("the event list is never held across a panic")
            .clone()
    }
}

fn record(events: &Mutex<Vec<EgressEvent>>, event: EgressEvent) {
    let mut events = events
        .lock()
        .expect("the event list is never held across a panic");
    if events.len() < 10_000 {
        events.push(event);
    }
}

async fn read_head(stream: &mut TcpStream) -> io::Result<(Vec<u8>, Vec<u8>)> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 2048];
    loop {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            let rest = buffer.split_off(end + 4);
            return Ok((buffer, rest));
        }
        if buffer.len() > MAX_HEAD {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
}

async fn refuse(stream: &mut TcpStream, status: &str) {
    let body = format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
    let _ = stream.write_all(body.as_bytes()).await;
}

async fn serve(
    mut client: TcpStream,
    allowed: &BTreeSet<String>,
    expected: &str,
    events: &Mutex<Vec<EgressEvent>>,
) -> io::Result<()> {
    let (head, rest) = match tokio::time::timeout(HEAD_TIMEOUT, read_head(&mut client)).await {
        Ok(Ok(head)) => head,
        _ => {
            refuse(&mut client, "400 Bad Request").await;
            return Ok(());
        }
    };
    let text = String::from_utf8_lossy(&head).into_owned();
    let mut lines = text.split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let mut words = request_line.split_whitespace();
    let (Some(method), Some(target), Some(_version)) = (words.next(), words.next(), words.next())
    else {
        refuse(&mut client, "400 Bad Request").await;
        return Ok(());
    };
    let authorised = lines.clone().any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.eq_ignore_ascii_case("proxy-authorization") && value.trim() == expected
        })
    });
    let (host, port, tunnel) = if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = target
            .rsplit_once(':')
            .and_then(|(host, port)| Some((host, port.parse::<u16>().ok()?)))
            .unwrap_or((target, 443));
        (host.to_ascii_lowercase(), port, true)
    } else if let Some(without) = target.strip_prefix("http://") {
        let authority = without.split('/').next().unwrap_or_default();
        let (host, port) = authority
            .rsplit_once(':')
            .and_then(|(host, port)| Some((host, port.parse::<u16>().ok()?)))
            .unwrap_or((authority, 80));
        (host.to_ascii_lowercase(), port, false)
    } else {
        refuse(&mut client, "400 Bad Request").await;
        return Ok(());
    };
    let refused = |reason: &str| EgressEvent {
        host: host.clone(),
        port,
        allowed: false,
        reason: Some(reason.to_owned()),
    };
    if !authorised {
        record(events, refused("the proxy credential is missing"));
        refuse(&mut client, "407 Proxy Authentication Required").await;
        return Ok(());
    }
    if !allowed.contains(&host) {
        record(events, refused("the host is not allowed here"));
        refuse(&mut client, "403 Forbidden").await;
        return Ok(());
    }
    if port != 443 && port != 80 {
        record(events, refused("only ports 80 and 443 are served"));
        refuse(&mut client, "403 Forbidden").await;
        return Ok(());
    }
    let mut upstream = match connect_public(&host, port).await {
        Ok(upstream) => upstream,
        Err(reason) => {
            record(events, refused(&reason));
            refuse(&mut client, "502 Bad Gateway").await;
            return Ok(());
        }
    };
    record(
        events,
        EgressEvent {
            host: host.clone(),
            port,
            allowed: true,
            reason: None,
        },
    );
    if tunnel {
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await?;
        if !rest.is_empty() {
            upstream.write_all(&rest).await?;
        }
    } else {
        // An absolute-form request becomes an origin-form one, without the
        // proxy's credential, and the connection is not reused.
        let path = target
            .strip_prefix("http://")
            .and_then(|without| without.find('/').map(|index| &without[index..]))
            .unwrap_or("/");
        let mut forwarded = format!("{method} {path} HTTP/1.1\r\n");
        for line in lines {
            let name = line.split_once(':').map_or("", |(name, _)| name);
            if line.is_empty()
                || name.eq_ignore_ascii_case("proxy-authorization")
                || name.eq_ignore_ascii_case("proxy-connection")
                || name.eq_ignore_ascii_case("connection")
            {
                continue;
            }
            forwarded.push_str(line);
            forwarded.push_str("\r\n");
        }
        forwarded.push_str("Connection: close\r\n\r\n");
        upstream.write_all(forwarded.as_bytes()).await?;
        if !rest.is_empty() {
            upstream.write_all(&rest).await?;
        }
    }
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    Ok(())
}

/// Connects to `host`, only through addresses that are not the host's own
/// network.
async fn connect_public(host: &str, port: u16) -> Result<TcpStream, String> {
    let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|error| format!("cannot resolve {host}: {error}"))?
        .collect();
    if addresses.is_empty() {
        return Err(format!("{host} has no address"));
    }
    if let Some(private) = addresses
        .iter()
        .find(|address| !magentos_domain::ip_is_public(address.ip()))
    {
        return Err(format!(
            "{host} resolves to {}, which is not a public address",
            describe(private.ip())
        ));
    }
    let mut last = String::new();
    for address in addresses {
        match tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(address)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(error)) => last = error.to_string(),
            Err(_) => last = "timed out".into(),
        }
    }
    Err(format!("cannot connect to {host}: {last}"))
}

fn describe(address: IpAddr) -> String {
    address.to_string()
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncReadExt;

    use super::*;

    async fn ask(egress: &Egress, request: String) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", egress.port()))
            .await
            .unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer).await;
        answer
    }

    fn authorization(egress: &Egress) -> String {
        format!(
            "Proxy-Authorization: Basic {}\r\n",
            STANDARD.encode(format!("magentos:{}", egress.credential()))
        )
    }

    #[tokio::test]
    async fn a_request_without_the_credential_is_refused() {
        let egress = Egress::start(["pypi.org".to_owned()].into()).await.unwrap();

        let answer = ask(&egress, "CONNECT pypi.org:443 HTTP/1.1\r\n\r\n".to_owned()).await;

        assert!(answer.starts_with("HTTP/1.1 407"), "{answer}");
        assert!(!egress.events()[0].allowed);
    }

    #[tokio::test]
    async fn a_host_that_is_not_allowed_is_refused_and_recorded() {
        let egress = Egress::start(["pypi.org".to_owned()].into()).await.unwrap();
        let credential = authorization(&egress);

        let answer = ask(
            &egress,
            format!("CONNECT evil.example:443 HTTP/1.1\r\n{credential}\r\n"),
        )
        .await;

        assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
        let events = egress.events();
        assert_eq!(events[0].host, "evil.example");
        assert!(!events[0].allowed);
        assert!(events[0].reason.as_deref().unwrap().contains("not allowed"));
    }

    #[tokio::test]
    async fn only_ports_80_and_443_are_served() {
        let egress = Egress::start(["pypi.org".to_owned()].into()).await.unwrap();
        let credential = authorization(&egress);

        let answer = ask(
            &egress,
            format!("CONNECT pypi.org:22 HTTP/1.1\r\n{credential}\r\n"),
        )
        .await;

        assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    }

    #[tokio::test]
    async fn an_allowed_name_that_resolves_to_a_private_address_is_refused() {
        let egress = Egress::start(["localhost".to_owned()].into())
            .await
            .unwrap();
        let credential = authorization(&egress);

        let answer = ask(
            &egress,
            format!("CONNECT localhost:443 HTTP/1.1\r\n{credential}\r\n"),
        )
        .await;

        assert!(answer.starts_with("HTTP/1.1 502"), "{answer}");
        assert!(
            egress.events()[0]
                .reason
                .as_deref()
                .unwrap()
                .contains("not a public address")
        );
    }

    #[tokio::test]
    async fn a_malformed_request_is_a_bad_request_and_the_environment_carries_the_credential() {
        let egress = Egress::start(BTreeSet::new()).await.unwrap();

        assert!(
            ask(&egress, "nonsense\r\n\r\n".to_owned())
                .await
                .starts_with("HTTP/1.1 400")
        );
        let variables = egress.environment("host.docker.internal");
        let url = &variables
            .iter()
            .find(|(name, _)| name == "HTTPS_PROXY")
            .unwrap()
            .1;
        assert!(url.contains(egress.credential()));
        assert!(url.ends_with(&format!("host.docker.internal:{}", egress.port())));
    }
}
