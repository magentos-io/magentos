//! Selected-user context shared by every command.
//!
//! The selection is a convenience, not a login: the API has no authentication
//! yet, so it only labels audit records and supplies command defaults.

use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::CliError;

/// Environment variable that overrides the stored selection.
pub(crate) const USER_ENV: &str = "MAGENTOS_USER_ID";

#[derive(Deserialize, Serialize)]
struct StoredContext {
    user_id: Uuid,
}

/// Resolves the selected user, preferring the environment over the stored file.
pub(crate) fn selected_user() -> Result<Option<Uuid>, CliError> {
    if let Some(user_id) = env_user(env::var(USER_ENV).ok().as_deref())? {
        return Ok(Some(user_id));
    }
    match context_path(env::var_os("XDG_CONFIG_HOME"), env::var_os("HOME")) {
        Some(path) => read(&path),
        None => Ok(None),
    }
}

/// Stores the selected user for later commands.
pub(crate) fn select_user(user_id: Uuid) -> Result<(), CliError> {
    write(&required_context_path()?, user_id)
}

/// Forgets the stored selection; clearing an empty selection succeeds.
pub(crate) fn clear_user() -> Result<(), CliError> {
    clear(&required_context_path()?)
}

fn required_context_path() -> Result<PathBuf, CliError> {
    context_path(env::var_os("XDG_CONFIG_HOME"), env::var_os("HOME"))
        .ok_or_else(|| CliError::Context("neither XDG_CONFIG_HOME nor HOME is set".to_owned()))
}

fn env_user(value: Option<&str>) -> Result<Option<Uuid>, CliError> {
    match value {
        None | Some("") => Ok(None),
        Some(value) => Uuid::parse_str(value)
            .map(Some)
            .map_err(|_| CliError::Context(format!("{USER_ENV} must be a user UUID"))),
    }
}

fn context_path(xdg_config_home: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let config = xdg_config_home
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            home.filter(|path| !path.is_empty())
                .map(|path| PathBuf::from(path).join(".config"))
        })?;
    Some(config.join("magentos").join("context.json"))
}

fn read(path: &Path) -> Result<Option<Uuid>, CliError> {
    let contents = match fs::read(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let context: StoredContext = serde_json::from_slice(&contents).map_err(|_| {
        CliError::Context(format!(
            "{} is invalid; remove it to continue",
            path.display()
        ))
    })?;
    Ok(Some(context.user_id))
}

fn write(path: &Path, user_id: Uuid) -> Result<(), CliError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_vec(&StoredContext { user_id })?)?;
    Ok(())
}

fn clear(path: &Path) -> Result<(), CliError> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::{env, fs, path::PathBuf};

    use uuid::Uuid;

    use super::{clear, context_path, env_user, read, write};
    use crate::error::CliError;

    fn temporary_path() -> PathBuf {
        env::temp_dir()
            .join(format!("magentos-context-{}", Uuid::new_v4()))
            .join("context.json")
    }

    #[test]
    fn an_empty_environment_value_selects_nobody() {
        assert!(env_user(None).unwrap().is_none());
        assert!(env_user(Some("")).unwrap().is_none());
    }

    #[test]
    fn the_environment_must_hold_a_uuid() {
        let id = Uuid::new_v4();

        assert_eq!(env_user(Some(&id.to_string())).unwrap(), Some(id));
        assert!(matches!(env_user(Some("alice")), Err(CliError::Context(_))));
    }

    #[test]
    fn xdg_config_home_takes_precedence_over_home() {
        assert_eq!(
            context_path(Some("/xdg".into()), Some("/home/me".into())).unwrap(),
            PathBuf::from("/xdg/magentos/context.json")
        );
        assert_eq!(
            context_path(Some("".into()), Some("/home/me".into())).unwrap(),
            PathBuf::from("/home/me/.config/magentos/context.json")
        );
        assert!(context_path(None, None).is_none());
    }

    #[test]
    fn a_selection_survives_until_it_is_cleared() {
        let path = temporary_path();
        let id = Uuid::new_v4();

        assert!(read(&path).unwrap().is_none());
        write(&path, id).unwrap();
        assert_eq!(read(&path).unwrap(), Some(id));
        clear(&path).unwrap();
        assert!(read(&path).unwrap().is_none());
        clear(&path).unwrap();

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_corrupt_file_names_itself() {
        let path = temporary_path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "not json").unwrap();

        let error = read(&path).unwrap_err();

        assert!(error.to_string().contains("context.json"));
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
