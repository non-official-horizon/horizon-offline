//! A per-player directory of offline Minecraft usernames.

pub mod offline_name;

use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

const FILE: &str = "horizon-accounts.json";
const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidName,
    AlreadySaved,
    MissingAccount,
    ActiveAccount,
    InvalidFile,
    Storage,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Add(String),
    Use(String),
    Remove(String),
}

#[derive(Clone, Serialize, Deserialize)]
struct Profiles {
    version: u32,
    default: String,
    accounts: Vec<String>,
}

impl Profiles {
    fn new(name: String) -> Self {
        Self {
            version: VERSION,
            default: name.clone(),
            accounts: vec![name],
        }
    }

    fn read(dir: &Path) -> Result<Option<Self>, Error> {
        let bytes = match fs::read(dir.join(FILE)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(Error::Storage),
        };
        let profiles: Self = serde_json::from_slice(&bytes).map_err(|_| Error::InvalidFile)?;
        let mut seen = HashSet::new();
        if profiles.version != VERSION
            || !profiles.accounts.contains(&profiles.default)
            || !profiles
                .accounts
                .iter()
                .all(|name| offline_name::is_valid(name) && seen.insert(name))
        {
            return Err(Error::InvalidFile);
        }
        Ok(Some(profiles))
    }

    fn apply(&mut self, change: Change, active: &str) -> Result<(), Error> {
        match change {
            Change::Add(name) => {
                if !offline_name::is_valid(&name) {
                    return Err(Error::InvalidName);
                }
                if self.accounts.contains(&name) {
                    return Err(Error::AlreadySaved);
                }
                self.accounts.push(name);
            }
            Change::Use(name) => {
                if !self.accounts.contains(&name) {
                    return Err(Error::MissingAccount);
                }
                self.default = name;
            }
            Change::Remove(name) => {
                if name == self.default || name == active {
                    return Err(Error::ActiveAccount);
                }
                let index = self
                    .accounts
                    .iter()
                    .position(|saved| *saved == name)
                    .ok_or(Error::MissingAccount)?;
                self.accounts.remove(index);
            }
        }
        Ok(())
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
            result => (
                Profiles::new(offline_name::load_or_create(&dir)),
                result.err(),
            ),
        };
        Self {
            dir,
            profiles,
            read_error,
        }
    }

    /// Reload before opening the screen so changes from another instance are visible.
    pub fn refresh(&mut self) {
        match Profiles::read(&self.dir) {
            Ok(profiles) => {
                if let Some(profiles) = profiles {
                    self.profiles = profiles;
                }
                self.read_error = None;
            }
            Err(error) => self.read_error = Some(error),
        }
    }

    pub fn accounts(&self) -> &[String] {
        &self.profiles.accounts
    }

    pub fn default_name(&self) -> &str {
        &self.profiles.default
    }

    pub fn read_error(&self) -> Option<&Error> {
        self.read_error.as_ref()
    }

    pub fn apply(&mut self, change: Change, active: &str) -> Result<(), Error> {
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join("horizon-accounts.lock"))
            .map_err(|_| Error::Storage)?;
        lock.lock().map_err(|_| Error::Storage)?;
        // Read under the lock so an instance with an older menu cannot overwrite
        // accounts saved by another instance. The open handle releases the lock.
        let mut profiles = Profiles::read(&self.dir)?.unwrap_or_else(|| self.profiles.clone());
        profiles.apply(change, active)?;
        write_profiles(&self.dir, &profiles).map_err(|_| Error::Storage)?;
        self.profiles = profiles;
        self.read_error = None;
        Ok(())
    }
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
    let result = result.and_then(|()| fs::rename(&pending, dir.join(FILE)));
    if result.is_err() {
        let _ = fs::remove_file(&pending);
    }
    result
}
