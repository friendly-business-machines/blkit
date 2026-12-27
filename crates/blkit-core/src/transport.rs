//! Transport policy shared by HTTP requests and inference. Only an anonymous,
//! literal loopback binding can opt out of HTTPS in the inference registry.
use reqwest::{
    Client, ClientBuilder, Url,
    header::{CONTENT_ENCODING, CONTENT_TYPE, HeaderMap},
};
use rustls::{ClientConfig, RootCertStore};

pub(crate) fn canonical_origin(input: &str) -> Option<String> {
    // Inspect the spelling first. URL parsing alone would silently remove
    // dot segments, empty user information, backslashes and control characters.
    let (scheme, rest) = input.split_once("://")?;
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if !scheme.eq_ignore_ascii_case("https")
        || authority.is_empty()
        || authority.ends_with(':')
        || authority.contains(['/', '@', '\\', '?', '#', '%'])
        || authority
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let url = Url::parse(input).ok()?;
    if let Some(domain) = url.domain() {
        rustls::pki_types::DnsName::try_from(domain).ok()?;
    }
    (url.port() != Some(0)).then(|| url.origin().ascii_serialization())
}

pub(crate) fn native_roots() -> Result<RootCertStore, String> {
    let native = rustls_native_certs::load_native_certs();
    let mut roots = RootCertStore::empty();
    let (loaded, invalid) = roots.add_parsable_certificates(native.certs);
    if loaded == 0 || invalid != 0 || !native.errors.is_empty() {
        return Err("HTTP platform trust unavailable, check SSL_CERT_FILE and SSL_CERT_DIR".into());
    }
    Ok(roots)
}
pub(crate) fn client_builder(
    roots: RootCertStore,
    https_only: bool,
) -> Result<ClientBuilder, String> {
    let tls = ClientConfig::builder_with_provider(rustls::crypto::ring::default_provider().into())
        .with_safe_default_protocol_versions()
        .map_err(|_| "HTTP TLS configuration unavailable")?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Client::builder()
        .tls_backend_preconfigured(tls)
        .https_only(https_only)
        .http1_only()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        // Hyper can retry a cancelled checkout of a reused connection.
        .pool_max_idle_per_host(0)
        .no_proxy()
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd())
}
pub(crate) fn json_identity(headers: &HeaderMap) -> bool {
    let mut types = headers.get_all(CONTENT_TYPE).iter();
    let Some(media) = types
        .next()
        .and_then(|v| v.to_str().ok()?.parse::<mime::Mime>().ok())
    else {
        return false;
    };
    types.next().is_none()
        && media.type_() == mime::APPLICATION
        && (media.suffix().unwrap_or(media.subtype()) == mime::JSON)
        && headers
            .get_all(CONTENT_ENCODING)
            .iter()
            .all(|v| v.as_bytes().eq_ignore_ascii_case(b"identity"))
}

#[cfg(test)]
#[path = "../tests/fixtures/https.rs"]
pub(crate) mod https;
