//! Microsoft device authorization and the Xbox/Minecraft token exchange.
use crate::{
    Key, Manager, Record,
    credentials::{self, Credentials},
    sign_in::Attempt,
};
use serde_json::{Value, json};
use std::time::{Duration, Instant, SystemTime};
use zeroize::{Zeroize, Zeroizing};

const DEVICE: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode";
const TOKEN: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
const SCOPE: &str = "XboxLive.signin offline_access";
const XBOX: &str = "https://user.auth.xboxlive.com/user/authenticate";
const XSTS: &str = "https://xsts.auth.xboxlive.com/xsts/authorize";
const LAUNCHER_LOGIN: &str = "https://api.minecraftservices.com/launcher/login";
const MINECRAFT_LOGIN: &str = "https://api.minecraftservices.com/authentication/login_with_xbox";
const ENTITLEMENTS: &str = "https://api.minecraftservices.com/entitlements/mcstore";
const PROFILE: &str = "https://api.minecraftservices.com/minecraft/profile";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Unsupported,
    NotConfigured,
    Client,
    Network,
    Cancelled,
    Denied,
    Timeout,
    SignInAgain,
    Xbox,
    Approval,
    Response,
    Ownership,
    Profile,
    WrongAccount,
    Storage,
}

impl Error {
    pub fn key(self) -> &'static str {
        match self {
            Self::Unsupported => "horizon.accounts.microsoft.unsupported",
            Self::NotConfigured => "horizon.accounts.microsoft.not_configured",
            Self::Client => "horizon.accounts.microsoft.client",
            Self::Network => "horizon.accounts.microsoft.network",
            Self::Cancelled => "horizon.accounts.microsoft.cancelled",
            Self::Denied => "horizon.accounts.microsoft.denied",
            Self::Timeout => "horizon.accounts.microsoft.timeout",
            Self::SignInAgain => "horizon.accounts.microsoft.sign_in_again",
            Self::Xbox => "horizon.accounts.microsoft.xbox",
            Self::Approval => "horizon.accounts.microsoft.approval",
            Self::Response => "horizon.accounts.microsoft.response",
            Self::Ownership => "horizon.accounts.microsoft.ownership",
            Self::Profile => "horizon.accounts.microsoft.profile",
            Self::WrongAccount => "horizon.accounts.microsoft.wrong_account",
            Self::Storage => "horizon.accounts.storage_error",
        }
    }
}

fn client_id() -> Result<String, Error> {
    if !cfg!(windows) {
        return Err(Error::Unsupported);
    }
    std::env::var("HORIZON_MSA_CLIENT_ID")
        .ok()
        .or_else(|| option_env!("HORIZON_MSA_CLIENT_ID").map(str::to_owned))
        .map(|id| id.trim().to_owned())
        .filter(|id| !id.is_empty())
        .ok_or(Error::NotConfigured)
}

pub(crate) fn open(uuid: u128, value: &Value) -> Result<Credentials, Error> {
    // Bind the envelope to this provider as well as the client ID and profile.
    credentials::open_for(uuid, &format!("microsoft:{}", client_id()?), value)
        .map_err(|_| Error::SignInAgain)
}

/// Only the public browser instructions leave the OAuth worker.
#[derive(Clone, Debug)]
pub struct Verification {
    pub uri: String,
    pub code: String,
}

pub struct Session {
    pub token: Zeroizing<String>,
    pub expires_at: u64,
}

fn now() -> u64 {
    SystemTime::UNIX_EPOCH
        .elapsed()
        .map_or(0, |time| time.as_secs())
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(15))
        .redirects(0)
        .user_agent("Horizon")
        .build()
}

fn response(result: Result<ureq::Response, ureq::Error>) -> Result<(u16, Value), Error> {
    let reply = match result {
        Ok(reply) | Err(ureq::Error::Status(_, reply)) => reply,
        Err(ureq::Error::Transport(_)) => return Err(Error::Network),
    };
    let status = reply.status();
    let body = Zeroizing::new(reply.into_string().map_err(|_| Error::Network)?);
    Ok((status, serde_json::from_str(&body).unwrap_or(Value::Null)))
}

fn field<'a>(json: &'a Value, key: &str) -> Option<&'a str> {
    json.get(key)?.as_str().filter(|value| !value.is_empty())
}

fn oauth_error(body: &Value) -> Error {
    match field(body, "error") {
        Some("authorization_declined" | "access_denied") => Error::Denied,
        Some("expired_token") => Error::Timeout,
        Some("invalid_client" | "unauthorized_client") => Error::Client,
        Some("invalid_grant" | "interaction_required") => Error::SignInAgain,
        _ => Error::Response,
    }
}

fn check(attempt: &Attempt) -> Result<(), Error> {
    if attempt.cancelled() {
        return Err(Error::Cancelled);
    }
    Ok(())
}

struct Tokens {
    access: Zeroizing<String>,
    refresh: Zeroizing<String>,
}

fn tokens(status: u16, body: &Value, old_refresh: Option<&str>) -> Result<Tokens, Error> {
    if status != 200 {
        return Err(oauth_error(body));
    }
    Ok(Tokens {
        access: Zeroizing::new(
            field(body, "access_token")
                .ok_or(Error::Response)?
                .to_owned(),
        ),
        refresh: Zeroizing::new(
            field(body, "refresh_token")
                .or(old_refresh)
                .ok_or(Error::Response)?
                .to_owned(),
        ),
    })
}

fn authorize(
    http: &ureq::Agent,
    id: &str,
    attempt: &Attempt,
    show_code: impl FnOnce(Verification),
) -> Result<Tokens, Error> {
    check(attempt)?;
    let (status, body) = response(
        http.post(DEVICE)
            .send_form(&[("client_id", id), ("scope", SCOPE)]),
    )?;
    if status != 200 {
        return Err(oauth_error(&body));
    }
    let uri = field(&body, "verification_uri").ok_or(Error::Response)?;
    let url = url::Url::parse(uri).map_err(|_| Error::Response)?;
    if url.scheme() != "https"
        || !matches!(
            url.host_str(),
            Some("microsoft.com" | "www.microsoft.com" | "login.microsoftonline.com")
        )
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(Error::Response);
    }
    let code = field(&body, "user_code").ok_or(Error::Response)?.to_owned();
    let device_code = Zeroizing::new(
        field(&body, "device_code")
            .ok_or(Error::Response)?
            .to_owned(),
    );
    let mut interval = Duration::from_secs(body["interval"].as_u64().unwrap_or(5).max(1));
    let expires =
        Instant::now() + Duration::from_secs(body["expires_in"].as_u64().unwrap_or(900).min(3600));
    drop(body);
    check(attempt)?;
    show_code(Verification {
        uri: url.into(),
        code,
    });
    loop {
        let poll_at =
            Instant::now() + interval.min(expires.saturating_duration_since(Instant::now()));
        loop {
            check(attempt)?;
            let remaining = poll_at.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            std::thread::sleep(remaining.min(Duration::from_millis(100)));
        }
        if Instant::now() >= expires {
            return Err(Error::Timeout);
        }
        let (status, body) = response(http.post(TOKEN).send_form(&[
            ("client_id", id),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("device_code", &device_code),
        ]))?;
        match field(&body, "error") {
            Some("authorization_pending") => {}
            Some("slow_down") => interval = interval.saturating_add(Duration::from_secs(5)),
            _ => return tokens(status, &body, None),
        }
    }
}

fn post(http: &ureq::Agent, endpoint: &str, body: Value) -> Result<(u16, Value), Error> {
    response(
        http.post(endpoint)
            .set("Accept", "application/json")
            .set("Content-Type", "application/json")
            .send_string(&Zeroizing::new(body.to_string())),
    )
}

fn get(http: &ureq::Agent, endpoint: &str, token: &str) -> Result<(u16, Value), Error> {
    response(
        http.get(endpoint)
            .set("Authorization", &format!("Bearer {token}"))
            .call(),
    )
}

fn minecraft_session(http: &ureq::Agent, access: &str) -> Result<Session, Error> {
    let (status, xbox) = post(
        http,
        XBOX,
        json!({
            "Properties": {
                "AuthMethod": "RPS",
                "SiteName": "user.auth.xboxlive.com",
                "RpsTicket": format!("d={access}"),
            },
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT",
        }),
    )?;
    let xbox = field(&xbox, "Token")
        .filter(|_| status == 200)
        .ok_or(Error::Xbox)?;
    let (status, xsts) = post(
        http,
        XSTS,
        json!({
            "Properties": { "SandboxId": "RETAIL", "UserTokens": [xbox] },
            "RelyingParty": "rp://api.minecraftservices.com/",
            "TokenType": "JWT",
        }),
    )?;
    let token = field(&xsts, "Token")
        .filter(|_| status == 200)
        .ok_or(Error::Xbox)?;
    let hash = field(&xsts["DisplayClaims"]["xui"][0], "uhs").ok_or(Error::Xbox)?;
    let ticket = Zeroizing::new(format!("XBL3.0 x={hash};{token}"));
    // Prefer a profile-bound token, as in the former Horizon launcher.
    let session = |body: &Value| {
        Some(Session {
            token: Zeroizing::new(field(body, "access_token")?.to_owned()),
            expires_at: now().saturating_add(body["expires_in"].as_u64().unwrap_or(86400)),
        })
    };
    if let Ok((200, body)) = post(
        http,
        LAUNCHER_LOGIN,
        json!({
            "xtoken": ticket.as_str(),
            "platform": "PC_LAUNCHER",
        }),
    ) && let Some(session) = session(&body)
    {
        return Ok(session);
    }
    let (status, body) = post(
        http,
        MINECRAFT_LOGIN,
        json!({"identityToken": ticket.as_str()}),
    )?;
    match status {
        200 => session(&body).ok_or(Error::Response),
        403 => Err(Error::Approval),
        500.. => Err(Error::Network),
        _ => Err(Error::Response),
    }
}

fn profile(http: &ureq::Agent, token: &str) -> Result<(u128, String), Error> {
    let (status, profile) = get(http, PROFILE, token)?;
    if status != 200 {
        return Err(Error::Profile);
    }
    let uuid = field(&profile, "id")
        .and_then(crate::uuid::parse)
        .filter(|&uuid| uuid != 0)
        .ok_or(Error::Profile)?;
    let name = field(&profile, "name")
        .filter(|name| crate::ely::valid_name(name))
        .ok_or(Error::Profile)?;
    Ok((uuid, name.to_owned()))
}

impl Manager {
    /// Blocking browser sign-in. Saving a profile leaves the active account alone.
    pub fn sign_in_microsoft(
        &mut self,
        expected: Option<u128>,
        attempt: &Attempt,
        show_code: impl FnOnce(Verification),
    ) -> Result<Key, crate::Error> {
        self.sign_in_microsoft_inner(expected, attempt, show_code)
            .map_err(crate::Error::Microsoft)
    }

    fn sign_in_microsoft_inner(
        &mut self,
        expected: Option<u128>,
        attempt: &Attempt,
        show_code: impl FnOnce(Verification),
    ) -> Result<Key, Error> {
        let id = client_id()?;
        let http = agent();
        let tokens = authorize(&http, &id, attempt, show_code)?;
        check(attempt)?;
        let session = minecraft_session(&http, &tokens.access)?;
        check(attempt)?;
        let (status, ownership) = get(&http, ENTITLEMENTS, &session.token)?;
        if status != 200 {
            return Err(Error::Response);
        }
        if !ownership["items"].as_array().is_some_and(|items| {
            items.iter().any(|item| {
                matches!(
                    field(item, "name"),
                    Some("game_minecraft" | "product_minecraft")
                )
            })
        }) {
            return Err(Error::Ownership);
        }
        let (uuid, name) = profile(&http, &session.token)?;
        if expected.is_some_and(|expected| expected != uuid) {
            return Err(Error::WrongAccount);
        }
        check(attempt)?;
        let key = Key::Microsoft { uuid };
        let _account = self.lock_account(uuid).map_err(|_| Error::Storage)?;
        let value = Credentials {
            uuid,
            client_id: format!("microsoft:{id}"),
            access_token: session.token.to_string(),
            refresh_token: tokens.refresh.to_string(),
            expires_at: session.expires_at,
        };
        let credentials = credentials::seal(&value).map_err(|_| Error::Storage)?;
        self.update(|doc| {
            let index = doc.index(&key);
            if expected.is_some() && index.is_err() {
                return Err(crate::Error::MissingAccount);
            }
            if !attempt.commit() {
                return Err(crate::Error::Microsoft(Error::Cancelled));
            }
            let row = Record::Microsoft {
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
        .map_err(|error| match error {
            crate::Error::MissingAccount => Error::SignInAgain,
            crate::Error::Microsoft(error) => error,
            _ => Error::Storage,
        })?;
        Ok(key)
    }

    pub fn microsoft_session(&self, uuid: u128) -> Result<Session, Error> {
        self.microsoft_credentials(uuid).map(|value| Session {
            token: Zeroizing::new(value.access_token.clone()),
            expires_at: value.expires_at,
        })
    }

    pub fn microsoft_name(&self, uuid: u128) -> Option<String> {
        let index = self.profiles.index(&Key::Microsoft { uuid }).ok()?;
        Some(self.profiles.accounts[index].name().to_owned())
    }

    fn microsoft_credentials(&self, uuid: u128) -> Result<Credentials, Error> {
        let doc = self.read_current().map_err(|_| Error::Storage)?;
        let index = doc
            .index(&Key::Microsoft { uuid })
            .map_err(|_| Error::SignInAgain)?;
        let Record::Microsoft { credentials, .. } = &doc.accounts[index] else {
            return Err(Error::SignInAgain);
        };
        open(uuid, credentials)
    }

    /// Blocking. Serialize renewal with sign-in/removal across game processes.
    pub fn renew_microsoft(&mut self, uuid: u128) -> Result<Session, Error> {
        self.renew_microsoft_token(uuid, None)
    }

    /// Replace a token the Minecraft session service rejected, even before expiry.
    pub fn renew_rejected_microsoft(
        &mut self,
        uuid: u128,
        rejected: &str,
    ) -> Result<Session, Error> {
        self.renew_microsoft_token(uuid, Some(rejected))
    }

    fn renew_microsoft_token(
        &mut self,
        uuid: u128,
        rejected: Option<&str>,
    ) -> Result<Session, Error> {
        let id = client_id()?;
        let _account = self.lock_account(uuid).map_err(|_| Error::Storage)?;
        let mut value = self.microsoft_credentials(uuid)?;
        // Another process may have replaced the rejected token while we waited.
        if value.expires_at > now().saturating_add(60)
            && rejected != Some(value.access_token.as_str())
        {
            return Ok(Session {
                token: Zeroizing::new(value.access_token.clone()),
                expires_at: value.expires_at,
            });
        }
        let http = agent();
        let (status, body) = response(http.post(TOKEN).send_form(&[
            ("client_id", &id),
            ("grant_type", "refresh_token"),
            ("refresh_token", &value.refresh_token),
            ("scope", SCOPE),
        ]))?;
        let tokens = match tokens(status, &body, Some(&value.refresh_token)) {
            Ok(tokens) => tokens,
            Err(Error::SignInAgain) => {
                self.replace_microsoft(uuid, Value::Null)?;
                return Err(Error::SignInAgain);
            }
            Err(error) => return Err(error),
        };
        if tokens.refresh.as_str() != value.refresh_token {
            // Keep the rotated credential even if Xbox or Minecraft is unavailable.
            value.refresh_token.zeroize();
            value.refresh_token.push_str(&tokens.refresh);
            self.replace_microsoft(uuid, credentials::seal(&value).map_err(|_| Error::Storage)?)?;
        }
        let session = minecraft_session(&http, &tokens.access)?;
        if profile(&http, &session.token)?.0 != uuid {
            return Err(Error::WrongAccount);
        }
        value.access_token.zeroize();
        value.access_token.push_str(&session.token);
        value.expires_at = session.expires_at;
        self.replace_microsoft(uuid, credentials::seal(&value).map_err(|_| Error::Storage)?)?;
        Ok(session)
    }

    fn replace_microsoft(&mut self, uuid: u128, value: Value) -> Result<(), Error> {
        self.update(|doc| {
            let index = doc.index(&Key::Microsoft { uuid })?;
            if let Record::Microsoft { credentials, .. } = &mut doc.accounts[index] {
                *credentials = value;
            }
            Ok(())
        })
        .map_err(|_| Error::Storage)
    }
}
