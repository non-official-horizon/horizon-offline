use super::{Game, Options, Title};
use horizon_account_manager::{
    Error, Key,
    ely::{self, BrowserMessages},
    microsoft::{self, Verification},
    sign_in::{Attempt, Provider},
};
use std::sync::{
    Arc,
    mpsc::{self, Receiver, TryRecvError},
};

pub(super) struct SignIn {
    // The receiver and attempt are unique to this invocation. Replacing the
    // handle drops the old receiver, so a late result cannot select a row.
    attempt: Arc<Attempt>,
    provider: Provider,
    result: Receiver<Result<Key, Error>>,
    verification: Receiver<Verification>,
}

impl Drop for SignIn {
    fn drop(&mut self) {
        self.attempt.cancel();
    }
}

impl SignIn {
    pub(super) fn finish_on_exit(job: &mut Option<Self>) {
        if let Some(job) = job.take()
            && !job.attempt.cancel()
            && job.attempt.committing()
        {
            // Committing already holds the document lock and has no provider
            // calls left. Give the file replacement time to finish on exit.
            let _ = job.result.recv();
        }
    }

    pub(super) fn start(
        job: &mut Option<Self>,
        options: &mut Options,
        title: &mut Title,
        window: Option<Arc<winit::window::Window>>,
        provider: Provider,
        expected: Option<u128>,
    ) {
        if job.is_some() || !options.accounts_available() {
            return;
        }
        let Some(mut manager) = options.offline_accounts.clone() else {
            return;
        };
        let attempt = Arc::new(Attempt::default());
        let work = attempt.clone();
        let (send, result) = mpsc::channel();
        let (show_code, verification) = mpsc::channel();
        let browser_available = !options.offscreen;
        let tr = horizon_client::lang::get;
        let messages = (provider == Provider::Ely).then(|| BrowserMessages {
            success: tr("horizon.accounts.ely.browser_success"),
            failure: tr("horizon.accounts.ely.browser_failure"),
            denied: tr("horizon.accounts.ely.denied"),
            invalid: tr("horizon.accounts.ely.callback"),
        });
        let spawn = std::thread::Builder::new()
            .name("Account sign-in".into())
            .spawn(move || {
                let response = if let Some(messages) = messages {
                    manager.sign_in_ely(
                        expected,
                        &work,
                        |url| browser_available && open::that_detached(url).is_ok(),
                        messages,
                    )
                } else {
                    manager.sign_in_microsoft(expected, &work, |code| {
                        if show_code.send(code).is_ok()
                            && let Some(window) = &window
                        {
                            window.request_redraw();
                        }
                    })
                };
                if send.send(response).is_ok()
                    && let Some(window) = window
                {
                    window.request_redraw();
                }
            });
        if spawn.is_ok() {
            *job = Some(Self {
                attempt,
                provider,
                result,
                verification,
            });
            title.accounts_working(provider, false);
        } else {
            let error = match provider {
                Provider::Ely => Error::Ely(ely::Error::Listen),
                Provider::Microsoft => Error::Microsoft(microsoft::Error::Response),
            };
            Self::finish(options, title, Err(error));
        }
    }

    pub(super) fn cancel(job: &mut Option<Self>, options: &mut Options, title: &mut Title) {
        if let Some(sign_in) = job.as_ref()
            && sign_in.attempt.cancel()
        {
            let error = sign_in.provider.cancelled();
            *job = None;
            Self::finish(options, title, Err(error));
        }
    }

    pub(super) fn poll(
        job: &mut Option<Self>,
        options: &mut Options,
        title: Option<&mut Title>,
        window: Option<&winit::window::Window>,
    ) {
        let Some(sign_in) = job.as_ref() else { return };
        let Some(title) = title.filter(|title| title.accounts_waiting()) else {
            *job = None;
            return;
        };
        let result = match sign_in.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => Err(Error::Storage),
            Err(TryRecvError::Empty) => {
                if sign_in.attempt.committing() {
                    title.accounts_working(sign_in.provider, true);
                } else if let Ok(verification) = sign_in.verification.try_recv() {
                    title.accounts_verification(verification);
                    if let Some(window) = window {
                        window.request_redraw();
                    }
                }
                return;
            }
        };
        *job = None;
        Self::finish(options, title, result);
        if let Some(window) = window {
            window.request_redraw();
            if !window.has_focus() {
                window
                    .request_user_attention(Some(winit::window::UserAttentionType::Informational));
            }
        }
    }

    fn finish(options: &mut Options, title: &mut Title, result: Result<Key, Error>) {
        let Some(manager) = &mut options.offline_accounts else {
            return;
        };
        manager.refresh();
        let signed_in = result.as_ref().ok().and_then(Key::online_profile);
        let active_microsoft = matches!(&result, Ok(Key::Microsoft { uuid }) if Some(*uuid) == options.active_microsoft);
        title.accounts_finished(manager, result);
        options.sync_account_avatars(signed_in);
        if active_microsoft {
            options.sync_microsoft_account(!title.accounts_in_world());
        }
        if !title.accounts_in_world() {
            options.sync_ely_name();
            title.update_user(|| options.player_name());
        }
    }
}

impl Game<'_> {
    pub(super) fn start_account_sign_in(&mut self, provider: Provider, expected: Option<u128>) {
        let title = if self.screen == super::Screen::Accounts {
            &mut self.world_accounts
        } else {
            &mut self.title
        };
        if let Some(title) = title {
            SignIn::start(
                &mut self.account_sign_in,
                &mut self.options,
                title,
                self.window.clone(),
                provider,
                expected,
            );
        }
    }

    pub(super) fn cancel_account_sign_in(&mut self) {
        let title = if self.screen == super::Screen::Accounts {
            &mut self.world_accounts
        } else {
            &mut self.title
        };
        if let Some(title) = title {
            SignIn::cancel(&mut self.account_sign_in, &mut self.options, title);
        }
    }

    pub(super) fn poll_account_sign_in(&mut self) {
        let title = if self.screen == super::Screen::Accounts {
            &mut self.world_accounts
        } else {
            &mut self.title
        };
        SignIn::poll(
            &mut self.account_sign_in,
            &mut self.options,
            title.as_mut(),
            self.window.as_deref(),
        );
    }
}

impl super::Options {
    pub(super) fn load_accounts(&mut self, player_dir: std::path::PathBuf) {
        let manager = horizon_account_manager::Manager::open(player_dir);
        // An explicit --name always selects a Local identity for this run.
        if self.player_name.is_none() {
            self.player_name = Some(manager.default_name().to_owned());
            self.set_active_provider(manager.default_key());
        }
        self.offline_accounts = Some(manager);
    }

    pub(super) fn set_active_provider(&mut self, key: &Key) {
        self.active_ely = match key {
            Key::Ely { uuid } => Some(*uuid),
            _ => None,
        };
        self.active_microsoft = match key {
            Key::Microsoft { uuid } => Some(*uuid),
            _ => None,
        };
    }

    pub(super) fn sync_microsoft_account(&mut self, update_name: bool) {
        let Some(manager) = &self.offline_accounts else {
            return;
        };
        if let Some(uuid) = self.active_microsoft
            && let Some(name) = manager.microsoft_name(uuid)
        {
            if update_name {
                self.player_name = Some(name);
            } else if name != self.player_name() {
                return;
            }
        }
        horizon_client::auth::select_managed_account(
            manager,
            self.player_name(),
            self.active_microsoft,
        );
    }

    pub(super) fn sync_account_avatars(&self, signed_in: Option<(Provider, u128)>) {
        if !self.accounts_available() {
            return;
        }
        let (Some(avatars), Some(manager)) = (&self.account_avatars, &self.offline_accounts) else {
            return;
        };
        if manager.read_error().is_some() {
            return;
        }
        let mut ids: Vec<_> = manager.online_profiles().collect();
        let active = self.active_account().online_profile();
        if let Some(index) = ids.iter().position(|id| Some(*id) == active) {
            ids.swap(0, index);
        }
        avatars.sync_accounts(ids, signed_in);
    }

    /// A provider rename never changes the identity of an open local world.
    pub(super) fn sync_ely_name(&mut self) {
        if let Some(uuid) = self.active_ely.filter(|_| !self.split_guest)
            && let Some(name) = self
                .offline_accounts
                .as_ref()
                .and_then(|manager| manager.ely_name(uuid))
        {
            self.player_name = Some(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_ely_credentials_keep_the_default_identity_unless_cli_overrides_it() {
        let dir = std::env::temp_dir().join(format!("horizon-ely-default-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("horizon-accounts.json");
        let stored = r#"{"version":2,
            "default":{"provider":"ely","uuid":"00000000000000000000000000000001"},
            "accounts":[
                {"provider":"local","name":"Ab"},
                {"provider":"ely","name":"Ab","uuid":"00000000000000000000000000000001","credentials":"unreadable"}
            ]}"#;
        std::fs::write(&path, stored).unwrap();
        let mut default = Options::parse(std::iter::empty()).unwrap().unwrap();
        default.load_accounts(dir.clone());
        assert_eq!(default.player_name(), "Ab");
        assert_eq!(default.active_account(), Key::Ely { uuid: 1 });
        assert!(default.accounts_available());

        let mut overridden = Options::parse(["--name", "Ab"].into_iter().map(str::to_owned))
            .unwrap()
            .unwrap();
        overridden.load_accounts(dir.clone());
        assert_eq!(overridden.player_name(), "Ab");
        assert_eq!(overridden.active_account(), Key::local("Ab"));
        assert_eq!(std::fs::read_to_string(path).unwrap(), stored);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
