//! Health command implementation.

use crate::{
    client::{ApiClient, ensure_success},
    error::CliError,
};

/// Checks API process liveness.
pub(crate) async fn run(client: &ApiClient) -> Result<(), CliError> {
    let response = client
        .http()
        .get(client.endpoint("healthz")?)
        .send()
        .await?;
    ensure_success(response).await?;
    println!("healthy");
    Ok(())
}
