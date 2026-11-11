//! Two `magentos-mcp` processes, each with its own agent token, driven over
//! stdio against the real API running in-process on a random port. The
//! scenarios themselves live in `suite`, which `tests/http.rs` also runs.

mod suite;

use std::process::Stdio;

use suite::{OPERATOR_TOKEN, Transport};
use tokio::process::Command;

/// The transport every scenario of `suite` runs over in this test binary.
const TRANSPORT: Transport = Transport::Stdio;

#[tokio::test]
async fn the_server_refuses_to_start_with_the_operator_token() {
    let output = Command::new(env!("CARGO_BIN_EXE_magentos-mcp"))
        .env("MAGENTOS_API_URL", "http://127.0.0.1:9")
        .env("MAGENTOS_TOKEN", OPERATOR_TOKEN)
        .env_remove("RUST_LOG")
        .stdin(Stdio::null())
        .output()
        .await
        .unwrap();

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty(), "nothing but protocol on stdout");
    assert!(stderr.contains("agent token"), "{stderr}");
    assert!(!stderr.contains(OPERATOR_TOKEN), "{stderr}");
}
