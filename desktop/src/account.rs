//! The signed-in account: the refresh token lives in Windows Credential Manager (a file in the
//! config folder elsewhere); the user's name/email are cached so the app starts signed in.

use std::path::PathBuf;

use crate::model::User;

const SERVICE: &str = "Aura";
const KEY: &str = "refresh-token";

fn user_file() -> PathBuf {
    crate::library::data_dir().join("account.json")
}

#[cfg(windows)]
fn entry() -> Option<keyring::Entry> {
    keyring::Entry::new(SERVICE, KEY).ok()
}

pub fn load_refresh() -> Option<String> {
    #[cfg(windows)]
    {
        entry()?.get_password().ok().filter(|s| !s.is_empty())
    }
    #[cfg(not(windows))]
    {
        let _ = (SERVICE, KEY);
        std::fs::read_to_string(crate::library::data_dir().join("refresh.token")).ok().filter(|s| !s.is_empty())
    }
}

pub fn save_refresh(token: Option<&str>) {
    #[cfg(windows)]
    if let Some(e) = entry() {
        let r = match token {
            Some(t) => e.set_password(t),
            None => e.delete_credential().or(Ok(())),
        };
        if let Err(err) = r {
            crate::log::line(format!("couldn't store the sign-in: {err}"));
        }
    }
    #[cfg(not(windows))]
    {
        let p = crate::library::data_dir().join("refresh.token");
        match token {
            Some(t) => {
                let _ = std::fs::create_dir_all(crate::library::data_dir());
                let _ = std::fs::write(p, t);
            }
            None => {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

pub fn load_user() -> Option<User> {
    serde_json::from_str(&std::fs::read_to_string(user_file()).ok()?).ok()
}

pub fn save_user(u: Option<&User>) {
    match u {
        Some(u) => {
            let _ = std::fs::create_dir_all(crate::library::data_dir());
            let _ = std::fs::write(user_file(), serde_json::to_string_pretty(u).unwrap_or_default());
        }
        None => {
            let _ = std::fs::remove_file(user_file());
        }
    }
}
