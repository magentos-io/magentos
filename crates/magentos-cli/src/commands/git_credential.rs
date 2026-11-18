//! `magentos git-credential`: the Git credential helper `agents enroll`
//! configures for the Magentos Git proxy. Git runs it as
//! `magentos git-credential get` and reads the agent token from what it
//! prints, so the token never lands in `.git/config`.

use std::{
    io::{self, BufRead, Write},
    path::Path,
};

use clap::Args as ClapArgs;

use crate::{
    error::CliError,
    workspace::{TOKEN_VARIABLE, env_variable},
};

/// Arguments Git passes to a credential helper.
#[derive(ClapArgs)]
pub(crate) struct Args {
    /// `get`, `store`, or `erase`. Only `get` answers; the token is never
    /// stored by Git.
    operation: String,
}

/// Answers Git with the agent token of `MAGENTOS_TOKEN`, or of `.env` in the
/// working copy, as the password.
pub(crate) fn run(args: Args) -> Result<(), CliError> {
    // Git describes the request on standard input; it must be read whole.
    let _request = io::stdin()
        .lock()
        .lines()
        .map_while(Result::ok)
        .take_while(|line| !line.is_empty())
        .count();
    if args.operation != "get" {
        return Ok(());
    }
    let Some(token) = token(Path::new("."))? else {
        // Nothing printed: Git tries its next helper, or fails.
        return Ok(());
    };
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{}", answer(&token))?;
    Ok(())
}

fn token(dir: &Path) -> Result<Option<String>, CliError> {
    if let Ok(token) = std::env::var(TOKEN_VARIABLE)
        && !token.trim().is_empty()
    {
        return Ok(Some(token.trim().to_owned()));
    }
    Ok(env_variable(&dir.join(".env"), TOKEN_VARIABLE)?.filter(|token| !token.is_empty()))
}

fn answer(token: &str) -> String {
    format!("username=magentos\npassword={token}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_is_the_password() {
        assert_eq!(answer("mag_abc"), "username=magentos\npassword=mag_abc\n");
    }
}
