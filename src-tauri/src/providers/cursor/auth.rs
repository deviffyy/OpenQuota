use std::path::{Path, PathBuf};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::Value;

use crate::providers::credential_store::read_generic_password;

const ACCESS_TOKEN_KEY: &str = "cursorAuth/accessToken";
const MEMBERSHIP_TYPE_KEY: &str = "cursorAuth/stripeMembershipType";
const ACCESS_TOKEN_SERVICE: &str = "cursor-access-token";

pub struct CursorAuthState {
    pub access_token: String,
}

impl CursorAuthState {
    pub(super) fn from_folder(home: &Path) -> Option<Self> {
        load_sqlite_auth(&home.join("User/globalStorage/state.vscdb")).map(|(auth, _)| auth)
    }

    pub(super) fn email(&self) -> Option<String> {
        let claims = jwt_payload(&self.access_token)?;
        non_empty(claims["email"].as_str()?)
            .filter(|value| value.contains('@') && !value.chars().any(char::is_control))
    }

    pub fn load() -> Option<Self> {
        let sqlite = state_database_paths()
            .into_iter()
            .find_map(|path| load_sqlite_auth(&path));
        let keychain = load_keychain_auth();
        select_auth_state(sqlite, keychain, Utc::now())
    }

    pub fn has_local_credentials() -> bool {
        Self::load().is_some()
    }
}

fn select_auth_state(
    sqlite: Option<(CursorAuthState, Option<String>)>,
    keychain: Option<CursorAuthState>,
    now: DateTime<Utc>,
) -> Option<CursorAuthState> {
    let Some((desktop, membership)) = sqlite else {
        return keychain;
    };
    let Some(agent) = keychain else {
        return Some(desktop);
    };
    if let (Some(left), Some(right)) = (
        token_subject(Some(&desktop.access_token)),
        token_subject(Some(&agent.access_token)),
    ) {
        let same_login_renewed = left == right
            && token_expiration(&desktop.access_token).is_some_and(|exp| exp <= now)
            && token_expiration(&agent.access_token).is_some_and(|exp| exp > now);
        if same_login_renewed || (left != right && membership.as_deref() == Some("free")) {
            return Some(agent);
        }
    }
    Some(desktop)
}

fn load_sqlite_auth(path: &Path) -> Option<(CursorAuthState, Option<String>)> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let (token, membership): (String, Option<String>) = connection.query_row(
        "SELECT value, (SELECT value FROM ItemTable WHERE key = ?2) FROM ItemTable WHERE key = ?1",
        [ACCESS_TOKEN_KEY, MEMBERSHIP_TYPE_KEY], |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional().ok()??;
    Some((
        CursorAuthState {
            access_token: non_empty(token)?,
        },
        membership.map(|value| value.trim().to_ascii_lowercase()),
    ))
}

fn load_keychain_auth() -> Option<CursorAuthState> {
    keychain_accounts().into_iter().find_map(|account| {
        read_keychain_value(ACCESS_TOKEN_SERVICE, &account)
            .map(|access_token| CursorAuthState { access_token })
    })
}

fn read_keychain_value(service: &str, account: &str) -> Option<String> {
    read_generic_password(service, account)
        .ok()
        .flatten()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(non_empty)
}

fn keychain_accounts() -> Vec<String> {
    let current = std::env::var("USER")
        .ok()
        .or_else(|| std::env::var("USERNAME").ok())
        .and_then(non_empty);
    let mut accounts = vec![String::new()];
    if let Some(current) = current {
        accounts.push(current);
    }
    accounts
}

pub fn token_subject(token: Option<&str>) -> Option<String> {
    jwt_payload(token?)?
        .get("sub")?
        .as_str()
        .and_then(non_empty)
}

pub(super) fn token_expiration(token: &str) -> Option<DateTime<Utc>> {
    let seconds = jwt_payload(token)?.get("exp").and_then(number)?;
    DateTime::from_timestamp(seconds as i64, 0)
}

fn jwt_payload(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let decoded = URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice(&decoded).ok()
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|value| value.parse().ok()))
        .filter(|value| value.is_finite())
}

fn non_empty(value: impl AsRef<str>) -> Option<String> {
    let value = value.as_ref().trim();
    (!value.is_empty()).then(|| value.to_owned())
}

pub(super) fn state_database_paths() -> Vec<PathBuf> {
    if let Some(path) = std::env::var_os("OPENQUOTA_CURSOR_STATE_DB").map(PathBuf::from) {
        return vec![path];
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default();
    let mut paths = Vec::new();
    if let Some(app_data) = std::env::var_os("APPDATA").map(PathBuf::from) {
        paths.push(app_data.join("Cursor/User/globalStorage/state.vscdb"));
    }
    paths.push(home.join("Library/Application Support/Cursor/User/globalStorage/state.vscdb"));
    if let Some(config) = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
        paths.push(config.join("Cursor/User/globalStorage/state.vscdb"));
    }
    paths.push(home.join(".config/Cursor/User/globalStorage/state.vscdb"));
    paths
}

#[cfg(test)]
mod tests {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use chrono::{TimeZone, Utc};
    use rusqlite::Connection;
    use tempfile::tempdir;

    use super::*;

    fn jwt(subject: &str, expiration: i64) -> String {
        let payload = serde_json::json!({"sub": subject, "exp": expiration});
        format!("a.{}.c", URL_SAFE_NO_PAD.encode(payload.to_string()))
    }

    #[test]
    fn renewed_agent_login_wins_only_for_the_same_enterprise_account() {
        let now = Utc.timestamp_opt(200, 0).unwrap();
        let pick = |membership: &str, desktop_expiry, agent_subject, agent_expiry| {
            let desktop = CursorAuthState {
                access_token: jwt("owner", desktop_expiry),
            };
            let agent = CursorAuthState {
                access_token: jwt(agent_subject, agent_expiry),
            };
            select_auth_state(Some((desktop, Some(membership.into()))), Some(agent), now)
                .unwrap()
                .access_token
        };
        assert_eq!(pick("enterprise", 100, "owner", 300), jwt("owner", 300));
        assert_eq!(pick("enterprise", 100, "other", 300), jwt("owner", 100));
        assert_eq!(pick("pro", 250, "owner", 300), jwt("owner", 250));
        assert_eq!(pick("free", 250, "other", 300), jwt("other", 300));
    }

    #[test]
    fn reads_the_desktop_session_and_membership_together() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.vscdb");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value TEXT);
            INSERT INTO ItemTable VALUES ('cursorAuth/accessToken', 'fixture'), ('cursorAuth/stripeMembershipType', 'Enterprise');").unwrap();
        let (login, membership) = load_sqlite_auth(&path).unwrap();
        assert_eq!(login.access_token, "fixture");
        assert_eq!(membership.as_deref(), Some("enterprise"));
    }
}
