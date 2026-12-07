use horizon_account_manager::{Change, Error, Key, Manager, offline_name};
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
        manager.apply(Change::AddLocal("Alex".into()), &Key::local("Alex")),
        Err(Error::AlreadySaved)
    );
    assert_eq!(
        manager.apply(Change::AddLocal("has space".into()), &Key::local("Alex")),
        Err(Error::InvalidName)
    );
    manager
        .apply(Change::AddLocal("alex".into()), &Key::local("Alex"))
        .unwrap();
    manager
        .apply(Change::Use(Key::local("alex")), &Key::local("Alex"))
        .unwrap();
    let mut restarted = dir.open();
    assert_eq!(restarted.default_name(), "alex");
    assert_eq!(
        restarted.apply(Change::Remove(Key::local("alex")), &Key::local("alex")),
        Err(Error::ActiveAccount)
    );
    restarted
        .apply(Change::Use(Key::local("Alex")), &Key::local("alex"))
        .unwrap();
    assert_eq!(
        restarted.apply(Change::Remove(Key::local("alex")), &Key::local("alex")),
        Err(Error::ActiveAccount)
    );
    restarted
        .apply(Change::Remove(Key::local("alex")), &Key::local("Alex"))
        .unwrap();
    assert_eq!(
        dir.open()
            .accounts()
            .map(|row| row.name)
            .collect::<Vec<_>>(),
        ["Alex"]
    );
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
    first
        .apply(Change::AddLocal("Bob".into()), &Key::local("Alex"))
        .unwrap();
    second
        .apply(Change::AddLocal("Charlie".into()), &Key::local("Alex"))
        .unwrap();
    assert_eq!(
        dir.open()
            .accounts()
            .map(|row| row.name)
            .collect::<Vec<_>>(),
        ["Alex", "Bob", "Charlie"]
    );
    first
        .apply(Change::Use(Key::local("Charlie")), &Key::local("Alex"))
        .unwrap();
    assert_eq!(
        second.apply(Change::Remove(Key::local("Charlie")), &Key::local("Alex")),
        Err(Error::ActiveAccount),
    );
}

#[test]
fn storage_failure_preserves_the_saved_and_live_selection() {
    let dir = PlayerDir::new();
    let mut manager = dir.open();
    manager
        .apply(Change::AddLocal("Bob".into()), &Key::local("Alex"))
        .unwrap();
    let backup = dir.0.join("backup");
    fs::rename(dir.path(), &backup).unwrap();
    // A file in place of the player directory prevents writes on all platforms.
    fs::write(dir.path(), "").unwrap();
    assert_eq!(
        manager.apply(Change::Use(Key::local("Bob")), &Key::local("Alex")),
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
        manager.apply(Change::AddLocal("Bob".into()), &Key::local("Alex")),
        Err(Error::InvalidFile)
    );
    assert_eq!(fs::read_to_string(path).unwrap(), "{broken");
}

#[test]
fn v1_is_migrated_only_after_a_successful_write() {
    let dir = PlayerDir::new();
    let path = dir.path().join("horizon-accounts.json");
    let earlier = r#"{"version":1,"default":"bob","accounts":["Alex","bob","Bob"]}"#;
    fs::write(&path, earlier).unwrap();
    let mut manager = dir.open();
    assert_eq!(manager.default_key(), &Key::local("bob"));
    assert_eq!(
        manager.accounts().map(|row| row.name).collect::<Vec<_>>(),
        ["Alex", "bob", "Bob"]
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), earlier);
    assert_eq!(
        manager.apply(Change::Use(Key::local("missing")), &Key::local("bob")),
        Err(Error::MissingAccount)
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), earlier);
    manager
        .apply(Change::Use(Key::local("Bob")), &Key::local("bob"))
        .unwrap();
    let newer: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(newer["version"], 2);
    assert_eq!(
        newer["default"],
        serde_json::json!({"provider":"local","name":"Bob"})
    );
    assert_eq!(dir.open().default_name(), "Bob");
}

#[test]
fn unreadable_credentials_preserve_distinct_profiles_with_the_same_name_and_uuid() {
    let dir = PlayerDir::new();
    let path = dir.path().join("horizon-accounts.json");
    fs::write(&path, r#"{"version":2,
        "default":{"provider":"ely","uuid":"12345678-1234-1234-1234-123456789abc"},
        "accounts":[
            {"provider":"local","name":"Alex"},
            {"provider":"ely","name":"Alex","uuid":"12345678123412341234123456789abc","credentials":{"version":1,"dpapi":"broken-ely"}},
            {"provider":"microsoft","name":"Alex","uuid":"12345678123412341234123456789abc","credentials":{"version":1,"dpapi":"broken-ms"}}
        ]}"#).unwrap();
    let mut manager = dir.open();
    let rows = manager.accounts().collect::<Vec<_>>();
    assert_eq!(rows.len(), 3);
    assert_eq!(manager.default_name(), "Alex");
    assert_ne!(rows[0].key, rows[1].key);
    assert!(!rows[0].needs_sign_in && rows[1].needs_sign_in && rows[1].is_default);
    assert!(matches!(
        manager.check_use(&rows[1].key),
        Err(Error::Ely(_))
    ));
    assert!(rows[2].needs_sign_in && !rows[2].is_default);
    assert!(matches!(
        manager.check_use(&rows[2].key),
        Err(Error::Microsoft(_))
    ));
    manager
        .apply(Change::Use(rows[0].key.clone()), &rows[1].key)
        .unwrap();
    let updated = dir.open();
    assert_eq!(updated.default_key(), &rows[0].key);
    assert!(updated.accounts().nth(1).unwrap().needs_sign_in);
    assert_eq!(updated.accounts().nth(1).unwrap().key, rows[1].key);
    let stored = fs::read_to_string(&path).unwrap();
    assert!(stored.contains("broken-ely") && stored.contains("broken-ms"));
    manager
        .apply(Change::Remove(rows[2].key.clone()), &rows[0].key)
        .unwrap();
    assert_eq!(dir.open().accounts().nth(1).unwrap().key, rows[1].key);
    let stored = fs::read_to_string(path).unwrap();
    assert!(stored.contains("broken-ely") && !stored.contains("broken-ms"));
}

#[test]
fn an_unknown_version_cannot_be_overwritten() {
    let dir = PlayerDir::new();
    let path = dir.path().join("horizon-accounts.json");
    let bytes = br#"{"version":42,"default":"Alex","accounts":["Alex"]}"#;
    fs::write(&path, bytes).unwrap();
    let mut manager = dir.open();
    assert_eq!(manager.read_error(), Some(&Error::InvalidFile));
    assert_eq!(
        manager.apply(Change::AddLocal("Bob".into()), &Key::local("Alex")),
        Err(Error::InvalidFile)
    );
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[cfg(windows)]
#[test]
fn failed_replacement_keeps_the_destination_and_previous_selection() {
    use std::os::windows::fs::OpenOptionsExt;

    let dir = PlayerDir::new();
    let mut manager = dir.open();
    let alex = Key::local("Alex");
    manager
        .apply(Change::AddLocal("Bob".into()), &alex)
        .unwrap();
    let path = dir.path().join("horizon-accounts.json");
    let original = fs::read(&path).unwrap();
    // Windows permits reads but rejects replacing a file held without FILE_SHARE_DELETE.
    let pinned = fs::OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(&path)
        .unwrap();
    assert_eq!(
        manager.apply(Change::Use(Key::local("Bob")), &alex),
        Err(Error::Storage)
    );
    assert_eq!(manager.default_key(), &alex);
    assert_eq!(fs::read(&path).unwrap(), original);
    drop(pinned);
    manager
        .apply(Change::Use(Key::local("Bob")), &alex)
        .unwrap();
    assert_eq!(dir.open().default_name(), "Bob");
}
