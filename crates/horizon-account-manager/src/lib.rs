//! Profiles stored in the player directory. Credential writers take the
//! per-account lock before the shared document lock.

mod credentials;
pub mod ely;
pub mod microsoft;
pub mod offline_name;
pub mod sign_in;

use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

const FILE: &str = "horizon-accounts.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidName,
    AlreadySaved,
    MissingAccount,
    ActiveAccount,
    InvalidFile,
    Storage,
    Busy,
    Ely(ely::Error),
    Microsoft(microsoft::Error),
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "lowercase")]
pub enum Key {
    Local {
        name: String,
    },
    Ely {
        #[serde(with = "uuid")]
        uuid: u128,
    },
    Microsoft {
        #[serde(with = "uuid")]
        uuid: u128,
    },
}

impl Key {
    pub fn local(name: impl Into<String>) -> Self {
        Self::Local { name: name.into() }
    }

    pub fn online_profile(&self) -> Option<(sign_in::Provider, u128)> {
        match *self {
            Self::Local { .. } => None,
            Self::Ely { uuid } => Some((sign_in::Provider::Ely, uuid)),
            Self::Microsoft { uuid } => Some((sign_in::Provider::Microsoft, uuid)),
        }
    }
}

mod uuid {
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn parse(s: &str) -> Option<u128> {
        if s.len() == 32 {
            return s
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
                .then(|| u128::from_str_radix(s, 16).ok())
                .flatten();
        }
        let mut groups = s.split('-');
        let mut hex = String::with_capacity(32);
        for len in [8, 4, 4, 4, 12] {
            let part = groups.next()?;
            if part.len() != len {
                return None;
            }
            hex.push_str(part);
        }
        groups.next().is_none().then(|| parse(&hex)).flatten()
    }

    pub fn serialize<S: Serializer>(id: &u128, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("{id:032x}"))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u128, D::Error> {
        parse(&String::deserialize(d)?).ok_or_else(|| serde::de::Error::custom("invalid UUID"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    AddLocal(String),
    Use(Key),
    Remove(Key),
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "lowercase")]
enum Record {
    Local {
        name: String,
    },
    Ely {
        name: String,
        #[serde(with = "uuid")]
        uuid: u128,
        // Keep even unrecognized or damaged envelopes opaque to the document.
        #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
        credentials: serde_json::Value,
    },
    Microsoft {
        name: String,
        #[serde(with = "uuid")]
        uuid: u128,
        #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
        credentials: serde_json::Value,
    },
}

impl Record {
    fn key(&self) -> Key {
        match self {
            Self::Local { name } => Key::local(name),
            Self::Ely { uuid, .. } => Key::Ely { uuid: *uuid },
            Self::Microsoft { uuid, .. } => Key::Microsoft { uuid: *uuid },
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Local { name } | Self::Ely { name, .. } | Self::Microsoft { name, .. } => name,
        }
    }

    fn usable(&self) -> Result<(), Error> {
        match self {
            Self::Local { .. } => Ok(()),
            Self::Ely {
                uuid, credentials, ..
            } => credentials::open(*uuid, credentials)
                .map(|_| ())
                .map_err(Error::Ely),
            Self::Microsoft {
                uuid, credentials, ..
            } => microsoft::open(*uuid, credentials)
                .map(|_| ())
                .map_err(Error::Microsoft),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Profile {
    pub key: Key,
    pub name: String,
    pub is_default: bool,
    pub needs_sign_in: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Profiles {
    version: u32,
    default: Key,
    accounts: Vec<Record>,
}

impl Profiles {
    fn local(default: String, accounts: Vec<String>) -> Self {
        Self {
            version: 2,
            default: Key::local(default),
            accounts: accounts
                .into_iter()
                .map(|name| Record::Local { name })
                .collect(),
        }
    }

    fn read(dir: &Path) -> Result<Option<Self>, Error> {
        let bytes = match fs::read(dir.join(FILE)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(Error::Storage),
        };
        #[derive(Deserialize)]
        struct Version {
            version: u32,
        }
        #[derive(Deserialize)]
        struct Legacy {
            default: String,
            accounts: Vec<String>,
        }
        let invalid = |_| Error::InvalidFile;
        let profiles: Self = match serde_json::from_slice::<Version>(&bytes)
            .map_err(invalid)?
            .version
        {
            1 => {
                let old: Legacy = serde_json::from_slice(&bytes).map_err(invalid)?;
                Self::local(old.default, old.accounts)
            }
            2 => serde_json::from_slice(&bytes).map_err(invalid)?,
            _ => return Err(Error::InvalidFile),
        };
        let mut seen = HashSet::new();
        if !profiles.accounts.iter().all(|row| {
            let valid = match row {
                Record::Local { name } => offline_name::is_valid(name),
                Record::Ely { name, uuid, .. } | Record::Microsoft { name, uuid, .. } => {
                    *uuid != 0 && ely::valid_name(name)
                }
            };
            valid && seen.insert(row.key())
        }) || !seen.contains(&profiles.default)
        {
            return Err(Error::InvalidFile);
        }
        Ok(Some(profiles))
    }

    fn index(&self, key: &Key) -> Result<usize, Error> {
        self.accounts
            .iter()
            .position(|row| row.key() == *key)
            .ok_or(Error::MissingAccount)
    }
}

#[derive(Clone)]
pub struct Manager {
    dir: PathBuf,
    profiles: Profiles,
    read_error: Option<Error>,
}

impl Manager {
    pub fn open(dir: PathBuf) -> Self {
        let (profiles, read_error) = match Profiles::read(&dir) {
            Ok(Some(profiles)) => (profiles, None),
            result => {
                let name = offline_name::load_or_create(&dir);
                (Profiles::local(name.clone(), vec![name]), result.err())
            }
        };
        Self {
            dir,
            profiles,
            read_error,
        }
    }

    pub fn refresh(&mut self) {
        match Profiles::read(&self.dir) {
            Ok(Some(profiles)) => {
                self.profiles = profiles;
                self.read_error = None;
            }
            Ok(None) => *self = Self::open(self.dir.clone()),
            Err(error) => self.read_error = Some(error),
        }
    }

    pub fn accounts(&self) -> impl Iterator<Item = Profile> + '_ {
        self.profiles.accounts.iter().map(|row| {
            let key = row.key();
            Profile {
                is_default: key == self.profiles.default,
                key,
                name: row.name().to_owned(),
                needs_sign_in: row.usable().is_err(),
            }
        })
    }

    /// Public profile IDs for previews, without opening stored credentials.
    pub fn ely_account_ids(&self) -> impl Iterator<Item = u128> + '_ {
        self.online_profiles()
            .filter_map(|(provider, uuid)| (provider == sign_in::Provider::Ely).then_some(uuid))
    }

    /// Public profile identities for previews, without opening stored credentials.
    pub fn online_profiles(&self) -> impl Iterator<Item = (sign_in::Provider, u128)> + '_ {
        self.profiles.accounts.iter().filter_map(|row| match row {
            Record::Local { .. } => None,
            _ => row.key().online_profile(),
        })
    }

    pub fn default_key(&self) -> &Key {
        &self.profiles.default
    }

    pub fn default_name(&self) -> &str {
        self.profiles.accounts[self
            .profiles
            .index(self.default_key())
            .expect("validated default")]
        .name()
    }

    pub fn read_error(&self) -> Option<&Error> {
        self.read_error.as_ref()
    }

    pub fn check_use(&self, key: &Key) -> Result<(), Error> {
        let current = self.read_current()?;
        current.accounts[current.index(key)?].usable()
    }

    pub fn apply(&mut self, change: Change, active: &Key) -> Result<(), Error> {
        let _account_lock = match &change {
            Change::Remove(Key::Ely { uuid } | Key::Microsoft { uuid }) => {
                // The menu must not wait for a server connection's HTTP work
                // in this or another process. The user can retry the removal.
                let lock = open_lock(&self.account_lock_path(*uuid))?;
                lock.try_lock().map_err(|error| match error {
                    fs::TryLockError::WouldBlock => Error::Busy,
                    fs::TryLockError::Error(_) => Error::Storage,
                })?;
                Some(lock)
            }
            _ => None,
        };
        self.update(|profiles| {
            match change {
                Change::AddLocal(name) => {
                    if !offline_name::is_valid(&name) {
                        return Err(Error::InvalidName);
                    }
                    if profiles.index(&Key::local(&name)).is_ok() {
                        return Err(Error::AlreadySaved);
                    }
                    profiles.accounts.push(Record::Local { name });
                }
                Change::Use(key) => {
                    profiles.accounts[profiles.index(&key)?].usable()?;
                    profiles.default = key;
                }
                Change::Remove(key) => {
                    if key == profiles.default || &key == active {
                        return Err(Error::ActiveAccount);
                    }
                    let index = profiles.index(&key)?;
                    profiles.accounts.remove(index);
                }
            }
            Ok(())
        })
    }

    fn read_current(&self) -> Result<Profiles, Error> {
        Ok(Profiles::read(&self.dir)?.unwrap_or_else(|| {
            let name = offline_name::load_or_create(&self.dir);
            Profiles::local(name.clone(), vec![name])
        }))
    }

    fn lock_account(&self, uuid: u128) -> Result<File, Error> {
        lock(&self.account_lock_path(uuid))
    }

    fn account_lock_path(&self, uuid: u128) -> PathBuf {
        self.dir.join(format!("horizon-account-{uuid:032x}.lock"))
    }

    fn update(
        &mut self,
        change: impl FnOnce(&mut Profiles) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let _lock = lock(&self.dir.join("horizon-accounts.lock"))?;
        let mut current = self.read_current()?;
        change(&mut current)?;
        write_profiles(&self.dir, &current).map_err(|_| Error::Storage)?;
        self.profiles = current;
        self.read_error = None;
        Ok(())
    }
}

fn lock(path: &Path) -> Result<File, Error> {
    let lock = open_lock(path)?;
    lock.lock().map_err(|_| Error::Storage)?;
    Ok(lock)
}

fn open_lock(path: &Path) -> Result<File, Error> {
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|_| Error::Storage)
}

fn write_profiles(dir: &Path, profiles: &Profiles) -> io::Result<()> {
    let pending = dir.join(format!(
        ".horizon-accounts-{:016x}.tmp",
        offline_name::seed()
    ));
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .open(&pending)?;
    let result = (|| {
        serde_json::to_writer_pretty(&mut file, profiles)?;
        file.write_all(b"\n")?;
        file.sync_all()
    })();
    drop(file);
    // std's Windows rename replaces existing files without a delete-before-rename.
    let result = result.and_then(|()| fs::rename(&pending, dir.join(FILE)));
    if result.is_err() {
        let _ = fs::remove_file(&pending);
    }
    result
}
