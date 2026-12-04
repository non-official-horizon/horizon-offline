use horizon_account_manager::{Change, Error, Manager, offline_name};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

struct PlayerDir(PathBuf);

impl PlayerDir {
    fn new() -> Self {
        static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "horizon-accounts-test-{}-{now}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let dir = Self(root);
        fs::create_dir(dir.path()).unwrap();
        fs::write(dir.path().join(offline_name::FILE), "name:Alex\r\n").unwrap();
        dir
    }

    fn path(&self) -> PathBuf {
        self.0.join("player")
    }

    fn open(&self) -> Manager {
        Manager::open(self.path())
    }
}

impl Drop for PlayerDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn legacy_name_survives_switching_and_restarting() {
    let dir = PlayerDir::new();
    let mut manager = dir.open();
    assert_eq!(manager.default_name(), "Alex");
    assert_eq!(
        manager.apply(Change::Add("Alex".into()), "Alex"),
        Err(Error::AlreadySaved)
    );
    assert_eq!(
        manager.apply(Change::Add("has space".into()), "Alex"),
        Err(Error::InvalidName)
    );
    manager.apply(Change::Add("alex".into()), "Alex").unwrap();
    manager.apply(Change::Use("alex".into()), "Alex").unwrap();
    let mut restarted = dir.open();
    assert_eq!(restarted.default_name(), "alex");
    assert_eq!(
        restarted.apply(Change::Remove("alex".into()), "alex"),
        Err(Error::ActiveAccount)
    );
    restarted.apply(Change::Use("Alex".into()), "alex").unwrap();
    restarted
        .apply(Change::Remove("alex".into()), "Alex")
        .unwrap();
    assert_eq!(dir.open().accounts(), ["Alex"]);
    assert_eq!(
        fs::read_to_string(dir.path().join(offline_name::FILE)).unwrap(),
        "name:Alex\r\n"
    );
}

#[test]
fn an_older_account_list_does_not_overwrite_another_instances_edits() {
    let dir = PlayerDir::new();
    let mut first = dir.open();
    let mut second = dir.open();
    first.apply(Change::Add("Bob".into()), "Alex").unwrap();
    second.apply(Change::Add("Charlie".into()), "Alex").unwrap();
    assert_eq!(dir.open().accounts(), ["Alex", "Bob", "Charlie"]);
}

#[test]
fn storage_failure_preserves_the_saved_and_live_selection() {
    let dir = PlayerDir::new();
    let mut manager = dir.open();
    manager.apply(Change::Add("Bob".into()), "Alex").unwrap();
    let backup = dir.0.join("backup");
    fs::rename(dir.path(), &backup).unwrap();
    // A file in place of the player directory prevents writes on all platforms.
    fs::write(dir.path(), "").unwrap();
    assert_eq!(
        manager.apply(Change::Use("Bob".into()), "Alex"),
        Err(Error::Storage)
    );
    assert_eq!(manager.default_name(), "Alex");
    fs::remove_file(dir.path()).unwrap();
    fs::rename(backup, dir.path()).unwrap();
    assert_eq!(dir.open().default_name(), "Alex");
}

#[test]
fn a_malformed_file_is_preserved_and_the_legacy_name_is_available() {
    let dir = PlayerDir::new();
    let path = dir.path().join("horizon-accounts.json");
    fs::write(&path, "{broken").unwrap();
    let mut manager = dir.open();
    assert_eq!(manager.default_name(), "Alex");
    assert_eq!(manager.read_error(), Some(&Error::InvalidFile));
    assert_eq!(
        manager.apply(Change::Add("Bob".into()), "Alex"),
        Err(Error::InvalidFile)
    );
    assert_eq!(fs::read_to_string(path).unwrap(), "{broken");
}
