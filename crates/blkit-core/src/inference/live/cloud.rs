//! Cloud destinations and credential snapshots. Only non-secret identity
//! fields participate in durable activation matching.
use super::*;
use chrono::{DateTime, Utc};

impl Settings<'_> {
    pub(super) fn cloud(
        mut self,
        backend: &str,
        model: &str,
        allowed: &[String],
        credential: CredentialFile,
    ) -> Result<Endpoint, String> {
        let base = canonical_origin(self.required("ORIGIN")?)
            .filter(|base| allowed.contains(base))
            .ok_or("invalid or unapproved AI ORIGIN")?;
        let auth = self.required("AUTH")?;
        let (protocol, destination, identity, field) = if backend == "azure_openai" {
            if !azure_resource(&base) {
                return Err("invalid Azure ORIGIN".into());
            }
            if !identifier(model, 64) {
                return Err("invalid Azure MODEL".into());
            }
            let identity = match auth {
                "api_key" => CloudIdentity::ApiKey,
                "entra_token" => CloudIdentity::EntraToken,
                _ => return Err("unsupported Azure AUTH".into()),
            };
            if canonical_origin(self.required("KEY_ORIGIN")?).as_ref() != Some(&base) {
                return Err("invalid Azure KEY_ORIGIN".into());
            }
            (
                Protocol::Responses,
                format!("{base}/openai/v1/responses"),
                identity,
                "KEY_FILE",
            )
        } else {
            if auth != "sigv4" {
                return Err("invalid Bedrock AUTH".into());
            }
            let region = self.required("REGION")?;
            if !commercial_region(region)
                || base != format!("https://bedrock-runtime.{region}.amazonaws.com")
            {
                return Err("invalid Bedrock REGION or ORIGIN".into());
            }
            let models = self.required("ALLOWED_MODELS")?.split(',').map(str::trim);
            if !models.clone().all(regional_model) || !models.into_iter().any(|name| name == model)
            {
                return Err("invalid Bedrock MODEL or ALLOWED_MODELS".into());
            }
            let id = model.replace(':', "%3A");
            (
                Protocol::Converse,
                format!("{base}/model/{id}/converse"),
                CloudIdentity::Sigv4 {
                    region: region.to_owned(),
                },
                "CREDENTIALS_FILE",
            )
        };
        self.required(field)?;
        let (images, pdf) = self.media(protocol)?;
        if let Some(key) = self.fields.keys().next() {
            return Err(format!("unsupported setting {}_{key}", self.prefix));
        }
        let invalid = || format!("invalid {}_{field}", self.prefix);
        match identity {
            CloudIdentity::Sigv4 { .. } => {
                credentials(&credential, Utc::now()).map_err(|_| invalid())?;
            }
            _ => {
                secret(&credential).map_err(|_| invalid())?;
            }
        }
        let binding = Binding::new(backend, &destination, model);
        Ok(Endpoint {
            binding,
            protocol,
            images,
            pdf,
            headers: HeaderMap::new(),
            cloud: Some((identity, credential)),
        })
    }
}

fn azure_resource(base: &str) -> bool {
    base.strip_prefix("https://")
        .and_then(|host| host.strip_suffix(".openai.azure.com"))
        .is_some_and(|name| {
            (2..=63).contains(&name.len())
                && !name.starts_with('-')
                && !name.ends_with('-')
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn identifier(name: &str, max: usize) -> bool {
    name.len() <= max
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn commercial_region(region: &str) -> bool {
    let mut parts = region.split('-');
    matches!(
        parts.next(),
        Some("us" | "eu" | "ap" | "ca" | "sa" | "me" | "af" | "il" | "mx")
    ) && matches!(
        parts.next(),
        Some(
            "east"
                | "west"
                | "central"
                | "north"
                | "south"
                | "northeast"
                | "southeast"
                | "northwest"
                | "southwest"
        )
    ) && parts
        .next()
        .is_some_and(|n| n.len() == 1 && matches!(n.as_bytes()[0], b'1'..=b'9'))
        && parts.next().is_none()
}

// Accept only direct foundation identifiers. Inference profiles use an
// additional global or geographical prefix, or an ARN.
fn regional_model(model: &str) -> bool {
    let Some((provider, name)) = model.split_once('.') else {
        return false;
    };
    if !matches!(
        provider,
        "anthropic" | "amazon" | "meta" | "mistral" | "openai" | "cohere" | "qwen"
    ) {
        return false;
    }
    let name = if let Some((name, version)) = name.split_once(':') {
        if version.is_empty() || !version.bytes().all(|c| c.is_ascii_digit()) {
            return false;
        }
        name
    } else {
        name
    };
    model.len() <= 256 && identifier(name, 256)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Credentials {
    access_key_id: String,
    secret_access_key: String,
    session_token: Option<String>,
    expires_at: Option<DateTime<Utc>>,
}

fn credentials(credential: &CredentialFile, now: DateTime<Utc>) -> Result<Credentials, Reason> {
    const INVALID: Reason = Reason::Authentication;
    let mut bytes = Vec::new();
    credential
        .open()
        .and_then(|file| file.take(32769).read_to_end(&mut bytes))
        .map_err(|_| INVALID)?;
    if bytes.len() > 32768 {
        return Err(INVALID);
    }
    let keys: Credentials = decode::parse(&bytes).map_err(|_| INVALID)?;
    let valid = |value: &str| !value.is_empty() && value.bytes().all(|b| b.is_ascii_graphic());
    if !valid(&keys.access_key_id)
        || !keys
            .access_key_id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric())
        || !valid(&keys.secret_access_key)
        || keys.session_token.is_some() != keys.expires_at.is_some()
        || keys.session_token.as_deref().is_some_and(|v| !valid(v))
        || keys.expires_at.is_some_and(|expiry| expiry <= now)
        || (keys.access_key_id.starts_with("ASIA") && keys.session_token.is_none())
    {
        return Err(INVALID);
    }
    Ok(keys)
}

impl Endpoint {
    pub(super) fn is_azure(&self) -> bool {
        matches!(
            self.cloud,
            Some((CloudIdentity::ApiKey | CloudIdentity::EntraToken, _))
        )
    }

    // Read a single snapshot per call. A failed rotation never reuses an old
    // secret and never falls back to a host identity.
    pub(super) async fn request_headers_at(
        &self,
        body: &[u8],
        clock: impl Fn() -> std::time::SystemTime + Send,
    ) -> Result<HeaderMap, Reason> {
        let Some((identity, file)) = &self.cloud else {
            return Ok(self.headers.clone());
        };
        let file = file.clone();
        match identity {
            CloudIdentity::ApiKey | CloudIdentity::EntraToken => {
                let token = tokio::task::spawn_blocking(move || secret(&file))
                    .await
                    .map_err(|_| Reason::Authentication)?
                    .map_err(|_| Reason::Authentication)?;
                let (name, value) = if matches!(identity, CloudIdentity::ApiKey) {
                    (reqwest::header::HeaderName::from_static("api-key"), token)
                } else {
                    (AUTHORIZATION, format!("Bearer {token}"))
                };
                let mut value =
                    HeaderValue::from_str(&value).map_err(|_| Reason::Authentication)?;
                value.set_sensitive(true);
                let mut headers = HeaderMap::new();
                headers.insert(name, value);
                Ok(headers)
            }
            CloudIdentity::Sigv4 { region } => {
                let now = clock();
                let keys = tokio::task::spawn_blocking(move || credentials(&file, now.into()))
                    .await
                    .map_err(|_| Reason::Authentication)??;
                signed_headers(keys, region, &self.binding.destination, body, clock())
            }
        }
    }
}

pub(super) fn azure_filter(bytes: &[u8]) -> bool {
    #[derive(serde::Deserialize)]
    struct ErrorResponse {
        error: decode::Object<Code>,
    }
    #[derive(serde::Deserialize)]
    struct Code {
        code: String,
    }
    decode::parse::<ErrorResponse>(bytes).is_ok_and(|e| {
        matches!(
            e.error.0.code.as_str(),
            "content_filter" | "ResponsibleAIPolicyViolation"
        )
    })
}

fn signed_headers(
    keys: Credentials,
    region: &str,
    uri: &str,
    body: &[u8],
    time: std::time::SystemTime,
) -> Result<HeaderMap, Reason> {
    use aws_sigv4::{
        http_request::{SignableBody, SignableRequest, SigningSettings, sign},
        sign::v4,
    };
    use sha2::{Digest, Sha256};

    const INVALID: Reason = Reason::Authentication;
    if keys
        .expires_at
        .is_some_and(|expiry| expiry <= DateTime::<Utc>::from(time))
    {
        return Err(INVALID);
    }
    let identity = aws_credential_types::Credentials::new(
        keys.access_key_id,
        keys.secret_access_key,
        keys.session_token,
        keys.expires_at.map(Into::into),
        "blkit-inference",
    )
    .into();
    let params = v4::SigningParams::builder()
        .identity(&identity)
        .region(region)
        .name("bedrock")
        .time(time)
        .settings(SigningSettings::default())
        .build()
        .map_err(|_| INVALID)?
        .into();
    // Keep the raw payload out of the signer's optional request traces.
    let hash = super::super::hex(&Sha256::digest(body));
    let request = SignableRequest::new(
        "POST",
        uri,
        [("content-type", "application/json")].into_iter(),
        SignableBody::Precomputed(hash),
    )
    .map_err(|_| INVALID)?;
    // The AWS signer's trace output includes the access key ID. Suppress only
    // this synchronous library call, including when the host owns tracing.
    let signed =
        tracing::dispatcher::with_default(&tracing::Dispatch::none(), || sign(request, &params));
    let (instructions, _) = signed.map_err(|_| INVALID)?.into_parts();
    let mut headers = HeaderMap::new();
    for (name, value) in instructions.headers() {
        let name = reqwest::header::HeaderName::from_bytes(name.as_bytes()).map_err(|_| INVALID)?;
        let mut value = HeaderValue::from_str(value).map_err(|_| INVALID)?;
        value.set_sensitive(true);
        headers.insert(name, value);
    }
    Ok(headers)
}
