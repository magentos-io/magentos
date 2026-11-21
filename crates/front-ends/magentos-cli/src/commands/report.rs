//! `magentos report` implementation.

use clap::Args as ClapArgs;
use magentos_contracts::InterventionReportQuery;

use crate::{client::ApiClient, error::CliError};

/// Arguments for the interventions report (operator token required).
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Days covered, ending today, 1 to 90.
    #[arg(long)]
    days: Option<u32>,
}

/// Prints how often the operator stepped in, per day and per kind, against
/// the changes merged.
pub(crate) async fn run(client: &ApiClient, args: Args) -> Result<(), CliError> {
    let report = client
        .api()
        .intervention_report(&InterventionReportQuery { days: args.days })
        .await?;
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}
