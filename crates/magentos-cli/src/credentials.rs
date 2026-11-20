//! Where `magentos login` keeps what a person signed in with: a session
//! token (`mis_…`), or a token given with `--with-token`.
//!
//! Three stores, read in this order when no `--token` or `MAGENTOS_TOKEN` is
//! given:
//! 1. the working copy's `.magentos/credentials.toml`, nearest first, kept
//!    out of Git through `.git/info/exclude`;
//! 2. `~/.magentos/credentials.toml`;
//! 3. the system keychain, under the service `io.magentos`.
//!
//! The files hold one credential per API URL. On Unix they are created with
//! mode 0600 in a 0700 directory, and one that others may read is refused.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use clap::ValueEnum;
use magentos_client::session::{Session, SessionStore};
use magentos_contracts::SESSION_TOKEN_MARKER;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::CliError;

/// File of a credentials store, relative to its directory's parent.
pub(crate) const CREDENTIALS_FILE: &str = ".magentos/credentials.toml";
/// Keychain service of the credentials.
const KEYCHAIN_SERVICE: &str = "io.magentos";

/// Which store keeps a credential.
#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub(crate) enum StoreKind {
    /// The system keychain: macOS Keychain, Windows Credential Manager, or
    /// the Linux kernel keyring, which forgets on reboot.
    Keychain,
    /// `~/.magentos/credentials.toml`.
    Home,
    /// `.magentos/credentials.toml` of the working copy.
    Project,
}

impl StoreKind {
    /// Where `magentos login` keeps credentials unless told otherwise: the
    /// keychain where it lasts, the home file elsewhere.
    pub(crate) fn default_for_platform() -> Self {
        if cfg!(any(target_os = "macos", target_os = "windows")) {
            Self::Keychain
        } else {
            Self::Home
        }
    }
}

/// One store of credentials.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Store {
    /// The system keychain.
    Keychain,
    /// A credentials file; `project` when it belongs to a working copy.
    File { path: PathBuf, project: bool },
}

#[derive(Default, Deserialize, Serialize)]
struct CredentialsFile {
    #[serde(default)]
    credentials: Vec<Entry>,
}

#[derive(Deserialize, Serialize)]
struct Entry {
    api_url: String,
    credential: String,
}

/// The key of an API in a store: its URL, ending in `/`.
fn key(api_url: &Url) -> String {
    let mut key = api_url.to_string();
    if !key.ends_with('/') {
        key.push('/');
    }
    key
}

impl Store {
    /// The store of `kind`, seen from `dir`.
    pub(crate) fn of_kind(kind: StoreKind, dir: &Path) -> Result<Self, CliError> {
        match kind {
            StoreKind::Keychain => Ok(Self::Keychain),
            StoreKind::Home => Self::home(),
            StoreKind::Project => Ok(Self::File {
                path: project_root(dir).join(CREDENTIALS_FILE),
                project: true,
            }),
        }
    }

    fn home() -> Result<Self, CliError> {
        let home = std::env::home_dir()
            .ok_or_else(|| CliError::Context("the home directory is unknown".to_owned()))?;
        Ok(Self::File {
            path: home.join(CREDENTIALS_FILE),
            project: false,
        })
    }

    /// The stores to read, in order, seen from `dir`.
    pub(crate) fn search_order(dir: &Path) -> Vec<Self> {
        let mut stores: Vec<Self> = dir
            .ancestors()
            .map(|ancestor| ancestor.join(CREDENTIALS_FILE))
            .filter(|path| path.is_file())
            .take(1)
            .map(|path| Self::File {
                path,
                project: true,
            })
            .collect();
        if let Ok(home) = Self::home()
            && !stores.contains(&home)
        {
            stores.push(home);
        }
        stores.push(Self::Keychain);
        stores
    }

    /// Says where the store is.
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Keychain => "the system keychain".to_owned(),
            Self::File { path, .. } => path.display().to_string(),
        }
    }

    /// The credential kept for `api_url`, if any.
    pub(crate) fn load(&self, api_url: &Url) -> Result<Option<String>, CliError> {
        match self {
            Self::Keychain => match keychain_entry(api_url)?.get_password() {
                Ok(credential) => Ok(Some(credential)),
                Err(keyring::Error::NoEntry) => Ok(None),
                // A machine without a keychain service keeps nothing there.
                Err(keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_)) => {
                    Ok(None)
                }
                Err(error) => Err(keychain_error(error)),
            },
            Self::File { path, .. } => Ok(read_file(path)?
                .credentials
                .into_iter()
                .find(|entry| entry.api_url == key(api_url))
                .map(|entry| entry.credential)),
        }
    }

    /// Keeps `credential` for `api_url`, replacing what was kept.
    pub(crate) fn save(&self, api_url: &Url, credential: &str) -> Result<(), CliError> {
        match self {
            Self::Keychain => keychain_entry(api_url)?
                .set_password(credential)
                .map_err(keychain_error),
            Self::File { path, project } => {
                let mut file = read_file(path)?;
                file.credentials
                    .retain(|entry| entry.api_url != key(api_url));
                file.credentials.push(Entry {
                    api_url: key(api_url),
                    credential: credential.to_owned(),
                });
                write_file(path, &file)?;
                if *project {
                    exclude_from_git(path)?;
                }
                Ok(())
            }
        }
    }

    /// Forgets the credential of `api_url`. Returns whether one was kept.
    pub(crate) fn remove(&self, api_url: &Url) -> Result<bool, CliError> {
        match self {
            Self::Keychain => match keychain_entry(api_url)?.delete_credential() {
                Ok(()) => Ok(true),
                Err(
                    keyring::Error::NoEntry
                    | keyring::Error::NoStorageAccess(_)
                    | keyring::Error::PlatformFailure(_),
                ) => Ok(false),
                Err(error) => Err(keychain_error(error)),
            },
            Self::File { path, .. } => {
                let mut file = read_file(path)?;
                let before = file.credentials.len();
                file.credentials
                    .retain(|entry| entry.api_url != key(api_url));
                if file.credentials.len() == before {
                    return Ok(false);
                }
                write_file(path, &file)?;
                Ok(true)
            }
        }
    }
}

fn keychain_entry(api_url: &Url) -> Result<keyring::Entry, CliError> {
    keyring::Entry::new(KEYCHAIN_SERVICE, &key(api_url)).map_err(keychain_error)
}

fn keychain_error(error: keyring::Error) -> CliError {
    CliError::Context(format!("the system keychain failed: {error}"))
}

/// The directory a project store belongs to: the nearest working copy that
/// Magentos or Git knows, or `dir`.
fn project_root(dir: &Path) -> PathBuf {
    dir.ancestors()
        .find(|ancestor| ancestor.join(".magentos").is_dir())
        .or_else(|| {
            dir.ancestors()
                .find(|ancestor| ancestor.join(".git").exists())
        })
        .unwrap_or(dir)
        .to_path_buf()
}

fn read_file(path: &Path) -> Result<CredentialsFile, CliError> {
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(CredentialsFile::default());
        }
        Err(error) => return Err(error.into()),
    };
    refuse_if_shared(path)?;
    toml::from_str(&contents).map_err(|error| {
        CliError::Context(format!(
            "{} is not a credentials file: {error}",
            path.display()
        ))
    })
}

/// Refuses a credentials file others may read: its secrets may have leaked.
#[cfg(unix)]
fn refuse_if_shared(path: &Path) -> Result<(), CliError> {
    use std::os::unix::fs::PermissionsExt;

    let mode = fs::metadata(path)?.permissions().mode();
    if mode & 0o077 != 0 {
        return Err(CliError::Context(format!(
            "{} may be read by other users; run `chmod 600 {}` and sign in again if it leaked",
            path.display(),
            path.display()
        )));
    }
    Ok(())
}

#[cfg(not(unix))]
fn refuse_if_shared(_path: &Path) -> Result<(), CliError> {
    Ok(())
}

/// Writes the whole file anew, through a private temporary file, so a crash
/// never leaves half a file.
fn write_file(path: &Path, file: &CredentialsFile) -> Result<(), CliError> {
    let dir = path
        .parent()
        .ok_or_else(|| CliError::Context("a credentials file needs a directory".to_owned()))?;
    create_private_dir(dir)?;
    let contents = format!(
        "# Magentos credentials: keep this file private.\n{}",
        toml::to_string(file).map_err(|error| CliError::Context(error.to_string()))?
    );
    let temporary = dir.join(format!(".credentials.{}.tmp", std::process::id()));
    write_private(&temporary, &contents)?;
    fs::rename(&temporary, path)?;
    Ok(())
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> Result<(), CliError> {
    use std::os::unix::fs::DirBuilderExt;

    if !dir.is_dir() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> Result<(), CliError> {
    fs::create_dir_all(dir)?;
    Ok(())
}

#[cfg(unix)]
fn write_private(path: &Path, contents: &str) -> Result<(), CliError> {
    use std::{fs::OpenOptions, io::Write, os::unix::fs::OpenOptionsExt};

    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(contents.as_bytes())?;
    Ok(())
}

#[cfg(not(unix))]
fn write_private(path: &Path, contents: &str) -> Result<(), CliError> {
    fs::write(path, contents)?;
    Ok(())
}

/// Lists the project credentials file in `.git/info/exclude`, which keeps it
/// out of commits without changing the shared `.gitignore`.
fn exclude_from_git(path: &Path) -> Result<(), CliError> {
    let Some(root) = path.parent().and_then(Path::parent) else {
        return Ok(());
    };
    let info = root.join(".git/info");
    if !root.join(".git").is_dir() {
        return Ok(());
    }
    fs::create_dir_all(&info)?;
    let exclude = info.join("exclude");
    let existing = match fs::read_to_string(&exclude) {
        Ok(existing) => existing,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error.into()),
    };
    let entry = format!("/{CREDENTIALS_FILE}");
    if existing.lines().any(|line| line.trim() == entry) {
        return Ok(());
    }
    let mut contents = existing;
    if !contents.is_empty() && !contents.ends_with('\n') {
        contents.push('\n');
    }
    contents.push_str(&entry);
    contents.push('\n');
    fs::write(exclude, contents)?;
    Ok(())
}

/// Whether `credential` is a session token, refreshed through the identity
/// service, rather than a token sent as it is.
pub(crate) fn is_session_token(credential: &str) -> bool {
    credential.starts_with(SESSION_TOKEN_MARKER)
}

/// Saves each session token that replaces the last in the store it came
/// from.
pub(crate) struct Keeper {
    pub(crate) store: Store,
    pub(crate) api_url: Url,
}

impl SessionStore for Keeper {
    fn save(&self, refresh_token: &str) -> std::io::Result<()> {
        self.store
            .save(&self.api_url, refresh_token)
            .map_err(|error| std::io::Error::other(error.to_string()))
    }
}

/// A credential found in a store.
pub(crate) struct Found {
    /// Where it was found.
    pub(crate) store: Store,
    /// The credential.
    pub(crate) credential: String,
}

/// The first credential for `api_url` in the stores, seen from `dir`.
pub(crate) fn find(api_url: &Url, dir: &Path) -> Result<Option<Found>, CliError> {
    for store in Store::search_order(dir) {
        if let Some(credential) = store.load(api_url)? {
            return Ok(Some(Found { store, credential }));
        }
    }
    Ok(None)
}

/// What requests are sent with.
pub(crate) struct Resolved {
    /// The bearer token of raw requests: the given token, or the session's
    /// current access token.
    pub(crate) token: Option<String>,
    /// The session that refreshes access tokens, when signed in.
    pub(crate) session: Option<Arc<Session>>,
}

/// Resolves the credential: `token` when given, otherwise the first one
/// stored for `api_url`. A session gets its first access token now.
pub(crate) async fn resolve(
    api_url: &Url,
    token: Option<String>,
    dir: &Path,
) -> Result<Resolved, CliError> {
    if let Some(token) = token.filter(|token| !token.trim().is_empty()) {
        return Ok(Resolved {
            token: Some(token),
            session: None,
        });
    }
    let Some(found) = find(api_url, dir)? else {
        return Ok(Resolved {
            token: None,
            session: None,
        });
    };
    if !is_session_token(&found.credential) {
        return Ok(Resolved {
            token: Some(found.credential),
            session: None,
        });
    }
    let session = Arc::new(Session::new(
        http_client()?,
        api_url,
        found.credential,
        Arc::new(Keeper {
            store: found.store,
            api_url: api_url.clone(),
        }),
    ));
    let access = session.access_token().await.map_err(|error| {
        if error.code == "INVALID_GRANT" {
            CliError::Context(format!(
                "your sign-in ended ({}); run `magentos login`",
                error.message
            ))
        } else {
            CliError::Client(error)
        }
    })?;
    Ok(Resolved {
        token: Some(access),
        session: Some(session),
    })
}

/// The HTTP client of sign-in requests, which carry no bearer token.
pub(crate) fn http_client() -> Result<reqwest::Client, CliError> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("magentos-cli/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use url::Url;

    use super::{CREDENTIALS_FILE, Store, StoreKind};

    fn dir() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("magentos-credentials-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        dir
    }

    #[test]
    fn a_project_store_keeps_one_credential_per_api_and_stays_out_of_git() {
        let dir = dir();
        let nested = dir.join("src/deep");
        std::fs::create_dir_all(&nested).unwrap();
        let store = Store::of_kind(StoreKind::Project, &nested).unwrap();
        assert_eq!(
            store,
            Store::File {
                path: dir.join(CREDENTIALS_FILE),
                project: true
            }
        );
        let local = Url::parse("http://localhost:8080").unwrap();
        let other = Url::parse("https://magentos.example.com/").unwrap();

        store.save(&local, "mis_first").unwrap();
        store.save(&other, "mag_other").unwrap();
        store.save(&local, "mis_second").unwrap();
        assert_eq!(store.load(&local).unwrap().as_deref(), Some("mis_second"));
        assert_eq!(store.load(&other).unwrap().as_deref(), Some("mag_other"));
        assert_eq!(Store::search_order(&nested)[0], store);

        let exclude = std::fs::read_to_string(dir.join(".git/info/exclude")).unwrap();
        assert_eq!(exclude, "/.magentos/credentials.toml\n");
        store.save(&local, "mis_third").unwrap();
        let exclude = std::fs::read_to_string(dir.join(".git/info/exclude")).unwrap();
        assert_eq!(exclude.lines().count(), 1);

        assert!(store.remove(&local).unwrap());
        assert!(!store.remove(&local).unwrap());
        assert_eq!(store.load(&local).unwrap(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_credentials_file_is_private_and_refused_once_shared() {
        use std::os::unix::fs::PermissionsExt;

        let dir = dir();
        let store = Store::of_kind(StoreKind::Project, &dir).unwrap();
        let api = Url::parse("http://localhost:8080/").unwrap();
        store.save(&api, "mis_secret").unwrap();
        let path = dir.join(CREDENTIALS_FILE);
        let mode =
            |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let error = store.load(&api).unwrap_err().to_string();
        assert!(error.contains("chmod 600"), "{error}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
