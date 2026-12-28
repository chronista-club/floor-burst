//! Field アドレス（`~<name>` / `@<owner>~<name>`）と Chronista Hub 発行 `join_token`（EdDSA / RFC 8037 JWKS）認可。
//!
//! 横断契約: `mem_1CiPkjSqK3g1rKMcNpmMw1`, `mem_1CiPkz1TVuK3vzX8HRFGqu`, `mem_1CiPnAk3E2R8d7j5JdfwN5`
//! `club-field`（CF1 / CF2）と同一のアドレス文法・JWT クレーム・ロール境界を保つ。

use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context;
use aws_lc_rs::signature::{ED25519, ED25519_PUBLIC_KEY_LEN, UnparsedPublicKey};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// `join_token` の想定 `aud` クレーム（`club-field` と共通）
pub const AUDIENCE: &str = "club-field";
/// 時計ずれ許容幅（秒）
pub const LEEWAY_SECS: i64 = 30;
/// 観客が更新できる自分専用スロット接頭辞（`presence.<sub>.<rest>`）
pub const OWN_PRESENCE_PREFIX: &str = "presence.";
/// スロット名の上限（UTF-8 バイト長、全ロール共通）
pub const MAX_SLOT_NAME_BYTES: usize = 128;
/// 観客 1 `sub` が同時に持てる `presence.<sub>.*` スロット数
pub const MAX_AUDIENCE_SLOTS: usize = 8;
/// 観客が 1 スロットに置ける `value` の JSON 直列化後の上限
pub const MAX_AUDIENCE_VALUE_BYTES: usize = 1024;
/// 全角チルダ（`〜` U+301C、`～` U+FF5E）
const FULLWIDTH_TILDES: [char; 2] = ['\u{301C}', '\u{FF5E}'];

/// 会場（Field）を一意に指す鍵（`@<owner>~<name>` またはローカル省略形 `~<name>`）。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FieldKey {
    pub owner: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FieldKeyError {
    #[error("アドレスが空")]
    Empty,
    #[error("アドレスに空白が入っている")]
    Whitespace,
    #[error("`#` は Room の記号。field は `~<name>` か `@<owner>~<name>` の形で")]
    RoomHash,
    #[error("`~` が無い（`~<name>` か `@<owner>~<name>` の形で）")]
    MissingTilde,
    #[error("`~` が 2 つ以上ある")]
    ExtraTilde,
    #[error("名前が空")]
    EmptyName,
    #[error("`@` の後の持ち主が空")]
    EmptyOwner,
    #[error("持ち主の前に `@` が無い（`@<owner>~<name>` の形で）")]
    MissingAt,
    #[error("持ち主か名前に `@` が入っている")]
    ExtraAt,
}

impl FieldKey {
    pub fn new(owner: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            owner: owner.into(),
            name: name.into(),
        }
    }

    /// 手元起動時の既定 Field（`~hq`）。
    pub fn local_default() -> Self {
        Self::new("", "hq")
    }

    /// `@<owner>~<name>` または `~<name>` を解析する（全角 `〜`/`～` は半角 `~` に正規化）。
    pub fn parse(text: &str) -> Result<Self, FieldKeyError> {
        if text.is_empty() {
            return Err(FieldKeyError::Empty);
        }
        if text.chars().any(char::is_whitespace) {
            return Err(FieldKeyError::Whitespace);
        }
        if text.contains('#') {
            return Err(FieldKeyError::RoomHash);
        }
        let normalized = text.replace(FULLWIDTH_TILDES, "~");
        let (owner, name) = normalized
            .split_once('~')
            .ok_or(FieldKeyError::MissingTilde)?;
        if name.contains('~') {
            return Err(FieldKeyError::ExtraTilde);
        }
        let owner = match owner.strip_prefix('@') {
            Some("") => return Err(FieldKeyError::EmptyOwner),
            Some(owner) => owner,
            None if owner.is_empty() => owner,
            None => return Err(FieldKeyError::MissingAt),
        };
        let key = Self::new(owner, name);
        key.check()?;
        Ok(key)
    }

    pub fn check(&self) -> Result<(), FieldKeyError> {
        let has = |bad: fn(char) -> bool| self.owner.contains(bad) || self.name.contains(bad);
        if has(char::is_whitespace) {
            return Err(FieldKeyError::Whitespace);
        }
        if has(|c| c == '#') {
            return Err(FieldKeyError::RoomHash);
        }
        if has(|c| c == '~' || FULLWIDTH_TILDES.contains(&c)) {
            return Err(FieldKeyError::ExtraTilde);
        }
        if has(|c| c == '@') {
            return Err(FieldKeyError::ExtraAt);
        }
        if self.name.is_empty() {
            return Err(FieldKeyError::EmptyName);
        }
        Ok(())
    }

    pub fn canonical(&self) -> String {
        self.to_string()
    }
}

impl Default for FieldKey {
    fn default() -> Self {
        Self::local_default()
    }
}

impl std::str::FromStr for FieldKey {
    type Err = FieldKeyError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl std::fmt::Display for FieldKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.owner.is_empty() {
            write!(f, "~{}", self.name)
        } else {
            write!(f, "@{}~{}", self.owner, self.name)
        }
    }
}

/// セッションの認可ロール。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Role {
    /// 演者（`Ladyland` / `DarkNight` / `floor-burst feed` 等、複数セッション同時接続可）。
    Performer,
    /// 観客（`FloorBurst` Viewer。自分専用の `presence.<sub>.<rest>` のみ `FeedState` 可、ステージ・音声送出は不可）。
    Audience { sub: String },
}

impl Role {
    pub fn is_performer(&self) -> bool {
        matches!(self, Role::Performer)
    }

    pub fn can_set_slot(&self, slot: &str) -> bool {
        if slot.len() > MAX_SLOT_NAME_BYTES {
            return false;
        }
        match self {
            Role::Performer => !slot.is_empty(),
            Role::Audience { sub } => slot
                .strip_prefix(OWN_PRESENCE_PREFIX)
                .and_then(|own| own.split_once('.'))
                .is_some_and(|(owner, rest)| !sub.is_empty() && owner == sub && !rest.is_empty()),
        }
    }
}

/// `join_token` 内の `CreoPersona` 要約。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonaSummary {
    pub display_name: Option<String>,
    pub color: Option<String>,
}

/// `#RRGGBB` 6桁16進カラー文字列であれば正規化して返す。
pub fn sanitize_hex_color(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#')?;
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(format!("#{}", hex.to_ascii_lowercase()))
    } else {
        None
    }
}

/// 検証済み `join_token` クレーム。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedIdentity {
    pub role: Role,
    pub sub: String,
    pub field: FieldKey,
    pub exp: i64,
    pub iss: Option<String>,
    pub field_id: Option<String>,
    pub handle: Option<String>,
    pub persona: Option<PersonaSummary>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    #[error("join_token が無い")]
    Missing,
    #[error("join_token の形が正しくない")]
    Malformed,
    #[error("署名の方式が EdDSA ではない")]
    Algorithm,
    #[error("理解できない拡張（crit）が付いている")]
    CriticalExtension,
    #[error("合う公開鍵が無い")]
    UnknownKey,
    #[error("kid が無く、公開鍵が複数あるので選べない")]
    AmbiguousKey,
    #[error("署名が合わない")]
    Signature,
    #[error("宛先（aud）が違う")]
    Audience,
    #[error("期限が切れている")]
    Expired,
    #[error("まだ有効になっていない（nbf）")]
    NotYetValid,
    #[error("sub が使えない")]
    Subject,
    #[error("別の field のトークン")]
    WrongField,
}

#[derive(Deserialize)]
struct JwtHeader {
    alg: String,
    kid: Option<String>,
    crit: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct JwtClaims {
    aud: Audiences,
    exp: i64,
    nbf: Option<i64>,
    sub: String,
    field: String,
    role: ClaimedRole,
    iss: Option<String>,
    field_id: Option<String>,
    handle: Option<String>,
    persona: Option<PersonaSummary>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audiences {
    One(String),
    Many(Vec<String>),
}

impl Audiences {
    fn contains(&self, wanted: &str) -> bool {
        match self {
            Audiences::One(a) => a == wanted,
            Audiences::Many(list) => list.iter().any(|a| a == wanted),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum ClaimedRole {
    Performer,
    Audience,
}

#[derive(Deserialize)]
struct JwkSet {
    keys: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct Jwk {
    kty: String,
    crv: Option<String>,
    x: Option<String>,
    kid: Option<String>,
    #[serde(rename = "use")]
    usage: Option<String>,
    alg: Option<String>,
}

#[derive(Clone, Debug)]
struct TrustedKey {
    kid: Option<String>,
    public: [u8; ED25519_PUBLIC_KEY_LEN],
}

impl TrustedKey {
    fn read(jwk: serde_json::Value) -> Option<Self> {
        let jwk: Jwk = serde_json::from_value(jwk).ok()?;
        let for_signing =
            jwk.usage.is_none_or(|u| u == "sig") && jwk.alg.is_none_or(|alg| alg == "EdDSA");
        if jwk.kty != "OKP" || jwk.crv.as_deref() != Some("Ed25519") || !for_signing {
            return None;
        }
        Some(Self {
            kid: jwk.kid,
            public: URL_SAFE_NO_PAD.decode(jwk.x?).ok()?.try_into().ok()?,
        })
    }
}

/// RFC 7517 / RFC 8037 Ed25519 JWK Set ストア（無停止ローテーション対応）。
#[derive(Debug)]
pub struct JwksStore {
    keys: RwLock<Vec<TrustedKey>>,
}

impl JwksStore {
    pub fn from_json(json: &str) -> anyhow::Result<Self> {
        Ok(Self {
            keys: RwLock::new(read_keys(json)?),
        })
    }

    pub fn from_file(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        std::fs::read_to_string(path)
            .map_err(anyhow::Error::from)
            .and_then(|json| Self::from_json(&json))
            .with_context(|| format!("JWKS を読めない: {}", path.display()))
    }

    pub fn replace_from_json(&self, json: &str) -> anyhow::Result<()> {
        let keys = read_keys(json)?;
        *self.keys.write().unwrap_or_else(|e| e.into_inner()) = keys;
        Ok(())
    }

    pub fn verify(
        &self,
        token: &str,
        expected_field: &FieldKey,
        now_unix_secs: i64,
    ) -> Result<VerifiedIdentity, AuthError> {
        let (signed, signature) = token.rsplit_once('.').ok_or(AuthError::Malformed)?;
        let (header, payload) = signed.split_once('.').ok_or(AuthError::Malformed)?;
        if payload.contains('.') {
            return Err(AuthError::Malformed);
        }

        let header: JwtHeader = decode_json(header)?;
        if header.alg != "EdDSA" {
            return Err(AuthError::Algorithm);
        }
        if header.crit.is_some() {
            return Err(AuthError::CriticalExtension);
        }
        let signature_bytes = decode_b64(signature)?;
        self.check_signature(header.kid.as_deref(), signed.as_bytes(), &signature_bytes)?;

        let claims: JwtClaims = decode_json(payload)?;
        if !claims.aud.contains(AUDIENCE) {
            return Err(AuthError::Audience);
        }
        if now_unix_secs >= claims.exp.saturating_add(LEEWAY_SECS) {
            return Err(AuthError::Expired);
        }
        if claims
            .nbf
            .is_some_and(|nbf| nbf > now_unix_secs.saturating_add(LEEWAY_SECS))
        {
            return Err(AuthError::NotYetValid);
        }
        if !is_valid_subject(&claims.sub) {
            return Err(AuthError::Subject);
        }
        let token_field = FieldKey::parse(&claims.field).map_err(|_| AuthError::WrongField)?;
        if token_field != *expected_field {
            return Err(AuthError::WrongField);
        }

        let clean_handle = claims
            .handle
            .map(|h| h.trim().trim_start_matches('@').to_string())
            .filter(|h| !h.is_empty() && !h.chars().any(|c| c.is_whitespace() || c.is_control()));

        Ok(VerifiedIdentity {
            role: match claims.role {
                ClaimedRole::Performer => Role::Performer,
                ClaimedRole::Audience => Role::Audience {
                    sub: claims.sub.clone(),
                },
            },
            sub: claims.sub,
            field: token_field,
            exp: claims.exp,
            iss: claims.iss,
            field_id: claims.field_id,
            handle: clean_handle,
            persona: claims.persona,
        })
    }

    fn check_signature(
        &self,
        kid: Option<&str>,
        signed: &[u8],
        signature: &[u8],
    ) -> Result<(), AuthError> {
        let keys = self.keys.read().unwrap_or_else(|e| e.into_inner());
        let key = match (kid, keys.as_slice()) {
            (Some(kid), keys) => keys
                .iter()
                .find(|k| k.kid.as_deref() == Some(kid))
                .ok_or(AuthError::UnknownKey)?,
            (None, [only]) => only,
            (None, _) => return Err(AuthError::AmbiguousKey),
        };
        UnparsedPublicKey::new(&ED25519, &key.public)
            .verify(signed, signature)
            .map_err(|_| AuthError::Signature)
    }
}

fn read_keys(json: &str) -> anyhow::Result<Vec<TrustedKey>> {
    let set: JwkSet = serde_json::from_str(json).context("JWK Set（{\"keys\": […]}）ではない")?;
    let keys: Vec<_> = set.keys.into_iter().filter_map(TrustedKey::read).collect();
    anyhow::ensure!(!keys.is_empty(), "使える Ed25519 の公開鍵が 1 つも無い");
    for (i, key) in keys.iter().enumerate() {
        anyhow::ensure!(
            key.kid.is_none() || keys[..i].iter().all(|before| before.kid != key.kid),
            "同じ kid の公開鍵が 2 つある"
        );
    }
    Ok(keys)
}

fn is_valid_subject(sub: &str) -> bool {
    !sub.is_empty()
        && !sub
            .chars()
            .any(|c| c == '.' || c.is_whitespace() || c.is_control())
}

fn decode_b64(part: &str) -> Result<Vec<u8>, AuthError> {
    URL_SAFE_NO_PAD
        .decode(part)
        .map_err(|_| AuthError::Malformed)
}

fn decode_json<T: DeserializeOwned>(part: &str) -> Result<T, AuthError> {
    serde_json::from_slice(&decode_b64(part)?).map_err(|_| AuthError::Malformed)
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// サーバー入口の認可ポリシー。
#[derive(Clone, Debug, Default)]
pub enum AuthPolicy {
    /// JWKS 未指定のローカル開発モード（全員が演者・観客操作可）。
    #[default]
    OpenLocal,
    /// Chronista Hub の JWKS で `join_token` を検証するモード。
    Jwks(Arc<JwksStore>),
}

impl AuthPolicy {
    pub fn requires_token(&self) -> bool {
        matches!(self, AuthPolicy::Jwks(_))
    }

    pub fn admit(
        &self,
        expected_field: &FieldKey,
        join_token: Option<&str>,
    ) -> Result<Option<VerifiedIdentity>, AuthError> {
        match self {
            AuthPolicy::OpenLocal => Ok(None),
            AuthPolicy::Jwks(store) => {
                let token = join_token.ok_or(AuthError::Missing)?;
                store.verify(token, expected_field, unix_now()).map(Some)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::json;

    fn make_keypair_and_jwk(kid: &str) -> (Ed25519KeyPair, serde_json::Value) {
        let kp = Ed25519KeyPair::generate().unwrap();
        let x = URL_SAFE_NO_PAD.encode(kp.public_key().as_ref());
        (
            kp,
            json!({
                "kty": "OKP",
                "crv": "Ed25519",
                "use": "sig",
                "alg": "EdDSA",
                "kid": kid,
                "x": x,
            }),
        )
    }

    fn sign_jwt(
        kp: &Ed25519KeyPair,
        header: &serde_json::Value,
        claims: &serde_json::Value,
    ) -> String {
        let h = URL_SAFE_NO_PAD.encode(serde_json::to_vec(header).unwrap());
        let p = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).unwrap());
        let signing_input = format!("{h}.{p}");
        let sig = URL_SAFE_NO_PAD.encode(kp.sign(signing_input.as_bytes()).as_ref());
        format!("{signing_input}.{sig}")
    }

    // Memory: mem_1CiSKxy3htMnh6eZWZsawu
    #[test]
    fn field_key_parses_tilde_normalizes_fullwidth_and_rejects_room_hash() {
        assert_eq!(FieldKey::local_default().canonical(), "~hq");
        assert_eq!(
            FieldKey::parse("~studio").unwrap(),
            FieldKey::new("", "studio")
        );
        assert_eq!(
            FieldKey::parse("@chronista~party20270707").unwrap(),
            FieldKey::new("chronista", "party20270707")
        );
        // Fullwidth tildes U+301C & U+FF5E normalize cleanly to ASCII `~`
        assert_eq!(
            FieldKey::parse("@mako〜live").unwrap().canonical(),
            "@mako~live"
        );
        assert_eq!(FieldKey::parse("～hq").unwrap().canonical(), "~hq");

        // `#` is strictly reserved for Chronista Hub Rooms (`@handle#room`)
        assert_eq!(FieldKey::parse("#hq"), Err(FieldKeyError::RoomHash));
        assert_eq!(
            FieldKey::parse("@mako#events"),
            Err(FieldKeyError::RoomHash)
        );
        assert_eq!(FieldKey::parse(""), Err(FieldKeyError::Empty));
        assert_eq!(FieldKey::parse("mako~live"), Err(FieldKeyError::MissingAt));
        assert_eq!(FieldKey::parse("@~live"), Err(FieldKeyError::EmptyOwner));
        assert_eq!(FieldKey::parse("@mako~"), Err(FieldKeyError::EmptyName));
        assert_eq!(FieldKey::parse("@mako~a~b"), Err(FieldKeyError::ExtraTilde));
    }

    // Memory: mem_1CiSKxy3htMnh6eZWZsawu
    #[test]
    fn jwks_verifies_eddsa_join_token_roles_persona_and_rotation() {
        let (kp1, jwk1) = make_keypair_and_jwk("hub-2026-a");
        let (kp2, jwk2) = make_keypair_and_jwk("hub-2026-b");
        let store = JwksStore::from_json(&json!({ "keys": [jwk1] }).to_string()).unwrap();
        let target = FieldKey::parse("@chronista~party20270707").unwrap();
        let now = 1_800_000_000_i64;

        let token = sign_jwt(
            &kp1,
            &json!({ "alg": "EdDSA", "kid": "hub-2026-a", "typ": "JWT" }),
            &json!({
                "iss": "https://hub.chronista.club",
                "aud": "club-field",
                "sub": "usr_01JXYZ",
                "field": "@chronista〜party20270707",
                "field_id": "fld_123",
                "role": "audience",
                "handle": "mako",
                "persona": { "display_name": "Mako", "color": "#F98F3A" },
                "exp": now + 300,
            }),
        );

        let verified = store.verify(&token, &target, now).unwrap();
        assert_eq!(
            verified.role,
            Role::Audience {
                sub: "usr_01JXYZ".into()
            }
        );
        assert_eq!(verified.handle.as_deref(), Some("mako"));
        assert_eq!(
            sanitize_hex_color(verified.persona.as_ref().unwrap().color.as_deref().unwrap()),
            Some("#f98f3a".into())
        );
        assert!(verified.role.can_set_slot("presence.usr_01JXYZ.reaction"));
        assert!(!verified.role.can_set_slot("presence.other_user.reaction"));
        assert!(!verified.role.can_set_slot("stage"));

        // Wrong field & expired checks
        let other_field = FieldKey::parse("@chronista~other").unwrap();
        assert_eq!(
            store.verify(&token, &other_field, now),
            Err(AuthError::WrongField)
        );
        assert_eq!(
            store.verify(&token, &target, now + 331),
            Err(AuthError::Expired)
        );

        // Live key rotation
        store
            .replace_from_json(&json!({ "keys": [jwk2] }).to_string())
            .unwrap();
        assert_eq!(
            store.verify(&token, &target, now),
            Err(AuthError::UnknownKey)
        );
        let perf_token = sign_jwt(
            &kp2,
            &json!({ "alg": "EdDSA", "kid": "hub-2026-b" }),
            &json!({
                "aud": ["club-field", "floor-burst"],
                "sub": "usr_band",
                "field": "@chronista~party20270707",
                "role": "performer",
                "exp": now + 300,
            }),
        );
        let perf = store.verify(&perf_token, &target, now).unwrap();
        assert_eq!(perf.role, Role::Performer);
        assert!(perf.role.can_set_slot("stage"));
    }
}
