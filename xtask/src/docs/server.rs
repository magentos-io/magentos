//! `cargo xtask docs serve`: the explorer, on loopback, rebuilt from the
//! working tree whenever a file it reads changes.
//!
//! The server is read-only and its routes are a fixed table: no request path
//! is ever turned into a file name, so nothing outside the viewer's three
//! files can be read. It answers only to a `Host` that names it, which keeps a
//! web page on another origin from reading the model through a rebinding of
//! its DNS name.

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::Duration,
};

use super::{
    build_model,
    bundle::VIEWER_DIR,
    export::{self, Format},
    fingerprint,
    model::Model,
};

/// The most of a request this server reads. The requests it understands are a
/// line and a few headers.
const MAX_REQUEST: usize = 8 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// What the page may load: itself, and nothing else.
const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
     connect-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// A model, and its JSON, as of one fingerprint.
struct Snapshot {
    model: Model,
    json: String,
}

struct State {
    root: PathBuf,
    port: u16,
    snapshot: Mutex<Option<Arc<Snapshot>>>,
}

impl State {
    /// The model of the tree as it is now: the last one when no input changed.
    fn current(&self) -> Arc<Snapshot> {
        let fingerprint = fingerprint::of(&self.root);
        let mut slot = self.snapshot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(snapshot) = slot.as_ref().filter(|s| s.model.fingerprint == fingerprint) {
            return Arc::clone(snapshot);
        }
        let model = build_model(&self.root);
        let json = serde_json::to_string(&model)
            .unwrap_or_else(|error| format!("{{\"error\":\"cannot write the model: {error}\"}}"));
        let snapshot = Arc::new(Snapshot { model, json });
        *slot = Some(Arc::clone(&snapshot));
        snapshot
    }
}

/// Binds the loopback address. Port 0 lets the system choose.
pub fn bind(port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind(("127.0.0.1", port))
}

/// Answers requests on `listener` until the process ends.
pub fn run(listener: &TcpListener, root: PathBuf) -> std::io::Result<()> {
    let state = Arc::new(State {
        root,
        port: listener.local_addr()?.port(),
        snapshot: Mutex::new(None),
    });
    for stream in listener.incoming().filter_map(Result::ok) {
        let state = Arc::clone(&state);
        thread::spawn(move || handle(stream, &state));
    }
    Ok(())
}

struct Request {
    method: String,
    /// Without the query.
    path: String,
    host: Option<String>,
}

struct Response {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
    /// Whether it is a page, which carries the content security policy.
    page: bool,
    allow: Option<&'static str>,
}

impl Response {
    fn new(status: u16, content_type: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type,
            body: body.into(),
            page: false,
            allow: None,
        }
    }

    fn text(status: u16, message: &str) -> Self {
        Self::new(status, "text/plain; charset=utf-8", format!("{message}\n"))
    }
}

fn handle(mut stream: TcpStream, state: &State) {
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let (response, head) = match read_request(&mut stream) {
        Some(request) => (respond(state, &request), request.method == "HEAD"),
        None => (Response::text(400, "bad request"), false),
    };
    let _ = write_response(&mut stream, &response, head);
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buffer.windows(4).any(|window| window == b"\r\n\r\n") {
        if buffer.len() > MAX_REQUEST {
            return None;
        }
        let read = stream.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    let text = String::from_utf8_lossy(&buffer);
    let mut lines = text.split("\r\n");
    let mut request_line = lines.next()?.split_whitespace();
    let method = request_line.next()?.to_owned();
    let target = request_line.next()?;
    let path = target
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_owned();
    let host = lines.take_while(|line| !line.is_empty()).find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("host")
            .then(|| value.trim().to_owned())
    });
    Some(Request { method, path, host })
}

fn write_response(stream: &mut TcpStream, response: &Response, head: bool) -> std::io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Internal Server Error",
    };
    let mut header = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n\
         Connection: close\r\n",
        response.status,
        response.content_type,
        response.body.len()
    );
    if response.page {
        header.push_str(&format!(
            "Content-Security-Policy: {CONTENT_SECURITY_POLICY}\r\n"
        ));
    }
    if let Some(allow) = response.allow {
        header.push_str(&format!("Allow: {allow}\r\n"));
    }
    header.push_str("\r\n");
    stream.write_all(header.as_bytes())?;
    if !head {
        stream.write_all(&response.body)?;
    }
    stream.flush()
}

fn respond(state: &State, request: &Request) -> Response {
    let allowed = [
        format!("127.0.0.1:{}", state.port),
        format!("localhost:{}", state.port),
    ];
    if !request
        .host
        .as_ref()
        .is_some_and(|host| allowed.contains(host))
    {
        return Response::text(403, "this server answers only to 127.0.0.1 and localhost");
    }
    if request.method != "GET" && request.method != "HEAD" {
        let mut response = Response::text(405, "this server is read-only");
        response.allow = Some("GET, HEAD");
        return response;
    }
    match request.path.as_str() {
        "/" | "/index.html" => viewer_file(state, "viewer.html", "text/html; charset=utf-8", true),
        "/viewer.css" => viewer_file(state, "viewer.css", "text/css; charset=utf-8", false),
        "/viewer.js" => viewer_file(state, "viewer.js", "text/javascript; charset=utf-8", false),
        "/api/version" => Response::new(
            200,
            "application/json",
            format!("{{\"fingerprint\":\"{}\"}}", fingerprint::of(&state.root)),
        ),
        "/api/model" => Response::new(200, "application/json", state.current().json.clone()),
        path => path
            .strip_prefix("/graph/")
            .and_then(|name| name.rsplit_once('.'))
            .and_then(|(view, extension)| {
                let format = Format::from_extension(extension)?;
                export::diagram(&state.current().model, view, format)
            })
            .map_or_else(
                || Response::text(404, "not found"),
                |text| Response::new(200, "text/plain; charset=utf-8", text),
            ),
    }
}

/// One of the viewer's three files, read from disk so that editing it shows on reload.
fn viewer_file(state: &State, name: &str, content_type: &'static str, page: bool) -> Response {
    match std::fs::read(state.root.join(VIEWER_DIR).join(name)) {
        Ok(body) => {
            let mut response = Response::new(200, content_type, body);
            response.page = page;
            response
        }
        Err(error) => Response::text(500, &format!("cannot read {VIEWER_DIR}/{name}: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    /// Starts a server on a free port, over the real working tree.
    fn start() -> u16 {
        let listener = bind(0).expect("loopback binds");
        let port = listener.local_addr().unwrap().port();
        let root = crate::workspace_root();
        thread::spawn(move || {
            let _ = run(&listener, root);
        });
        port
    }

    struct Reply {
        status: u16,
        headers: String,
        body: String,
    }

    fn ask(port: u16, method: &str, target: &str, host: Option<&str>) -> Reply {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let host = host.map_or_else(String::new, |host| format!("Host: {host}\r\n"));
        write!(
            stream,
            "{method} {target} HTTP/1.1\r\n{host}Connection: close\r\n\r\n"
        )
        .unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        let raw = String::from_utf8_lossy(&raw).into_owned();
        let (headers, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
        let status = headers.split_whitespace().nth(1).unwrap().parse().unwrap();
        Reply {
            status,
            headers: headers.to_owned(),
            body: body.to_owned(),
        }
    }

    fn get(port: u16, target: &str) -> Reply {
        ask(port, "GET", target, Some(&format!("127.0.0.1:{port}")))
    }

    #[test]
    fn serves_the_viewer_with_a_policy_that_allows_only_itself() {
        let port = start();
        let page = get(port, "/");
        assert_eq!(page.status, 200);
        assert!(page.headers.contains("text/html"));
        assert!(
            page.headers
                .contains("Content-Security-Policy: default-src 'none'")
        );
        assert!(page.headers.contains("X-Content-Type-Options: nosniff"));
        assert!(page.body.contains("viewer.js"));
        assert!(get(port, "/viewer.js").headers.contains("text/javascript"));
        assert!(get(port, "/viewer.css").headers.contains("text/css"));
        // The file's own page route is the same page.
        assert_eq!(get(port, "/index.html").body, page.body);
    }

    #[test]
    fn serves_the_model_and_its_fingerprint() {
        let port = start();
        let version: Value = serde_json::from_str(&get(port, "/api/version").body).unwrap();
        assert_eq!(version["fingerprint"].as_str().unwrap().len(), 16);
        let reply = get(port, "/api/model?cache=1");
        assert_eq!(reply.status, 200);
        assert!(reply.headers.contains("application/json"));
        assert!(reply.headers.contains("Cache-Control: no-store"));
        let model: Value = serde_json::from_str(&reply.body).unwrap();
        assert_eq!(model["version"], 1);
        let views: Vec<_> = model["views"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["id"].as_str().unwrap())
            .collect();
        assert_eq!(views, ["crates", "runtime", "events", "api"]);
        assert!(model["nodes"].as_array().unwrap().len() > 100);
        assert_eq!(model["fingerprint"].as_str().unwrap().len(), 16);
    }

    #[test]
    fn exports_the_laned_views_as_diagrams() {
        let port = start();
        let mermaid = get(port, "/graph/crates.mmd");
        assert_eq!(mermaid.status, 200);
        assert!(mermaid.body.starts_with("%% Crates\nflowchart TD"));
        assert!(mermaid.body.contains("magentos-api"));
        let dot = get(port, "/graph/runtime.dot");
        assert_eq!(dot.status, 200);
        assert!(dot.body.starts_with("digraph \"runtime\""));
        // A list view has no diagram, and nothing else is a view.
        assert_eq!(get(port, "/graph/api.mmd").status, 404);
        assert_eq!(get(port, "/graph/nope.mmd").status, 404);
        assert_eq!(get(port, "/graph/crates.svg").status, 404);
    }

    #[test]
    fn is_read_only() {
        let port = start();
        let host = format!("127.0.0.1:{port}");
        for method in ["POST", "PUT", "DELETE", "PATCH"] {
            let reply = ask(port, method, "/api/model", Some(&host));
            assert_eq!(reply.status, 405, "{method}");
            assert!(reply.headers.contains("Allow: GET, HEAD"));
        }
        let head = ask(port, "HEAD", "/", Some(&host));
        assert_eq!(head.status, 200);
        assert!(head.headers.contains("Content-Length:"));
        assert!(head.body.is_empty());
    }

    #[test]
    fn never_turns_a_request_path_into_a_file() {
        let port = start();
        for target in [
            "/nope",
            "/../Cargo.toml",
            "/..%2f..%2fCargo.toml",
            "/viewer.js/../../../../Cargo.toml",
            "/docs/architecture/annotations.toml",
            "/graph/..%2f..%2fCargo.toml",
            "//etc/passwd",
        ] {
            assert_eq!(get(port, target).status, 404, "{target}");
        }
    }

    #[test]
    fn answers_only_to_a_host_that_names_it() {
        let port = start();
        for host in [
            None,
            Some("evil.example"),
            Some("127.0.0.1:1"),
            Some("localhost"),
        ] {
            assert_eq!(ask(port, "GET", "/api/model", host).status, 403, "{host:?}");
        }
        assert_eq!(
            ask(
                port,
                "GET",
                "/api/version",
                Some(&format!("localhost:{port}"))
            )
            .status,
            200
        );
    }

    #[test]
    fn a_request_that_never_ends_is_refused() {
        let port = start();
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let junk = vec![b'a'; MAX_REQUEST + 2048];
        let _ = stream.write_all(&junk);
        let mut raw = String::new();
        let _ = stream.read_to_string(&mut raw);
        assert!(
            raw.starts_with("HTTP/1.1 400"),
            "{}",
            &raw[..raw.len().min(40)]
        );
    }
}
