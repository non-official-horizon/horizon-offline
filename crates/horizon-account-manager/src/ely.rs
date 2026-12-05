//! Desktop OAuth and Minecraft session service for Ely.by.
use crate::{
    Key, Manager, Record,
    credentials::{self, Credentials},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::atomic::{AtomicU8, Ordering},
    time::{Duration, Instant, SystemTime},
};
use url::Url;
use zeroize::Zeroizing;

const ISSUER: &str = "https://account.ely.by";
const AUTHORIZE: &str = "https://account.ely.by/oauth2/v1";
struct Endpoints<'a> {
    token: &'a str,
    profile: &'a str,
    join: &'a str,
}

const ELY: Endpoints<'static> = Endpoints {
    token: "https://account.ely.by/api/oauth2/v1/token",
    profile: "https://account.ely.by/api/account/v1/info",
    join: "https://authserver.ely.by/session/join",
};
const SCOPE: &str = "account_info offline_access minecraft_server_session";
const PATH: &str = "/oauth/ely";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Unsupported,
    NotConfigured,
    Browser,
    Listen,
    Timeout,
    Cancelled,
    Denied,
    Callback,
    Network,
    Client,
    Response,
    Profile,
    WrongAccount,
    SignInAgain,
    Storage,
    NameChanged,
    Join,
}

impl Error {
    pub fn key(self) -> &'static str {
        match self {
            Self::Unsupported => "horizon.accounts.ely.unsupported",
            Self::NotConfigured => "horizon.accounts.ely.not_configured",
            Self::Browser => "horizon.accounts.ely.browser",
            Self::Listen => "horizon.accounts.ely.listen",
            Self::Timeout => "horizon.accounts.ely.timeout",
            Self::Cancelled => "horizon.accounts.ely.cancelled",
            Self::Denied => "horizon.accounts.ely.denied",
            Self::Callback => "horizon.accounts.ely.callback",
            Self::Network => "horizon.accounts.ely.network",
            Self::Client => "horizon.accounts.ely.client",
            Self::Response => "horizon.accounts.ely.response",
            Self::Profile => "horizon.accounts.ely.profile",
            Self::WrongAccount => "horizon.accounts.ely.wrong_account",
            Self::SignInAgain => "horizon.accounts.ely.sign_in_again",
            Self::Storage => "horizon.accounts.storage_error",
            Self::NameChanged => "horizon.accounts.ely.name_changed",
            Self::Join => "horizon.accounts.ely.join",
        }
    }
}

pub(super) fn client_id() -> Result<&'static str, Error> {
    if !cfg!(windows) {
        return Err(Error::Unsupported);
    }
    option_env!("HORIZON_ELY_CLIENT_ID")
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or(Error::NotConfigured)
}

pub(super) fn valid_name(name: &str) -> bool {
    (1..=16).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The only transition to committing competes atomically with cancellation.
#[derive(Default)]
pub struct Attempt(AtomicU8);

impl Attempt {
    pub fn cancel(&self) -> bool {
        self.0
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub fn committing(&self) -> bool {
        self.0.load(Ordering::Acquire) == 2
    }

    fn check(&self) -> Result<(), Error> {
        if self.0.load(Ordering::Acquire) == 1 {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    fn commit(&self) -> Result<(), crate::Error> {
        self.0
            .compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| crate::Error::Ely(Error::Cancelled))
    }
}

/// Text is supplied by the game so the callback uses the selected language.
pub struct BrowserMessages {
    pub success: String,
    pub failure: String,
    pub denied: String,
    pub invalid: String,
}

impl Manager {
    /// Blocking. The browser opener gets only the public authorization URL.
    pub fn sign_in_ely(
        &mut self,
        expected: Option<u128>,
        attempt: &Attempt,
        open_browser: impl FnOnce(&str) -> bool,
        messages: BrowserMessages,
    ) -> Result<Key, crate::Error> {
        self.sign_in_with(
            client_id().map_err(crate::Error::Ely)?,
            &ELY,
            expected,
            attempt,
            open_browser,
            messages,
        )
        .map_err(crate::Error::Ely)
    }

    fn sign_in_with(
        &mut self,
        id: &str,
        endpoints: &Endpoints<'_>,
        expected: Option<u128>,
        attempt: &Attempt,
        open_browser: impl FnOnce(&str) -> bool,
        messages: BrowserMessages,
    ) -> Result<Key, Error> {
        attempt.check()?;
        let flow = Flow::new(id)?;
        attempt.check()?;
        if !open_browser(flow.authorization.as_str()) {
            return Err(Error::Browser);
        }
        let (code, mut browser) = flow.wait(attempt, &messages, Duration::from_secs(300))?;
        drop(flow.listener);
        let result = (|| -> Result<_, Error> {
            attempt.check()?;
            // A reauthorization already knows which account may be updated.
            // Hold its lock during the grant, just like a renewal.
            let lock = expected
                .map(|uuid| self.lock_account(uuid))
                .transpose()
                .map_err(|_| Error::Storage)?;
            attempt.check()?;
            if let Some(uuid) = expected {
                let doc = self.read_current().map_err(|_| Error::Storage)?;
                doc.index(&Key::Ely { uuid })
                    .map_err(|_| Error::SignInAgain)?;
            }
            let http = agent();
            let tokens = token_request(
                &http,
                endpoints.token,
                id,
                &[
                    ("grant_type", "authorization_code"),
                    ("code", &code),
                    ("redirect_uri", &flow.redirect),
                    ("code_verifier", &flow.verifier),
                ],
                None,
            )?;
            attempt.check()?;
            let (uuid, name) = profile(&http, endpoints.profile, &tokens.access_token)?;
            if expected.is_some_and(|expected| uuid != expected) {
                return Err(Error::WrongAccount);
            }
            attempt.check()?;
            let _account = match lock {
                Some(lock) => lock,
                None => self.lock_account(uuid).map_err(|_| Error::Storage)?,
            };
            self.store_ely(
                uuid,
                name,
                tokens.credentials(uuid, id),
                expected.is_some(),
                attempt,
            )
            .map_err(|err| match err {
                crate::Error::Ely(error) => error,
                crate::Error::MissingAccount => Error::SignInAgain,
                _ => Error::Storage,
            })?;
            Ok(Key::Ely { uuid })
        })();
        let (status, body) = if result.is_ok() {
            (200, &messages.success)
        } else {
            (400, &messages.failure)
        };
        reply(&mut browser, status, body);
        result
    }

    /// The caller holds the account lock through this transaction.
    fn store_ely(
        &mut self,
        uuid: u128,
        name: String,
        value: Credentials,
        existing: bool,
        attempt: &Attempt,
    ) -> Result<(), crate::Error> {
        attempt.check().map_err(crate::Error::Ely)?;
        let credentials = credentials::seal(&value).map_err(crate::Error::Ely)?;
        drop(value);
        self.update(|doc| {
            let index = doc.index(&Key::Ely { uuid });
            if existing && index.is_err() {
                return Err(crate::Error::MissingAccount);
            }
            attempt.commit()?;
            let row = Record::Ely {
                name,
                uuid,
                credentials,
            };
            match index {
                Ok(index) => doc.accounts[index] = row,
                Err(_) => doc.accounts.push(row),
            }
            Ok(())
        })
    }

    /// Snapshot the latest name for a new external connection. A missing row
    /// does not prevent a previously selected identity from joining offline.
    pub fn ely_name(&self, uuid: u128) -> Option<String> {
        let doc = self.read_current().ok()?;
        Some(
            doc.accounts[doc.index(&Key::Ely { uuid }).ok()?]
                .name()
                .to_owned(),
        )
    }

    /// Blocking, called only when the server actually requests authentication.
    pub fn join_ely(
        &mut self,
        uuid: u128,
        name: &str,
        hash: &str,
        cancelled: impl Fn() -> bool,
    ) -> Result<(), Error> {
        self.join_with(client_id()?, &ELY, uuid, name, hash, cancelled)
    }

    fn join_with(
        &mut self,
        id: &str,
        endpoints: &Endpoints<'_>,
        uuid: u128,
        name: &str,
        hash: &str,
        cancelled: impl Fn() -> bool,
    ) -> Result<(), Error> {
        let check = || {
            if cancelled() {
                Err(Error::Cancelled)
            } else {
                Ok(())
            }
        };
        check()?;
        let _account = self.lock_account(uuid).map_err(|_| Error::Storage)?;
        check()?;
        let doc = self.read_current().map_err(|_| Error::Storage)?;
        let index = doc
            .index(&Key::Ely { uuid })
            .map_err(|_| Error::SignInAgain)?;
        let Record::Ely {
            name: current,
            credentials: block,
            ..
        } = &doc.accounts[index]
        else {
            return Err(Error::SignInAgain);
        };
        if current != name {
            return Err(Error::NameChanged);
        }
        let value = credentials::open_for(uuid, id, block)?;
        let http = agent();
        if value.expires_at > now().saturating_add(60) {
            match join(&http, endpoints.join, uuid, &value.access_token, hash) {
                Err(Error::SignInAgain) => {}
                result => return result.and_then(|()| check()),
            }
        }
        check()?;
        let tokens = token_request(
            &http,
            endpoints.token,
            id,
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", &value.refresh_token),
                ("scope", SCOPE),
            ],
            Some(&value.refresh_token),
        );
        let renewed = match tokens {
            Ok(tokens) => tokens.credentials(uuid, id),
            Err(Error::SignInAgain) => {
                self.replace_ely(uuid, block, current.clone(), serde_json::Value::Null)?;
                return Err(Error::SignInAgain);
            }
            Err(error) => return Err(error),
        };
        // Once the provider may have rotated the refresh token, finish the
        // transaction even if the game has already cancelled the connection.
        let (actual, updated_name) = match profile(&http, endpoints.profile, &renewed.access_token)
        {
            Err(Error::Network) => profile(&http, endpoints.profile, &renewed.access_token)?,
            result => result?,
        };
        if actual != uuid {
            return Err(Error::WrongAccount);
        }
        self.replace_ely(
            uuid,
            block,
            updated_name.clone(),
            credentials::seal(&renewed)?,
        )?;
        if updated_name != name {
            return Err(Error::NameChanged);
        }
        check()?;
        join(&http, endpoints.join, uuid, &renewed.access_token, hash).and_then(|()| check())
    }

    fn replace_ely(
        &mut self,
        uuid: u128,
        previous: &serde_json::Value,
        name: String,
        credentials: serde_json::Value,
    ) -> Result<(), Error> {
        self.update(|doc| {
            let index = doc.index(&Key::Ely { uuid })?;
            let row = &mut doc.accounts[index];
            if !matches!(row, Record::Ely { credentials, .. } if credentials == previous) {
                return Err(crate::Error::MissingAccount);
            }
            *row = Record::Ely {
                name,
                uuid,
                credentials,
            };
            Ok(())
        })
        .map_err(|error| match error {
            crate::Error::MissingAccount => Error::SignInAgain,
            _ => Error::Storage,
        })
    }
}

struct Flow {
    listener: TcpListener,
    state: String,
    verifier: Zeroizing<String>,
    redirect: String,
    authorization: Url,
}

fn nonce() -> Result<String, Error> {
    let mut bytes = Zeroizing::new([0; 32]);
    getrandom::fill(bytes.as_mut()).map_err(|_| Error::Listen)?;
    Ok(URL_SAFE_NO_PAD.encode(&*bytes))
}

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

impl Flow {
    fn new(id: &str) -> Result<Self, Error> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| Error::Listen)?;
        listener.set_nonblocking(true).map_err(|_| Error::Listen)?;
        let address = listener.local_addr().map_err(|_| Error::Listen)?;
        let redirect = format!("http://{address}{PATH}");
        let verifier = Zeroizing::new(nonce()?);
        let state = nonce()?;
        let mut authorization = Url::parse(AUTHORIZE).expect("constant URL");
        authorization.query_pairs_mut().extend_pairs([
            ("client_id", id),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("code_challenge", &challenge(&verifier)),
            ("code_challenge_method", "S256"),
            ("scope", SCOPE),
            ("state", &state),
            ("prompt", "select_account"),
        ]);
        Ok(Self {
            listener,
            state,
            verifier,
            redirect,
            authorization,
        })
    }

    fn wait(
        &self,
        attempt: &Attempt,
        messages: &BrowserMessages,
        timeout: Duration,
    ) -> Result<(Zeroizing<String>, TcpStream), Error> {
        attempt.check()?;
        let deadline = Instant::now() + timeout;
        let host = self
            .listener
            .local_addr()
            .map_err(|_| Error::Listen)?
            .to_string();
        let mut rejected = false;
        while Instant::now() < deadline {
            attempt.check()?;
            match self.listener.accept() {
                Ok((mut socket, _)) => {
                    let headers = read_headers(&mut socket, attempt, deadline);
                    match headers
                        .as_deref()
                        .map_or(Ok(None), |text| callback(text, &host, &self.state))
                    {
                        Ok(Some(code)) => return Ok((code, socket)),
                        Err(Error::Denied) => {
                            reply(&mut socket, 200, &messages.denied);
                            return Err(Error::Denied);
                        }
                        result @ (Err(Error::Callback) | Ok(None)) => {
                            rejected |= result.is_err();
                            reply(&mut socket, 400, &messages.invalid);
                        }
                        Err(error) => {
                            reply(&mut socket, 400, &messages.failure);
                            return Err(error);
                        }
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(25))
                }
                Err(_) => return Err(Error::Listen),
            }
        }
        Err(if rejected {
            Error::Callback
        } else {
            Error::Timeout
        })
    }
}

fn read_headers(
    socket: &mut TcpStream,
    attempt: &Attempt,
    deadline: Instant,
) -> Option<Zeroizing<String>> {
    let timeout = Duration::from_millis(100);
    socket.set_nonblocking(false).ok()?;
    socket.set_read_timeout(Some(timeout)).ok()?;
    let deadline = deadline.min(Instant::now() + Duration::from_secs(1));
    let mut bytes = Zeroizing::new(Vec::new());
    let mut chunk = Zeroizing::new([0; 1024]);
    while bytes.len() < 8192 && Instant::now() < deadline && attempt.check().is_ok() {
        match socket.read(chunk.as_mut()) {
            Ok(0) => break,
            Ok(n) => bytes.extend_from_slice(&chunk[..n]),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(_) => break,
        }
        if let Some(end) = bytes.windows(4).position(|s| s == b"\r\n\r\n") {
            return (end + 4 <= 8192)
                .then(|| {
                    std::str::from_utf8(&bytes[..end])
                        .ok()
                        .map(|s| Zeroizing::new(s.to_owned()))
                })
                .flatten();
        }
    }
    None
}

fn callback(headers: &str, host: &str, state: &str) -> Result<Option<Zeroizing<String>>, Error> {
    let mut lines = headers.split("\r\n");
    let mut request = lines.next().unwrap_or_default().split(' ');
    let (method, target, version) = (
        request.next(),
        request.next().unwrap_or_default(),
        request.next(),
    );
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != PATH {
        return Ok(None);
    }
    if method != Some("GET")
        || !matches!(version, Some("HTTP/1.1" | "HTTP/1.0"))
        || request.next().is_some()
        || query.contains('#')
    {
        return Err(Error::Callback);
    }
    let mut authority = None;
    for line in lines {
        let (key, value) = line.split_once(':').ok_or(Error::Callback)?;
        if key.is_empty() || !key.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(Error::Callback);
        }
        if key.eq_ignore_ascii_case("host") && authority.replace(value.trim()).is_some() {
            return Err(Error::Callback);
        }
    }
    if authority != Some(host) {
        return Err(Error::Callback);
    }
    let (mut actual_state, mut iss, mut code, mut error) = (None, None, None, None);
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        let slot = match key.as_ref() {
            "state" => &mut actual_state,
            "iss" => &mut iss,
            "code" => &mut code,
            "error" => &mut error,
            _ => continue,
        };
        if slot.replace(Zeroizing::new(value.into_owned())).is_some() {
            return Err(Error::Callback);
        }
    }
    if actual_state.as_deref().map(String::as_str) != Some(state)
        || iss.as_deref().map(String::as_str) != Some(ISSUER)
    {
        return Err(Error::Callback);
    }
    match (code, error) {
        (Some(code), None) if !code.is_empty() && code.len() <= 4096 => Ok(Some(code)),
        (None, Some(error)) if *error == "access_denied" => Err(Error::Denied),
        (None, Some(error))
            if matches!(error.as_str(), "invalid_client" | "unauthorized_client") =>
        {
            Err(Error::Client)
        }
        (None, Some(error))
            if matches!(error.as_str(), "server_error" | "temporarily_unavailable") =>
        {
            Err(Error::Network)
        }
        _ => Err(Error::Callback),
    }
}

fn reply(socket: &mut TcpStream, status: u16, body: &str) {
    let _ = socket.set_write_timeout(Some(Duration::from_millis(500)));
    let _ = write!(
        socket,
        "HTTP/1.1 {status} Response\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        .max_idle_connections(0)
        .timeout(Duration::from_secs(15))
        .build()
}

fn response(result: Result<ureq::Response, ureq::Error>) -> Result<ureq::Response, Error> {
    match result {
        Ok(response) | Err(ureq::Error::Status(_, response)) => Ok(response),
        Err(ureq::Error::Transport(_)) => Err(Error::Network),
    }
}

fn body(response: ureq::Response) -> Result<Zeroizing<Vec<u8>>, Error> {
    let mut bytes = Zeroizing::new(Vec::new());
    response
        .into_reader()
        .take(65537)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Network)?;
    if bytes.len() > 65536 {
        return Err(Error::Response);
    }
    Ok(bytes)
}

struct Tokens {
    access_token: Zeroizing<String>,
    refresh_token: Zeroizing<String>,
    expires_at: u64,
}

impl Tokens {
    fn credentials(self, uuid: u128, id: &str) -> Credentials {
        Credentials {
            uuid,
            client_id: id.to_owned(),
            access_token: self.access_token.to_string(),
            refresh_token: self.refresh_token.to_string(),
            expires_at: self.expires_at,
        }
    }
}

fn token_request(
    http: &ureq::Agent,
    url: &str,
    id: &str,
    params: &[(&str, &str)],
    previous: Option<&str>,
) -> Result<Tokens, Error> {
    let form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("client_id", id)
        .extend_pairs(params.iter().copied())
        .finish();
    let form = Zeroizing::new(form);
    // A fresh agent is used for code exchange. ureq cannot replay a POST on
    // a stale pooled connection, and redirects are disabled for every grant.
    let reply = response(
        http.post(url)
            .set("Content-Type", "application/x-www-form-urlencoded")
            .send_bytes(form.as_bytes()),
    )?;
    let status = reply.status();
    if status == 429 || status >= 500 {
        return Err(Error::Network);
    }
    let bytes = body(reply)?;
    if status != 200 {
        #[derive(Deserialize)]
        struct Failure<'a> {
            error: &'a str,
        }
        let failure = serde_json::from_slice::<Failure>(&bytes)
            .ok()
            .map(|v| v.error);
        return Err(match failure {
            Some("invalid_client" | "unauthorized_client") => Error::Client,
            Some("invalid_grant") if previous.is_some() => Error::SignInAgain,
            _ => Error::Response,
        });
    }
    #[derive(Deserialize)]
    struct Grant<'a> {
        token_type: &'a str,
        access_token: &'a str,
        refresh_token: Option<&'a str>,
        expires_in: u64,
    }
    let grant: Grant = serde_json::from_slice(&bytes).map_err(|_| Error::Response)?;
    let refresh = grant
        .refresh_token
        .or(previous)
        .filter(|value| !value.is_empty())
        .ok_or(Error::Response)?;
    let expires_at = now().checked_add(grant.expires_in).ok_or(Error::Response)?;
    if !grant.token_type.eq_ignore_ascii_case("bearer")
        || grant.expires_in == 0
        || !valid_token(grant.access_token)
        || !valid_token(refresh)
    {
        return Err(Error::Response);
    }
    Ok(Tokens {
        access_token: Zeroizing::new(grant.access_token.to_owned()),
        refresh_token: Zeroizing::new(refresh.to_owned()),
        expires_at,
    })
}

fn valid_token(token: &str) -> bool {
    !token.is_empty() && token.bytes().all(|byte| byte.is_ascii_graphic())
}

fn profile(http: &ureq::Agent, url: &str, token: &str) -> Result<(u128, String), Error> {
    let authorization = Zeroizing::new(format!("Bearer {token}"));
    let reply = response(http.get(url).set("Authorization", &authorization).call())?;
    match reply.status() {
        200 => {}
        401 | 403 => return Err(Error::SignInAgain),
        429 | 500.. => return Err(Error::Network),
        _ => return Err(Error::Profile),
    }
    #[derive(Deserialize)]
    struct Player {
        uuid: String,
        username: String,
    }
    let player: Player = serde_json::from_slice(&body(reply)?).map_err(|_| Error::Profile)?;
    let uuid = crate::uuid::parse(&player.uuid)
        .filter(|uuid| *uuid != 0)
        .ok_or(Error::Profile)?;
    valid_name(&player.username)
        .then_some((uuid, player.username))
        .ok_or(Error::Profile)
}

fn join(
    http: &ureq::Agent,
    endpoint: &str,
    uuid: u128,
    token: &str,
    hash: &str,
) -> Result<(), Error> {
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Join<'a> {
        access_token: &'a str,
        selected_profile: String,
        server_id: &'a str,
    }
    let request = Join {
        access_token: token,
        selected_profile: format!("{uuid:032x}"),
        server_id: hash,
    };
    let json = Zeroizing::new(serde_json::to_vec(&request).map_err(|_| Error::Join)?);
    let reply = response(
        http.post(endpoint)
            .set("Content-Type", "application/json")
            .send_bytes(&json),
    )?;
    match reply.status() {
        200 | 204 => Ok(()),
        401 => Err(Error::SignInAgain),
        400 | 403 => {
            #[derive(Deserialize)]
            struct Failure {
                error: String,
            }
            let bytes = body(reply)?;
            if serde_json::from_slice::<Failure>(&bytes)
                .is_ok_and(|failure| failure.error == "ForbiddenOperationException")
            {
                Err(Error::SignInAgain)
            } else {
                Err(Error::Join)
            }
        }
        429 | 500.. => Err(Error::Network),
        _ => Err(Error::Join),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};

    #[test]
    fn pkce_uses_s256_and_cancel_cannot_cross_the_commit_boundary() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let attempt = Attempt::default();
        assert!(attempt.cancel());
        assert_eq!(attempt.commit(), Err(crate::Error::Ely(Error::Cancelled)));
        let attempt = Attempt::default();
        assert_eq!(attempt.commit(), Ok(()));
        assert!(attempt.committing());
        assert!(!attempt.cancel());
    }

    #[test]
    fn loopback_uses_its_own_port_and_accepts_only_the_current_unambiguous_response() {
        let old = Flow::new("public-id").unwrap();
        let flow = Flow::new("public-id").unwrap();
        let address = flow.listener.local_addr().unwrap();
        let host = address.to_string();
        let params = flow
            .authorization
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(params["redirect_uri"], format!("http://{host}{PATH}"));
        assert_eq!(params["prompt"], "select_account");
        assert_eq!(params["scope"], SCOPE);
        assert!(!params.contains_key("client_secret"));
        assert_ne!(old.state, flow.state);
        assert_ne!(flow.state, *flow.verifier);
        let issue = |target: &str, host: &str| {
            callback(
                &format!("GET {target} HTTP/1.1\r\nHost: {host}"),
                &address.to_string(),
                &flow.state,
            )
        };
        let query = format!("state={}&iss={ISSUER}", flow.state);
        let good = format!("{PATH}?{query}&code=some%2Bcode");
        assert_eq!(*issue(&good, &host).unwrap().unwrap(), "some+code");
        assert!(issue("/favicon.ico", &host).unwrap().is_none());
        assert!(matches!(
            issue(&format!("{PATH}?{query}&error=access_denied"), &host),
            Err(Error::Denied)
        ));
        for bad in [
            format!("{good}&code=duplicate"),
            format!("{good}&error=access_denied"),
            format!("{PATH}?state={}&code=missing-issuer", flow.state),
            format!("{PATH}?state={}&iss={ISSUER}&code=old", old.state),
            format!(
                "{PATH}?state={}&iss=https://elsewhere.invalid&code=one",
                flow.state
            ),
            format!("{good}#fragment"),
        ] {
            assert!(matches!(issue(&bad, &host), Err(Error::Callback)));
        }
        assert!(matches!(
            issue(&good, "localhost:12345"),
            Err(Error::Callback)
        ));
        assert!(matches!(
            callback(
                &format!("GET {good} HTTP/1.1\r\nHost: {host}\r\nHost: {host}"),
                &host,
                &flow.state
            ),
            Err(Error::Callback)
        ));
        let messages = BrowserMessages {
            success: "OK".into(),
            failure: "Error".into(),
            denied: "Denied".into(),
            invalid: "Invalid".into(),
        };
        let attempt = Attempt::default();
        attempt.cancel();
        assert!(matches!(
            flow.wait(&attempt, &messages, Duration::from_secs(3)),
            Err(Error::Cancelled)
        ));
        assert!(matches!(
            flow.wait(&Attempt::default(), &messages, Duration::ZERO),
            Err(Error::Timeout)
        ));
    }

    fn mock(
        status: u16,
        headers: String,
        body: &'static str,
    ) -> (String, std::thread::JoinHandle<(String, Vec<u8>)>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let url = format!("http://{}/mock", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let (mut socket, head, input) = request(&listener);
            respond(&mut socket, status, &headers, body);
            (head, input)
        });
        (url, worker)
    }

    fn request(listener: &TcpListener) -> (TcpStream, String, Vec<u8>) {
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("fixture did not receive a request: {error}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut head = String::new();
        loop {
            let start = head.len();
            assert_ne!(reader.read_line(&mut head).unwrap(), 0);
            if &head[start..] == "\r\n" {
                break;
            }
        }
        let len = head
            .lines()
            .find_map(|line| {
                let (key, value) = line.split_once(':')?;
                key.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().unwrap())
            })
            .unwrap_or_default();
        let mut input = vec![0; len];
        reader.read_exact(&mut input).unwrap();
        (socket, head, input)
    }

    fn respond(socket: &mut TcpStream, status: u16, headers: &str, body: &str) {
        write!(socket, "HTTP/1.1 {status} Response\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}", body.len()).unwrap();
    }

    #[test]
    fn refresh_grant_retains_omitted_token_and_never_follows_a_redirect() {
        let (url, worker) = mock(
            200,
            String::new(),
            r#"{"access_token":"new","token_type":"Bearer","expires_in":3600}"#,
        );
        let params = [
            ("grant_type", "refresh_token"),
            ("refresh_token", "old+secret"),
        ];
        let tokens =
            token_request(&agent(), &url, "public-id", &params, Some("old+secret")).unwrap();
        let (_, request) = worker.join().unwrap();
        let fields =
            url::form_urlencoded::parse(&request).collect::<std::collections::HashMap<_, _>>();
        assert_eq!(fields["client_id"], "public-id");
        assert_eq!(fields["refresh_token"], "old+secret");
        assert!(!fields.contains_key("client_secret"));
        assert_eq!(*tokens.refresh_token, "old+secret");
        assert_eq!(*tokens.access_token, "new");
        assert!(tokens.expires_at >= now() + 3590);
        let sink = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        sink.set_nonblocking(true).unwrap();
        let (url, worker) = mock(
            307,
            format!("Location: http://{}/sink\r\n", sink.local_addr().unwrap()),
            "",
        );
        assert!(matches!(
            token_request(&agent(), &url, "public-id", &params, Some("old+secret")),
            Err(Error::Response)
        ));
        worker.join().unwrap();
        assert!(
            matches!(sink.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
        );
    }

    #[test]
    fn token_errors_distinguish_revocation_from_temporary_outages_and_bad_grants() {
        for (status, body, expected) in [
            (
                400,
                r#"{"error":"invalid_grant","detail":"reflected-token"}"#,
                Error::SignInAgain,
            ),
            (401, r#"{"error":"invalid_client"}"#, Error::Client),
            (429, "", Error::Network),
            (503, "", Error::Network),
            (
                200,
                r#"{"access_token":"access","token_type":"Bearer","expires_in":0}"#,
                Error::Response,
            ),
            (
                200,
                r#"{"access_token":"access","expires_in":60}"#,
                Error::Response,
            ),
        ] {
            let (url, worker) = mock(status, String::new(), body);
            assert!(
                matches!(token_request(&agent(), &url, "public", &[], Some("reflected-token")), Err(error) if error == expected)
            );
            worker.join().unwrap();
        }
    }

    #[test]
    fn profile_accepts_short_names_and_requires_a_real_uuid() {
        let (url, worker) = mock(
            200,
            String::new(),
            r#"{"uuid":"ffc8fdc9-5824-509e-8a57-c99b940fb996","username":"Ab"}"#,
        );
        assert_eq!(
            profile(&agent(), &url, "private"),
            Ok((0xffc8fdc95824509e8a57c99b940fb996, "Ab".into()))
        );
        assert!(
            worker
                .join()
                .unwrap()
                .0
                .contains("Authorization: Bearer private")
        );
        let (url, worker) = mock(200, String::new(), r#"{"username":"Ab"}"#);
        assert_eq!(profile(&agent(), &url, "private"), Err(Error::Profile));
        worker.join().unwrap();
    }

    #[cfg(windows)]
    mod windows {
        use super::*;
        use crate::Change;
        use std::{fs, path::PathBuf, sync::mpsc};

        const ID: &str = "desktop-test";
        const UUID: u128 = 0xffc8fdc95824509e8a57c99b940fb996;
        const ACCOUNT: Key = Key::Ely { uuid: UUID };
        const GRANT: &str = r#"{"access_token":"updated-access","refresh_token":"updated-refresh","token_type":"Bearer","expires_in":3600}"#;

        struct Directory(PathBuf);

        impl Directory {
            fn new() -> Self {
                let path =
                    std::env::temp_dir().join(format!("horizon-ely-test-{}", nonce().unwrap()));
                fs::create_dir(&path).unwrap();
                fs::write(path.join(crate::offline_name::FILE), "name:Ab\n").unwrap();
                Self(path)
            }

            fn open(&self) -> Manager {
                Manager::open(self.0.clone())
            }
        }

        impl Drop for Directory {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        #[test]
        fn browser_sign_in_upserts_the_same_uuid_and_only_reports_success_after_storage() {
            use std::os::windows::fs::OpenOptionsExt;

            let dir = Directory::new();
            let mut manager = dir.open();
            let mut authorize = |expected, profile_body| {
                let (token, token_worker) = mock(200, String::new(), GRANT);
                let (profile, profile_worker) = mock(200, String::new(), profile_body);
                let endpoints = Endpoints {
                    token: &token,
                    profile: &profile,
                    join: "",
                };
                let mut browser = None;
                let mut callback = String::new();
                let result = manager.sign_in_with(ID, &endpoints, expected, &Attempt::default(), |url| {
                    let url = Url::parse(url).unwrap();
                    let fields = url.query_pairs().collect::<std::collections::HashMap<_, _>>();
                    callback = fields["redirect_uri"].to_string();
                    let address = callback.strip_prefix("http://").unwrap().strip_suffix(PATH).unwrap();
                    let mut socket = TcpStream::connect(address).unwrap();
                    socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                    write!(socket, "GET {PATH}?state={}&iss={ISSUER}&code=private-code HTTP/1.1\r\nHost: {address}\r\n\r\n", fields["state"]).unwrap();
                    browser = Some(socket);
                    true
                }, BrowserMessages { success: "saved".into(), failure: "failed".into(), denied: "declined".into(), invalid: "invalid".into() });
                let mut reply = String::new();
                browser.unwrap().read_to_string(&mut reply).unwrap();
                assert!(reply.ends_with(if result.is_ok() { "saved" } else { "failed" }));
                assert!(!reply.contains("private-code") && !reply.contains("updated-access"));
                let (_, token_body) = token_worker.join().unwrap();
                let fields = url::form_urlencoded::parse(&token_body)
                    .collect::<std::collections::HashMap<_, _>>();
                assert_eq!(fields["grant_type"], "authorization_code");
                assert_eq!(fields["redirect_uri"], callback);
                assert_eq!(fields["code"], "private-code");
                assert_eq!(fields["code_verifier"].len(), 43);
                assert!(!fields.contains_key("client_secret"));
                profile_worker.join().unwrap();
                result
            };
            assert_eq!(
                authorize(
                    None,
                    r#"{"uuid":"ffc8fdc9-5824-509e-8a57-c99b940fb996","username":"Ab"}"#
                ),
                Ok(ACCOUNT)
            );
            assert_eq!(
                authorize(
                    Some(UUID),
                    r#"{"uuid":"0123456789abcdef0123456789abcdef","username":"Another"}"#
                ),
                Err(Error::WrongAccount)
            );
            assert_eq!(
                authorize(
                    Some(UUID),
                    r#"{"uuid":"ffc8fdc95824509e8a57c99b940fb996","username":"Renamed"}"#
                ),
                Ok(ACCOUNT)
            );
            let path = dir.0.join(crate::FILE);
            let previous = fs::read(&path).unwrap();
            let pinned = fs::OpenOptions::new()
                .read(true)
                .share_mode(3)
                .open(&path)
                .unwrap();
            assert_eq!(
                authorize(
                    Some(UUID),
                    r#"{"uuid":"ffc8fdc95824509e8a57c99b940fb996","username":"NotSaved"}"#
                ),
                Err(Error::Storage)
            );
            assert_eq!(fs::read(&path).unwrap(), previous);
            drop(pinned);
            let saved = dir.open();
            assert_eq!(saved.default_key(), &Key::local("Ab"));
            assert_eq!(saved.accounts().count(), 2);
            assert_eq!(saved.ely_name(UUID).as_deref(), Some("Renamed"));
            let json = String::from_utf8(previous).unwrap();
            assert!(!json.contains("updated-access") && !json.contains("updated-refresh"));
        }

        #[test]
        fn two_connections_share_one_refresh_without_blocking_a_default_change() {
            let dir = Directory::new();
            let mut menu = dir.open();
            let local = Key::local("Ab");
            let alt = Key::local("Alternate");
            menu.apply(Change::AddLocal("Alternate".into()), &local)
                .unwrap();
            {
                let _lock = menu.lock_account(UUID).unwrap();
                menu.store_ely(
                    UUID,
                    "Ab".into(),
                    Credentials {
                        uuid: UUID,
                        client_id: ID.into(),
                        access_token: "expired-access".into(),
                        refresh_token: "old-refresh".into(),
                        expires_at: 1,
                    },
                    false,
                    &Attempt::default(),
                )
                .unwrap();
            }
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let token = format!("{base}/token");
            let profile = format!("{base}/info");
            let join = format!("{base}/join");
            let endpoints = Endpoints {
                token: &token,
                profile: &profile,
                join: &join,
            };
            let (arrived, in_flight) = mpsc::channel();
            let (release, resume) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                let (mut socket, head, body) = request(&listener);
                assert!(head.starts_with("POST /token "));
                let fields =
                    url::form_urlencoded::parse(&body).collect::<std::collections::HashMap<_, _>>();
                assert_eq!(fields["refresh_token"], "old-refresh");
                arrived.send(()).unwrap();
                resume.recv_timeout(Duration::from_secs(5)).unwrap();
                respond(&mut socket, 200, "", GRANT);
                let (mut socket, head, _) = request(&listener);
                assert!(head.starts_with("GET /info "));
                assert!(head.lines().any(|line| {
                    line.eq_ignore_ascii_case("authorization: Bearer updated-access")
                }));
                respond(
                    &mut socket,
                    200,
                    "",
                    r#"{"uuid":"ffc8fdc95824509e8a57c99b940fb996","username":"Ab"}"#,
                );
                for hash in ["first-hash", "second-hash"] {
                    let (mut socket, head, body) = request(&listener);
                    assert!(head.starts_with("POST /join "));
                    let actual: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    assert_eq!(
                        actual,
                        serde_json::json!({
                            "accessToken": "updated-access",
                            "selectedProfile":"ffc8fdc95824509e8a57c99b940fb996",
                            "serverId": hash,
                        })
                    );
                    respond(&mut socket, 204, "", "");
                }
            });
            std::thread::scope(|scope| {
                let mut first = dir.open();
                let mut second = dir.open();
                let endpoints = &endpoints;
                let a = scope.spawn(move || {
                    first.join_with(ID, endpoints, UUID, "Ab", "first-hash", || false)
                });
                in_flight.recv_timeout(Duration::from_secs(5)).unwrap();
                let b = scope.spawn(move || {
                    second.join_with(ID, endpoints, UUID, "Ab", "second-hash", || false)
                });
                assert_eq!(
                    menu.apply(Change::Remove(ACCOUNT), &local),
                    Err(crate::Error::Busy)
                );
                menu.apply(Change::Use(alt.clone()), &local).unwrap();
                release.send(()).unwrap();
                assert_eq!(a.join().unwrap(), Ok(()));
                assert_eq!(b.join().unwrap(), Ok(()));
            });
            worker.join().unwrap();
            let mut saved = dir.open();
            assert_eq!(saved.default_key(), &alt);
            let index = saved.profiles.index(&ACCOUNT).unwrap();
            let Record::Ely {
                credentials: previous,
                ..
            } = &saved.profiles.accounts[index]
            else {
                panic!("expected Ely profile");
            };
            let previous = previous.clone();
            let credentials = credentials::open_for(UUID, ID, &previous).unwrap();
            assert_eq!(credentials.refresh_token, "updated-refresh");
            saved.apply(Change::Remove(ACCOUNT), &local).unwrap();
            assert_eq!(
                menu.replace_ely(UUID, &previous, "WouldRevive".into(), previous.clone()),
                Err(Error::SignInAgain)
            );
            assert!(dir.open().ely_name(UUID).is_none());
        }

        #[test]
        fn a_rename_during_forced_refresh_stops_the_handshake_and_updates_the_next_name() {
            let dir = Directory::new();
            let mut manager = dir.open();
            {
                let _lock = manager.lock_account(UUID).unwrap();
                manager
                    .store_ely(
                        UUID,
                        "Ab".into(),
                        Credentials {
                            uuid: UUID,
                            client_id: ID.into(),
                            access_token: "revoked-access".into(),
                            refresh_token: "old-refresh".into(),
                            expires_at: now() + 3600,
                        },
                        false,
                        &Attempt::default(),
                    )
                    .unwrap();
            }
            let (join, join_worker) = mock(401, String::new(), "");
            let (token, token_worker) = mock(200, String::new(), GRANT);
            let (profile, profile_worker) = mock(
                200,
                String::new(),
                r#"{"uuid":"ffc8fdc95824509e8a57c99b940fb996","username":"Renamed"}"#,
            );
            let endpoints = Endpoints {
                token: &token,
                profile: &profile,
                join: &join,
            };
            assert_eq!(
                manager.join_with(ID, &endpoints, UUID, "Ab", "hash", || false),
                Err(Error::NameChanged)
            );
            let data: serde_json::Value =
                serde_json::from_slice(&join_worker.join().unwrap().1).unwrap();
            assert_eq!(data["accessToken"], "revoked-access");
            token_worker.join().unwrap();
            profile_worker.join().unwrap();
            assert_eq!(dir.open().ely_name(UUID).as_deref(), Some("Renamed"));
        }
    }
}
