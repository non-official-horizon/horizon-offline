//! Online account previews shared by the startup, title and pause menus.

use crate::skins::{
    ACCOUNT_FACE_BYTES, download_ely_face, download_microsoft_face, ely_texture_url,
    fetch_ely_face_url, fetch_microsoft_face_url, minecraft_texture_url,
};
use horizon_account_manager::sign_in::Provider;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use winit::window::Window;

const ELY_FRESH_FOR: Duration = Duration::from_secs(5 * 60);
const ELY_RETRY_AFTER: Duration = Duration::from_secs(60);
const MICROSOFT_REFRESH_INTERVAL: Duration = Duration::from_secs(30);
const MAX_DOWNLOADS: usize = 4;
const MAX_RECORD_BYTES: u64 = 4096;
const CACHE_VERSION: u8 = 1;

type Profile = (Provider, u128);

#[derive(Clone, Debug)]
pub struct AccountAvatars {
    shared: Arc<Shared>,
    send: Arc<Sender<Message>>,
}

#[derive(Debug, Default)]
struct Shared {
    faces: Mutex<HashMap<Profile, View>>,
    window: Mutex<Weak<Window>>,
}

#[derive(Debug)]
struct View {
    pixels: Option<Arc<[u8]>>,
    /// The UI asks for a refresh only once until the worker publishes again.
    request_at: Option<Instant>,
}

impl AccountAvatars {
    pub fn new(player_dir: &Path) -> Option<Self> {
        let shared = Arc::new(Shared::default());
        let (send, receive) = mpsc::channel();
        let send = Arc::new(send);
        let mut worker = Worker::new(player_dir.join(".horizon-cache"), shared.clone());
        let weak_send = Arc::downgrade(&send);
        std::thread::Builder::new()
            .name("Account avatar cache".into())
            .spawn(move || {
                worker.run(
                    receive,
                    weak_send,
                    |(provider, id), previous, checked_at| {
                        refresh(
                            provider,
                            previous,
                            checked_at,
                            || match provider {
                                Provider::Ely => fetch_ely_face_url(id),
                                Provider::Microsoft => fetch_microsoft_face_url(id),
                            },
                            |url| match provider {
                                Provider::Ely => download_ely_face(url),
                                Provider::Microsoft => download_microsoft_face(url),
                            },
                        )
                    },
                );
            })
            .ok()?;
        Some(Self { shared, send })
    }

    pub fn set_window(&self, window: &Arc<Window>) {
        *self.shared.window.lock().unwrap() = Arc::downgrade(window);
    }

    /// The startup caller puts the active online account first, if any.
    pub fn sync_accounts(&self, ids: Vec<Profile>, signed_in: Option<Profile>) {
        let _ = self.send.send(Message::Accounts { ids, signed_in });
    }

    pub(super) fn face(&self, id: Profile) -> Option<Arc<[u8]>> {
        let (face, due) = {
            let mut faces = self.shared.faces.lock().unwrap();
            let view = faces.get_mut(&id)?;
            let due = view.request_at.is_some_and(|at| Instant::now() >= at);
            if due {
                view.request_at = None;
            }
            (view.pixels.clone(), due)
        };
        if due {
            let _ = self.send.send(Message::Visible(id));
        }
        face
    }
}

enum Message {
    Accounts {
        ids: Vec<Profile>,
        signed_in: Option<Profile>,
    },
    Visible(Profile),
    Fetched {
        id: Profile,
        generation: u64,
        record: Option<Record>,
    },
}

struct Worker {
    root: PathBuf,
    shared: Arc<Shared>,
    entries: HashMap<Profile, Entry>,
    pending: VecDeque<Profile>,
    loading: usize,
    generation: u64,
}

struct Entry {
    generation: u64,
    record: Option<Record>,
    ready_at: Instant,
    loading: bool,
}

impl Worker {
    fn new(root: PathBuf, shared: Arc<Shared>) -> Self {
        Self {
            root,
            shared,
            entries: HashMap::new(),
            pending: VecDeque::new(),
            loading: 0,
            generation: 0,
        }
    }

    fn run(
        &mut self,
        receive: Receiver<Message>,
        send: Weak<Sender<Message>>,
        fetch: impl Fn(Profile, Option<Record>, u64) -> Option<Record> + Clone + Send + 'static,
    ) {
        while let Ok(message) = receive.recv() {
            self.handle(message);
            for message in receive.try_iter() {
                self.handle(message);
            }
            if let Some(send) = send.upgrade() {
                self.start_downloads(&send, fetch.clone());
            }
        }
    }

    fn handle(&mut self, message: Message) {
        match message {
            Message::Accounts { ids, signed_in } => self.sync_accounts(ids, signed_in),
            Message::Visible(id) => {
                if self
                    .entries
                    .get(&id)
                    .is_some_and(|entry| Instant::now() >= entry.ready_at)
                {
                    self.enqueue(id, true);
                }
            }
            Message::Fetched {
                id,
                generation,
                record,
            } => {
                self.loading -= 1;
                if self
                    .entries
                    .get(&id)
                    .is_some_and(|entry| entry.generation == generation)
                {
                    self.finish(id, record);
                }
            }
        }
    }

    fn sync_accounts(&mut self, ids: Vec<Profile>, signed_in: Option<Profile>) {
        let kept: HashSet<_> = ids.iter().copied().collect();
        let removed: Vec<_> = self
            .entries
            .keys()
            .copied()
            .filter(|id| !kept.contains(id))
            .collect();
        self.pending.retain(|id| kept.contains(id));
        for id in removed {
            self.entries.remove(&id);
            self.shared.faces.lock().unwrap().remove(&id);
            let root = cache_dir(&self.root, id.0);
            if root.is_dir() {
                let _ = with_cache_lock(&root, || fs::remove_file(record_path(&self.root, id)));
            }
        }

        // Hydrate every saved face before starting any new network requests.
        for id in ids {
            if self.entries.contains_key(&id) {
                continue;
            }
            let record = read_record(&self.root, id);
            let now = Instant::now();
            let wait = record.as_ref().map_or(Duration::ZERO, |record| {
                record.fresh_for(id.0, unix_millis())
            });
            self.generation += 1;
            self.entries.insert(
                id,
                Entry {
                    generation: self.generation,
                    record,
                    ready_at: now + wait,
                    loading: false,
                },
            );
            self.publish(id);
            if wait.is_zero() {
                self.enqueue(id, false);
            }
        }
        if let Some(id) = signed_in.filter(|id| self.entries.contains_key(id)) {
            self.enqueue(id, true);
        }
    }

    fn enqueue(&mut self, id: Profile, prioritize: bool) {
        if self.entries[&id].loading {
            return;
        }
        if let Some(index) = self.pending.iter().position(|&queued| queued == id) {
            if !prioritize {
                return;
            }
            self.pending.remove(index);
        }
        if prioritize {
            self.pending.push_front(id);
        } else {
            self.pending.push_back(id);
        }
    }

    fn start_downloads(
        &mut self,
        send: &Arc<Sender<Message>>,
        fetch: impl Fn(Profile, Option<Record>, u64) -> Option<Record> + Clone + Send + 'static,
    ) {
        while self.loading < MAX_DOWNLOADS {
            let Some(id) = self.pending.pop_front() else {
                break;
            };
            let entry = self.entries.get_mut(&id).unwrap();
            let generation = entry.generation;
            let previous = entry.record.clone();
            let reply = send.clone();
            let fetch = fetch.clone();
            let spawned = std::thread::Builder::new()
                .name("Account avatar download".into())
                .spawn(move || {
                    // Order competing results by when their profile check began,
                    // even if an older skin download takes longer to finish.
                    let checked_at = unix_millis();
                    let record = fetch(id, previous, checked_at);
                    let _ = reply.send(Message::Fetched {
                        id,
                        generation,
                        record,
                    });
                });
            if spawned.is_ok() {
                entry.loading = true;
                self.loading += 1;
            } else {
                self.finish(id, None);
            }
        }
    }

    fn finish(&mut self, id: Profile, record: Option<Record>) {
        let entry = self.entries.get_mut(&id).unwrap();
        entry.loading = false;
        let wait = if let Some(record) = record {
            let now = unix_millis();
            let saved = store_record(&self.root, id, &record, now).unwrap_or(record);
            let wait = saved.fresh_for(id.0, now);
            entry.record = Some(saved);
            wait
        } else {
            match id.0 {
                Provider::Ely => ELY_RETRY_AFTER,
                Provider::Microsoft => MICROSOFT_REFRESH_INTERVAL,
            }
        };
        entry.ready_at = Instant::now() + wait;
        self.publish(id);
    }

    fn publish(&self, id: Profile) {
        let entry = &self.entries[&id];
        let pixels = entry
            .record
            .as_ref()
            .and_then(|record| match &record.image {
                Image::NoSkin => None,
                Image::Skin { rgba, .. } => Some(Arc::from(rgba.as_slice())),
            });
        self.shared.faces.lock().unwrap().insert(
            id,
            View {
                pixels,
                request_at: Some(entry.ready_at),
            },
        );
        let window = self.shared.window.lock().unwrap().upgrade();
        if let Some(window) = window {
            window.request_redraw();
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Record {
    version: u8,
    checked_at: u64,
    image: Image,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Image {
    NoSkin,
    Skin { url: String, rgba: Vec<u8> },
}

impl Record {
    fn fresh_for(&self, provider: Provider, now: u64) -> Duration {
        let lifetime = match provider {
            Provider::Ely => ELY_FRESH_FOR,
            Provider::Microsoft => MICROSOFT_REFRESH_INTERVAL,
        };
        now.checked_sub(self.checked_at)
            .map_or(Duration::ZERO, |age| {
                lifetime.saturating_sub(Duration::from_millis(age))
            })
    }

    fn valid(&self, provider: Provider) -> bool {
        self.version == CACHE_VERSION
            && self.checked_at != 0
            && match &self.image {
                Image::NoSkin => true,
                Image::Skin { url, rgba } => {
                    let normalized = match provider {
                        Provider::Ely => ely_texture_url(url),
                        Provider::Microsoft => minecraft_texture_url(url),
                    };
                    rgba.len() == ACCOUNT_FACE_BYTES && normalized.as_ref() == Some(url)
                }
            }
    }
}

fn refresh(
    provider: Provider,
    previous: Option<Record>,
    checked_at: u64,
    profile: impl FnOnce() -> Option<Option<String>>,
    download: impl FnOnce(&str) -> Option<Vec<u8>>,
) -> Option<Record> {
    let image = match profile()? {
        None => Image::NoSkin,
        Some(url) => {
            let rgba = match previous.map(|record| record.image) {
                Some(Image::Skin { url: cached, rgba }) if cached == url => rgba,
                _ => download(&url)?,
            };
            Image::Skin { url, rgba }
        }
    };
    let record = Record {
        version: CACHE_VERSION,
        checked_at,
        image,
    };
    record.valid(provider).then_some(record)
}

fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |elapsed| elapsed.as_millis() as u64)
}

fn cache_dir(root: &Path, provider: Provider) -> PathBuf {
    root.join(match provider {
        Provider::Ely => "ely-avatars",
        Provider::Microsoft => "microsoft-avatars",
    })
}

fn record_path(root: &Path, (provider, id): Profile) -> PathBuf {
    cache_dir(root, provider).join(format!("{id:032x}.json"))
}

fn read_record(root: &Path, profile: Profile) -> Option<Record> {
    let mut bytes = Vec::new();
    File::open(record_path(root, profile))
        .ok()?
        .take(MAX_RECORD_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return None;
    }
    let record: Record = serde_json::from_slice(&bytes).ok()?;
    record.valid(profile.0).then_some(record)
}

fn with_cache_lock<T>(root: &Path, operation: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    fs::create_dir_all(root)?;
    // One stable lock for brief disk updates, including removals. No network
    // work or UI access happens with this lock held.
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("write.lock"))?;
    lock.lock()?;
    operation()
}

/// If another client already checked this account more recently, use its result
/// both on disk and in memory.
fn store_record(root: &Path, profile: Profile, record: &Record, now: u64) -> io::Result<Record> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    let (provider, id) = profile;
    let dir = cache_dir(root, provider);
    with_cache_lock(&dir, || {
        let path = record_path(root, profile);
        if let Some(saved) = read_record(root, profile)
            && (record.checked_at..=now).contains(&saved.checked_at)
        {
            return Ok(saved);
        }
        let unique = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let temporary = dir.join(format!(
            ".{id:032x}-{}-{now}-{unique}.tmp",
            std::process::id()
        ));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)?;
        let result: io::Result<()> = (|| {
            serde_json::to_writer(&mut file, record)?;
            file.sync_all()
        })();
        drop(file);
        // Windows' std rename replaces the old file without deleting it first.
        if let Err(error) = result.and_then(|()| fs::rename(&temporary, path)) {
            let _ = fs::remove_file(temporary);
            return Err(error);
        }
        Ok(record.clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "horizon-ely-avatars-{}-{}-{}",
                std::process::id(),
                unix_millis(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn skin_url(hash: u128) -> String {
        format!("https://ely.by/storage/skins/{hash:032x}.png")
    }

    fn skin(checked_at: u64, hash: u128, byte: u8) -> Record {
        Record {
            version: 1,
            checked_at,
            image: Image::Skin {
                url: skin_url(hash),
                rgba: vec![byte; 512],
            },
        }
    }

    #[test]
    fn refresh_only_downloads_new_images_and_keeps_the_last_valid_face_on_error() {
        let root = Scratch::new();
        let id = (Provider::Ely, 7);
        let shared = Arc::new(Shared::default());
        let mut worker = Worker::new(root.0.clone(), shared.clone());
        worker.sync_accounts(vec![id], None);
        worker.finish(id, Some(skin(100, 10, 20)));

        let previous = worker.entries[&id].record.clone();
        let same = refresh(
            Provider::Ely,
            previous.clone(),
            200,
            || Some(Some(skin_url(10))),
            |_| {
                panic!("the cached skin should not be downloaded again");
            },
        )
        .unwrap();
        assert_eq!(same.checked_at, 200);
        worker.finish(id, Some(same));

        let failed = refresh(
            Provider::Ely,
            previous.clone(),
            300,
            || Some(Some(skin_url(11))),
            |_| None,
        );
        let before = Instant::now();
        worker.finish(id, failed);
        assert!(worker.entries[&id].ready_at >= before + Duration::from_secs(60));
        assert_eq!(
            shared.faces.lock().unwrap()[&id].pixels.as_deref(),
            Some(&[20; 512][..])
        );
        let saved = read_record(&root.0, id).unwrap();
        let updated = refresh(
            Provider::Ely,
            Some(saved),
            400,
            || Some(Some(skin_url(11))),
            |url| {
                assert_eq!(url, skin_url(11));
                Some(vec![35; 512])
            },
        );
        worker.finish(id, updated);
        assert_eq!(
            shared.faces.lock().unwrap()[&id].pixels.as_deref(),
            Some(&[35; 512][..])
        );

        let no_skin = refresh(
            Provider::Ely,
            previous,
            500,
            || Some(None),
            |_| {
                panic!("a profile without a skin should not download a texture");
            },
        );
        worker.finish(id, no_skin);
        assert!(shared.faces.lock().unwrap()[&id].pixels.is_none());
        let saved = read_record(&root.0, id).unwrap();
        assert!(matches!(saved.image, Image::NoSkin));
    }

    #[test]
    fn restarts_hydrate_valid_faces_and_only_queue_entries_that_need_a_check() {
        let root = Scratch::new();
        let now = unix_millis();
        let ely = |id| (Provider::Ely, id);
        for (id, checked_at) in [(1, now), (2, now - 600_000), (3, now + 600_000)] {
            store_record(&root.0, ely(id), &skin(checked_at, id, id as u8), now).unwrap();
        }
        let no_skin = refresh(Provider::Ely, None, now, || Some(None), |_| unreachable!()).unwrap();
        store_record(&root.0, ely(7), &no_skin, now).unwrap();
        fs::write(record_path(&root.0, ely(4)), b"{").unwrap();
        fs::write(record_path(&root.0, ely(5)), vec![b' '; 4097]).unwrap();

        let shared = Arc::new(Shared::default());
        let mut worker = Worker::new(root.0.clone(), shared.clone());
        let ids = [2, 1, 3, 4, 5, 6, 7].map(ely).to_vec();
        worker.sync_accounts(ids.clone(), None);
        worker.sync_accounts(ids, None);
        assert_eq!(worker.pending, VecDeque::from([2, 3, 4, 5, 6].map(ely)));
        let faces = shared.faces.lock().unwrap();
        for id in 1..=3 {
            assert_eq!(
                faces[&ely(id)].pixels.as_deref(),
                Some(&[id as u8; 512][..])
            );
        }
        for id in 4..=7 {
            assert!(faces[&ely(id)].pixels.is_none());
        }
    }

    #[test]
    fn microsoft_and_ely_faces_with_the_same_uuid_are_cached_separately() {
        let root = Scratch::new();
        let now = unix_millis();
        let ely = (Provider::Ely, 1);
        let microsoft = (Provider::Microsoft, 1);
        let shared = Arc::new(Shared::default());
        let mut worker = Worker::new(root.0.clone(), shared.clone());
        worker.sync_accounts(vec![ely, microsoft], Some(microsoft));
        assert_eq!(worker.pending.front(), Some(&microsoft));
        let checked_at = now - 31_000;
        worker.finish(ely, Some(skin(checked_at, 1, 20)));
        let record = refresh(
            Provider::Microsoft,
            None,
            checked_at,
            || Some(Some("https://textures.minecraft.net/texture/abc123".into())),
            |_| Some(vec![40; 512]),
        );
        worker.finish(microsoft, record);

        let mut restarted = Worker::new(root.0.clone(), shared.clone());
        restarted.sync_accounts(vec![ely, microsoft], None);
        assert_eq!(restarted.pending, VecDeque::from([microsoft]));
        assert_eq!(
            shared.faces.lock().unwrap()[&microsoft].pixels.as_deref(),
            Some(&[40; 512][..])
        );
        restarted.sync_accounts(vec![ely], None);
        assert!(read_record(&root.0, microsoft).is_none());
        assert_eq!(
            shared.faces.lock().unwrap()[&ely].pixels.as_deref(),
            Some(&[20; 512][..])
        );
        assert!(read_record(&root.0, ely).is_some());
    }

    #[test]
    fn storage_failure_preserves_the_saved_face_and_publishes_the_new_one_in_memory() {
        let root = Scratch::new();
        let now = unix_millis();
        let id = (Provider::Ely, 1);
        store_record(&root.0, id, &skin(now - 10, 1, 20), now).unwrap();
        let lock = cache_dir(&root.0, Provider::Ely).join("write.lock");
        fs::remove_file(&lock).unwrap();
        fs::create_dir(&lock).unwrap();
        let shared = Arc::new(Shared::default());
        let mut worker = Worker::new(root.0.clone(), shared.clone());
        worker.sync_accounts(vec![id], None);
        worker.finish(id, Some(skin(now, 2, 40)));
        assert_eq!(
            shared.faces.lock().unwrap()[&id].pixels.as_deref(),
            Some(&[40; 512][..])
        );
        assert_eq!(read_record(&root.0, id).unwrap().checked_at, now - 10);
    }

    #[test]
    fn old_results_cannot_replace_a_newer_record_or_revive_a_removed_account() {
        let root = Scratch::new();
        let id = (Provider::Ely, 18);
        store_record(&root.0, id, &skin(200, 2, 42), 210).unwrap();
        let kept = store_record(&root.0, id, &skin(100, 1, 10), 220).unwrap();
        assert_eq!(kept.checked_at, 200);
        assert_eq!(read_record(&root.0, id).unwrap().checked_at, 200);

        let shared = Arc::new(Shared::default());
        let mut worker = Worker::new(root.0.clone(), shared.clone());
        worker.sync_accounts(vec![id], None);
        let removed_generation = worker.entries[&id].generation;
        assert_eq!(worker.pending.pop_front(), Some(id));
        worker.entries.get_mut(&id).unwrap().loading = true;
        worker.loading = 1;
        worker.sync_accounts(vec![], None);
        worker.sync_accounts(vec![id], None);
        worker.handle(Message::Fetched {
            id,
            generation: removed_generation,
            record: Some(skin(230, 3, 50)),
        });
        assert!(shared.faces.lock().unwrap()[&id].pixels.is_none());
        assert!(!record_path(&root.0, id).exists());
    }

    #[test]
    fn preload_processes_the_whole_queue_with_four_downloads_at_a_time() {
        let root = Scratch::new();
        let (send, receive) = mpsc::channel();
        let send = Arc::new(send);
        let weak_send = Arc::downgrade(&send);
        let (started, starts) = mpsc::channel();
        let (may_finish, permits) = mpsc::channel();
        let permits = Arc::new(Mutex::new(permits));
        let mut worker = Worker::new(root.0.clone(), Arc::default());
        let job = std::thread::spawn(move || {
            worker.run(receive, weak_send, move |(_, id), _, checked_at| {
                started.send(id).unwrap();
                permits.lock().unwrap().recv().ok()?;
                Some(skin(checked_at, id, id as u8))
            });
        });
        send.send(Message::Accounts {
            ids: [9, 1, 2, 3, 4, 5].map(|id| (Provider::Ely, id)).to_vec(),
            signed_in: None,
        })
        .unwrap();

        let next = || starts.recv_timeout(Duration::from_secs(5)).unwrap();
        let first: HashSet<_> = (0..4).map(|_| next()).collect();
        assert_eq!(first, HashSet::from([9, 1, 2, 3]));
        assert!(starts.try_recv().is_err());
        for _ in 0..4 {
            may_finish.send(()).unwrap();
        }
        assert_eq!(HashSet::from([next(), next()]), HashSet::from([4, 5]));
        for _ in 0..2 {
            may_finish.send(()).unwrap();
        }
        drop(send);
        job.join().unwrap();
        for id in [9, 1, 2, 3, 4, 5] {
            assert!(read_record(&root.0, (Provider::Ely, id)).is_some());
        }
    }
}
