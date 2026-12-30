//! An HTTP/1.1 exchange under one budget, for any remote adapter that POSTs
//! JSON (spec 009, 3.4 and 3.11): one connection per exchange, TLS required
//! except for loopback, request bytes tracked, the response read up to a
//! maximum, redirects never followed, nothing retried.
//!
//! Credentials are host-supplied bearer tokens held in [`Secret`], which
//! never prints its value; nothing here logs.

use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt, Full};
use hyper::body::{Body, Bytes, Frame, SizeHint};
use hyper::header::{AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, HOST, RETRY_AFTER};
use hyper::{Request, StatusCode};
use hyper_util::rt::TokioIo;
use rustev_contract::remote::{ConnectionObservation, PhaseExpiry, TransportPhase};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;

use crate::budget::Budget;
use crate::phases::{PhaseClock, TransportPhases, phased};
use rustev_contract::output::RawOutput;
use rustev_contract::remote::{ExchangeRecord, MemberOutcome, WirePrincipal};

use crate::pool::{ConnectionPool, KeyMaterial, Lease, Pooled};
use crate::wire::{IoHooks, SentTracker, SharedHooks, TrackedIo};

/// A credential supplied by the host. Its `Debug` never shows the value,
/// and no identity or exchange record ever holds it.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Secret(value.into())
    }

    /// The value, for the one place that must send it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// A form this long is replaced wherever it stands. A shorter one is
/// replaced only as a whole word, so that ordinary text keeps its words, and
/// as a whole member name only when it is no possible field name.
const ANYWHERE_BYTES: usize = 16;
/// A form shorter than this is replaced only as a whole quoted or whole
/// text value.
const WORD_BYTES: usize = 4;
/// The most backslashes read as one escape: JSON text nested in JSON text.
const MAX_ESCAPE_RUN: usize = 16;

/// One value as it may stand in text, and what stands in for it.
struct Form {
    text: Vec<char>,
    len: usize,
    any_case: bool,
    credential: bool,
    stand_in: String,
}

/// The values one exchange sends and its evidence never holds (spec 009,
/// 3.9; spec 012, I-6; spec 020, 3.6): the credential, for which a fixed
/// marker stands in, and the principal reference, for which its evidence
/// digest stands in.
///
/// Each is found as sent and with JSON escapes; the reference as its bytes
/// (when they are text) and as the wire's hexadecimal, in either case.
#[doc(hidden)]
#[derive(Default)]
pub struct Redactor {
    forms: Vec<Form>,
}

impl fmt::Debug for Redactor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Redactor(<redacted>)")
    }
}

impl Redactor {
    /// Add a credential.
    pub fn credential(mut self, value: &str) -> Self {
        self.push(value, false, true, "<redacted>");
        self
    }

    /// Add a principal reference.
    pub(crate) fn principal(mut self, principal: Option<&WirePrincipal>) -> Self {
        if let Some(p) = principal {
            let digest = p.evidence().digest;
            self.push(&p.reference, true, false, &digest);
            if let Some(Ok(text)) = p.reference_bytes().map(String::from_utf8) {
                self.push(&text, false, false, &digest);
            }
        }
        self
    }

    fn push(&mut self, value: &str, any_case: bool, credential: bool, stand_in: &str) {
        let mut text: Vec<char> = value.chars().collect();
        // A run of backslashes is one unit: escaping changes its length.
        text.dedup_by(|a, b| *a == '\\' && *b == '\\');
        if !text.is_empty() {
            self.forms.push(Form {
                text,
                len: value.len(),
                any_case,
                credential,
                stand_in: stand_in.into(),
            });
        }
    }

    /// Replace the values in `text`.
    pub fn text(&self, text: &mut String) {
        if let Some(b) = self.replaced(text.as_bytes(), |_| true) {
            *text = String::from_utf8_lossy(&b).into_owned();
        }
    }

    /// Replace the values in a name an accepted answer supplies. As in an
    /// output, only a form of [`ANYWHERE_BYTES`] or more counts, so that a
    /// name the host declared keeps its words.
    pub(crate) fn name(&self, name: &mut String) {
        if let Some(b) = self.replaced(name.as_bytes(), |f| f.len >= ANYWHERE_BYTES) {
            *name = String::from_utf8_lossy(&b).into_owned();
        }
    }

    /// Replace the values in a received body. A body without them keeps its
    /// bytes.
    pub fn body(&self, body: &mut Vec<u8>) {
        if let Some(b) = self.replaced(body, |_| true) {
            *body = b;
        }
    }

    /// Replace the credential in a request the host built.
    pub fn request(&self, body: &mut Vec<u8>) {
        if let Some(b) = self.replaced(body, |f| f.credential) {
            *body = b;
        }
    }

    /// Replace the values in one exchange's evidence.
    pub fn evidence(
        &self,
        record: &mut ExchangeRecord,
        request: &mut Vec<u8>,
        response: &mut Option<Vec<u8>>,
    ) {
        self.record(record);
        self.request(request);
        if let Some(body) = response {
            self.body(body);
        }
    }

    /// Replace the values in every text of `record` the remote side wrote.
    pub fn record(&self, record: &mut ExchangeRecord) {
        for m in &mut record.members {
            if let MemberOutcome::Failure { detail, .. } = &mut m.outcome {
                self.text(detail);
            }
        }
        for s in record
            .route
            .iter_mut()
            .chain(&mut record.retry_after)
            .chain(&mut record.generation_id)
            .chain(&mut record.served.identity)
        {
            self.text(s);
        }
        if let Some(cost) = &mut record.reported_cost {
            self.text(&mut cost.amount);
            self.text(&mut cost.currency);
        }
        record.usage = std::mem::take(&mut record.usage)
            .into_iter()
            .map(|(mut k, v)| {
                self.text(&mut k);
                (k, v)
            })
            .collect();
        record.provider_extras = std::mem::take(&mut record.provider_extras)
            .into_iter()
            .map(|(mut k, mut v)| {
                self.text(&mut k);
                self.text(&mut v);
                (k, v)
            })
            .collect();
    }

    /// Replace the values in what one attempt answered: a failure's detail,
    /// or an output's texts, which a failure detail of the run may quote.
    /// An output is content, so only a form of [`ANYWHERE_BYTES`] or more
    /// counts there, and only one the request (as retained) does not hold.
    /// An output without its shape afterwards is `malformed_response`.
    pub fn outcome<C>(
        &self,
        outcome: &mut Result<RawOutput, (C, String)>,
        request: &[u8],
        malformed: C,
    ) {
        match outcome {
            Err((_, detail)) => self.text(detail),
            Ok(output) => match self.output(output, request) {
                None => {}
                Some(Ok(o)) => *output = o,
                Some(Err(_)) => {
                    *outcome = Err((malformed, "an answer without its shape".into()));
                }
            },
        }
    }

    /// The output with the values replaced; `None` when it holds none.
    fn output(
        &self,
        output: &RawOutput,
        request: &[u8],
    ) -> Option<Result<RawOutput, serde_json::Error>> {
        let bytes = serde_json::to_vec(output).ok()?;
        let forms: Vec<&Form> = self
            .forms
            .iter()
            .filter(|f| {
                f.len >= ANYWHERE_BYTES
                    && scan(&bytes, &[f]).is_some()
                    && scan(request, &[f]).is_none()
            })
            .collect();
        if forms.is_empty() {
            return None;
        }
        let mut value = serde_json::to_value(output).ok()?;
        replace_in(&mut value, &forms);
        Some(serde_json::from_value(value))
    }

    fn replaced(&self, text: &[u8], keep: impl Fn(&Form) -> bool) -> Option<Vec<u8>> {
        let forms: Vec<&Form> = self.forms.iter().filter(|f| keep(f)).collect();
        scan(text, &forms)
    }
}

/// Replace `forms` in every string and member name of `value`.
fn replace_in(value: &mut serde_json::Value, forms: &[&Form]) {
    use serde_json::Value;
    let replace = |s: &mut String| {
        if let Some(b) = scan(s.as_bytes(), forms) {
            *s = String::from_utf8_lossy(&b).into_owned();
        }
    };
    match value {
        Value::String(s) => replace(s),
        Value::Array(a) => a.iter_mut().for_each(|v| replace_in(v, forms)),
        Value::Object(o) => {
            *o = std::mem::take(o)
                .into_iter()
                .map(|(mut k, mut v)| {
                    replace(&mut k);
                    replace_in(&mut v, forms);
                    (k, v)
                })
                .collect();
        }
        _ => {}
    }
}

/// `text` with every one of `forms` replaced; `None` when none is there.
fn scan(text: &[u8], forms: &[&Form]) -> Option<Vec<u8>> {
    let mut out: Option<Vec<u8>> = None;
    let (mut at, mut copied) = (0, 0);
    while at < text.len() {
        let hit = forms.iter().find_map(|f| {
            let end = match_at(text, at, f)?;
            stands_alone(text, at, end, f).then_some((end, *f))
        });
        let Some((end, form)) = hit else {
            at += 1;
            continue;
        };
        let out = out.get_or_insert_with(Vec::new);
        out.extend_from_slice(&text[copied..at]);
        // A bare number of a JSON body becomes a string, so that the body
        // still parses.
        let quote: &[u8] = if is_bare(text, at, end) { b"\"" } else { b"" };
        out.extend_from_slice(quote);
        out.extend_from_slice(form.stand_in.as_bytes());
        out.extend_from_slice(quote);
        (at, copied) = (end, end);
    }
    let mut out = out?;
    out.extend_from_slice(&text[copied..]);
    Some(out)
}

fn escape_run(text: &[u8]) -> usize {
    text.iter()
        .take(MAX_ESCAPE_RUN)
        .take_while(|b| **b == b'\\')
        .count()
}

/// The end of `form` when it stands at `at`, each character as itself or as
/// a JSON escape.
fn match_at(text: &[u8], at: usize, form: &Form) -> Option<usize> {
    match_chars(text, at, &form.text, form.any_case)
}

fn match_chars(text: &[u8], at: usize, form: &[char], any_case: bool) -> Option<usize> {
    let mut end = at;
    let mut utf8 = [0; 4];
    let mut utf16 = [0; 2];
    for (i, c) in form.iter().enumerate() {
        let rest = &text[end..];
        if *c == '\\' {
            // The last backslashes of the run may begin the next escape.
            return (1..=escape_run(rest))
                .rev()
                .find_map(|n| match_chars(text, end + n, &form[i + 1..], any_case));
        }
        let literal = c.encode_utf8(&mut utf8).as_bytes();
        if rest
            .get(..literal.len())
            .is_some_and(|b| b == literal || (any_case && b.eq_ignore_ascii_case(literal)))
        {
            end += literal.len();
            continue;
        }
        let run = escape_run(rest);
        if run == 0 {
            return None;
        }
        let short = match c {
            '"' | '/' => *c as u8,
            '\n' => b'n',
            '\r' => b'r',
            '\t' => b't',
            '\u{8}' => b'b',
            '\u{c}' => b'f',
            _ => 0,
        };
        if short != 0 && rest.get(run) == Some(&short) {
            end += run + 1;
            continue;
        }
        for unit in c.encode_utf16(&mut utf16) {
            let rest = &text[end..];
            let run = escape_run(rest);
            let hex = rest.get(run + 1..run + 5)?;
            if run == 0 || rest[run] != b'u' {
                return None;
            }
            let found = u16::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
            let same = found == *unit
                || (any_case
                    && u8::try_from(found)
                        .is_ok_and(|b| u16::from(b.to_ascii_lowercase()) == *unit));
            if !same {
                return None;
            }
            end += run + 5;
        }
    }
    Some(end)
}

/// Whether a match counts at its place, by the form's length.
fn stands_alone(text: &[u8], at: usize, end: usize, form: &Form) -> bool {
    if form.len >= ANYWHERE_BYTES {
        return true;
    }
    let (before, after) = (&text[..at], &text[end..]);
    // A number or `true` of the body is its structure.
    if is_bare(text, at, end) {
        return false;
    }
    if is_name(before, after) {
        return form.len >= WORD_BYTES && !may_be_field(form);
    }
    let quote_or_end = |b: Option<&u8>| matches!(b, None | Some(b'"' | b'\\'));
    if form.len < WORD_BYTES {
        return matches!(before.last(), None | Some(b'"')) && quote_or_end(after.first());
    }
    let word = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-') || b >= 0x80;
    let joined = |near: Option<&u8>, next: Option<&u8>| match near {
        Some(b'.') => next.is_some_and(|b| word(*b)),
        Some(b) => word(*b),
        None => false,
    };
    // The last character of an escape is no letter of a word.
    let escaped = matches!(before, [.., b'\\', b'n' | b'r' | b't' | b'b' | b'f'])
        || matches!(before, [.., b'\\', b'u', _, _, _, _]);
    (escaped || !joined(before.last(), before.iter().nth_back(1)))
        && !joined(after.first(), after.get(1))
}

fn neighbours<'a>(before: &'a [u8], after: &'a [u8]) -> (Option<&'a u8>, Option<&'a u8>) {
    let solid = |b: &&u8| !b.is_ascii_whitespace();
    (before.iter().rev().find(solid), after.iter().find(solid))
}

/// A JSON number or literal: a value outside quotes.
fn is_bare(text: &[u8], at: usize, end: usize) -> bool {
    let value = &text[at..end];
    (value.iter().all(u8::is_ascii_digit) || matches!(value, b"true" | b"false" | b"null"))
        && matches!(
            neighbours(&text[..at], &text[end..]),
            (Some(b':' | b',' | b'['), Some(b',' | b']' | b'}'))
        )
}

/// Whether a member name with this form may be one the wire format defines:
/// letters and `_` only.
fn may_be_field(form: &Form) -> bool {
    let letter = |c: &char| c.is_ascii_alphabetic() || *c == '_';
    form.text.iter().all(letter)
}

/// A whole JSON member name.
fn is_name(before: &[u8], after: &[u8]) -> bool {
    before.last() == Some(&b'"')
        && after.first() == Some(&b'"')
        && matches!(neighbours(b"", &after[1..]), (_, Some(b':')))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Http,
    Https,
}

/// Where an adapter sends its exchanges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub scheme: Scheme,
    /// A host name or an IP literal (without brackets).
    pub host: String,
    pub port: u16,
    /// A path prefix without a trailing `/`, possibly empty.
    pub base_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndpointError {
    Syntax(String),
    /// Plain `http` is allowed only for loopback (3.11).
    PlaintextNotLoopback,
    Tls(String),
}

impl fmt::Display for EndpointError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EndpointError::Syntax(s) => write!(f, "endpoint: {s}"),
            EndpointError::PlaintextNotLoopback => {
                write!(f, "endpoint: TLS is required except for loopback")
            }
            EndpointError::Tls(s) => write!(f, "endpoint TLS configuration: {s}"),
        }
    }
}

impl std::error::Error for EndpointError {}

impl Endpoint {
    /// Parse `http[s]://host[:port][/base]`. User info, queries and
    /// fragments are refused.
    pub fn parse(url: &str) -> Result<Endpoint, EndpointError> {
        let bad = |why: &str| EndpointError::Syntax(why.to_string());
        let (scheme, rest) = if let Some(r) = url.strip_prefix("https://") {
            (Scheme::Https, r)
        } else if let Some(r) = url.strip_prefix("http://") {
            (Scheme::Http, r)
        } else {
            return Err(bad("the scheme must be http or https"));
        };
        if rest.contains(['@', '?', '#']) {
            return Err(bad("user info, query and fragment are not allowed"));
        }
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        let default_port = match scheme {
            Scheme::Http => 80,
            Scheme::Https => 443,
        };
        let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
            let end = v6.find(']').ok_or_else(|| bad("unclosed IPv6 literal"))?;
            let host = &v6[..end];
            let port = match &v6[end + 1..] {
                "" => default_port,
                p => p
                    .strip_prefix(':')
                    .and_then(|p| p.parse().ok())
                    .ok_or_else(|| bad("bad port"))?,
            };
            (host.to_string(), port)
        } else {
            match authority.rsplit_once(':') {
                Some((h, p)) => (h.to_string(), p.parse().map_err(|_| bad("bad port"))?),
                None => (authority.to_string(), default_port),
            }
        };
        if host.is_empty() {
            return Err(bad("empty host"));
        }
        Ok(Endpoint {
            scheme,
            host,
            port,
            base_path: path.trim_end_matches('/').to_string(),
        })
    }

    /// A loopback IP literal, or `localhost` (connected only through
    /// loopback addresses).
    pub fn is_loopback(&self) -> bool {
        self.host.eq_ignore_ascii_case("localhost")
            || self.host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    }

    fn authority(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

/// What came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpReply {
    pub status: u16,
    /// The `Retry-After` value, verbatim; recorded, never slept on.
    pub retry_after: Option<String>,
    pub body: Vec<u8>,
}

/// Why no complete reply came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportError {
    /// Resolution, connect or handshake failed; no request byte left.
    Unsent(String),
    /// The connection failed after request bytes may have left.
    Interrupted(String),
    /// The response body exceeds the maximum; reading stopped there.
    TooLarge { limit: usize },
    /// The budget, or a shorter transport limit, ran out.
    Expired { sent: bool },
    /// A transport phase's allowance ran out under an enabled phase policy
    /// (spec 020, 3.4); the expiry names the phase and its code.
    PhaseExpired(PhaseExpiry),
}

/// The default TLS client configuration: the webpki roots, `ring`.
pub fn default_tls() -> Result<Arc<rustls::ClientConfig>, EndpointError> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| EndpointError::Tls(e.to_string()))?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(Arc::new(config))
}

/// POSTs JSON documents to one endpoint.
#[derive(Clone)]
pub struct HttpTransport {
    endpoint: Endpoint,
    tls: Option<tokio_rustls::TlsConnector>,
    bearer: Option<Secret>,
    transport_timeout: Option<Duration>,
    phases: TransportPhases,
    pool: Option<PoolUse>,
}

/// A pooled HTTP/1.1 connection (spec 020, 3.5): its request sender and the
/// hooks its stream reports to, swapped for each exchange that uses it.
pub struct HttpConn {
    sender: hyper::client::conn::http1::SendRequest<SignalBody>,
    hooks: SharedHooks,
}

impl Pooled for HttpConn {
    fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }
}

/// The connection pool of the HTTP binding.
pub type HttpPool = ConnectionPool<HttpConn>;

#[derive(Clone)]
struct PoolUse {
    pool: Arc<HttpPool>,
    material: KeyMaterial,
}

impl fmt::Debug for HttpTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpTransport")
            .field("endpoint", &self.endpoint)
            .field("tls", &self.tls.is_some())
            .field("bearer", &self.bearer)
            .field("transport_timeout", &self.transport_timeout)
            .field("phases", &self.phases)
            .field("pooled", &self.pool.is_some())
            .finish()
    }
}

impl HttpTransport {
    /// Refuses plain `http` to anything but loopback. `tls` overrides the
    /// default configuration for `https` (a private root, for example).
    pub fn new(
        endpoint: Endpoint,
        tls: Option<Arc<rustls::ClientConfig>>,
        bearer: Option<Secret>,
        transport_timeout: Option<Duration>,
    ) -> Result<Self, EndpointError> {
        let tls = match endpoint.scheme {
            Scheme::Http if !endpoint.is_loopback() => {
                return Err(EndpointError::PlaintextNotLoopback);
            }
            Scheme::Http => None,
            Scheme::Https => Some(tokio_rustls::TlsConnector::from(match tls {
                Some(c) => c,
                None => default_tls()?,
            })),
        };
        Ok(HttpTransport {
            endpoint,
            tls,
            bearer,
            transport_timeout,
            phases: TransportPhases::Disabled,
            pool: None,
        })
    }

    /// Reuse connections from `pool` under the isolation key `material`
    /// names (spec 020, 3.5), for [`Self::post_observed`]. The per-exchange
    /// principal digest is filled in per call.
    pub fn with_pool(mut self, pool: Arc<HttpPool>, material: KeyMaterial) -> Self {
        self.pool = Some(PoolUse { pool, material });
        self
    }

    /// Divide every exchange's budget into phase ceilings (spec 020, 3.4).
    /// The caller validates the policy first; disabled changes nothing.
    pub fn with_phases(mut self, phases: TransportPhases) -> Self {
        self.phases = phases;
        self
    }

    /// Replaces this transport's credential in what an exchange hands out.
    #[doc(hidden)]
    pub fn redactor(&self) -> Redactor {
        let value = self.bearer.as_ref().map_or("", Secret::expose);
        Redactor::default().credential(value)
    }

    pub fn phases(&self) -> &TransportPhases {
        &self.phases
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// POST `body` to `path` under the endpoint's base path, within the
    /// budget (and the transport timeout, when shorter). Request bytes are
    /// tracked by `sent`; an aborted tracker refuses to send.
    pub async fn post(
        &self,
        path: &str,
        body: Vec<u8>,
        max_response_bytes: usize,
        budget: &Budget,
        sent: &SentTracker,
    ) -> Result<HttpReply, TransportError> {
        let deadline = budget.phase_deadline(self.transport_timeout);
        let clock = self
            .phases
            .policy()
            .map(|p| PhaseClock::start(*p, *budget, TransportPhase::Resolution));
        let run = async {
            let exchange = self.exchange(path, body, max_response_bytes, sent, clock.clone());
            match &clock {
                Some(c) => phased(c, sent, exchange).await,
                None => exchange.await,
            }
        };
        match tokio::time::timeout_at(deadline, run).await {
            Ok(r) => r,
            Err(_) => Err(TransportError::Expired {
                sent: sent.may_have_sent(),
            }),
        }
    }

    async fn connect(&self, clock: &Option<PhaseClock>) -> Result<TcpStream, TransportError> {
        let unsent = |e: std::io::Error| TransportError::Unsent(format!("connect: {e}"));
        let addrs: Vec<SocketAddr> =
            tokio::net::lookup_host((self.endpoint.host.as_str(), self.endpoint.port))
                .await
                .map_err(|e| TransportError::Unsent(format!("resolve: {e}")))?
                .filter(|a| self.endpoint.scheme == Scheme::Https || a.ip().is_loopback())
                .collect();
        if let Some(c) = clock {
            c.enter(TransportPhase::Connect);
        }
        let mut last = TransportError::Unsent("resolve: no usable address".into());
        for a in addrs {
            match TcpStream::connect(a).await {
                Ok(s) => {
                    let _ = s.set_nodelay(true);
                    return Ok(s);
                }
                Err(e) => last = unsent(e),
            }
        }
        Err(last)
    }

    async fn exchange(
        &self,
        path: &str,
        body: Vec<u8>,
        max: usize,
        sent: &SentTracker,
        clock: Option<PhaseClock>,
    ) -> Result<HttpReply, TransportError> {
        let tcp = self.connect(&clock).await?;
        let enter = |p| {
            if let Some(c) = &clock {
                c.enter(p);
            }
        };
        match &self.tls {
            None => {
                enter(TransportPhase::RequestWrite);
                let io = TrackedIo::new(tcp, sent.clone()).with_clock(clock.clone());
                self.http1(io, path, body, max, sent, clock).await
            }
            Some(connector) => {
                let name = rustls::pki_types::ServerName::try_from(self.endpoint.host.clone())
                    .map_err(|e| TransportError::Unsent(format!("server name: {e}")))?;
                enter(TransportPhase::SecureHandshake);
                let tls = connector
                    .connect(name, tcp)
                    .await
                    .map_err(|e| TransportError::Unsent(format!("TLS handshake: {e}")))?;
                enter(TransportPhase::RequestWrite);
                let io = TrackedIo::new(tls, sent.clone()).with_clock(clock.clone());
                self.http1(io, path, body, max, sent, clock).await
            }
        }
    }

    async fn http1<S>(
        &self,
        stream: S,
        path: &str,
        body: Vec<u8>,
        max: usize,
        sent: &SentTracker,
        clock: Option<PhaseClock>,
    ) -> Result<HttpReply, TransportError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let failed = |what: &str, e: &dyn fmt::Display| {
            let d = format!("{what}: {e}");
            if sent.may_have_sent() {
                TransportError::Interrupted(d)
            } else {
                TransportError::Unsent(d)
            }
        };
        let (mut sender, conn) =
            hyper::client::conn::http1::handshake::<_, SignalBody>(TokioIo::new(stream))
                .await
                .map_err(|e| failed("http handshake", &e))?;
        tokio::pin!(conn);
        let req = self.request(path, body, clock)?;
        let send = sender.send_request(req);
        tokio::pin!(send);
        let resp = tokio::select! {
            r = &mut send => r,
            c = &mut conn => match c {
                Err(e) => return Err(failed("connection", &e)),
                Ok(()) => (&mut send).await,
            },
        }
        .map_err(|e| failed("request", &e))?;
        let status = resp.status();
        let retry_after = resp
            .headers()
            .get(RETRY_AFTER)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
        let declared = resp
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok());
        if declared.is_some_and(|n| n > max as u64) {
            return Err(TransportError::TooLarge { limit: max });
        }
        let mut body = resp.into_body();
        let mut buf = Vec::new();
        let mut conn_done = false;
        loop {
            let frame = if conn_done {
                body.frame().await
            } else {
                tokio::select! {
                    f = body.frame() => f,
                    c = &mut conn => {
                        conn_done = true;
                        if let Err(e) = c {
                            return Err(failed("connection", &e));
                        }
                        continue;
                    }
                }
            };
            match frame {
                None => break,
                Some(Err(e)) => return Err(failed("response body", &e)),
                Some(Ok(f)) => {
                    if let Ok(data) = f.into_data() {
                        if buf.len() + data.len() > max {
                            return Err(TransportError::TooLarge { limit: max });
                        }
                        buf.extend_from_slice(&data);
                    }
                }
            }
        }
        Ok(HttpReply {
            status: status_code(status),
            retry_after,
            body: buf,
        })
    }
}

impl HttpTransport {
    fn request(
        &self,
        path: &str,
        body: Vec<u8>,
        clock: Option<PhaseClock>,
    ) -> Result<Request<SignalBody>, TransportError> {
        let mut req = Request::post(format!("{}{}", self.endpoint.base_path, path))
            .header(HOST, self.endpoint.authority())
            .header(CONTENT_TYPE, "application/json")
            .header(CONTENT_LENGTH, body.len());
        if let Some(b) = &self.bearer {
            req = req.header(AUTHORIZATION, format!("Bearer {}", b.expose()));
        }
        req.body(SignalBody {
            inner: Full::new(Bytes::from(body)),
            clock,
        })
        .map_err(|e| TransportError::Unsent(format!("request: {e}")))
    }

    /// [`Self::post`], on a pooled connection when a pool is configured:
    /// an idle connection under exactly this exchange's isolation key, or a
    /// fresh one within the pool's bounds. Also returns what evidence
    /// states about the connection. A pool with no room is
    /// `transport_unsent`; a stale connection fails as its bytes say, and
    /// is never replaced mid-exchange (spec 020, 3.5).
    pub async fn post_observed(
        &self,
        path: &str,
        body: Vec<u8>,
        max_response_bytes: usize,
        budget: &Budget,
        sent: &SentTracker,
        principal_digest: Option<String>,
    ) -> (
        Result<HttpReply, TransportError>,
        Option<ConnectionObservation>,
    ) {
        let Some(pu) = &self.pool else {
            return (
                self.post(path, body, max_response_bytes, budget, sent)
                    .await,
                None,
            );
        };
        let deadline = budget.phase_deadline(self.transport_timeout);
        let mut material = pu.material.clone();
        material.principal = principal_digest;
        let key = material.key();
        let mut lease = match tokio::time::timeout_at(deadline, pu.pool.acquire(&key, budget)).await
        {
            Ok(Ok(l)) => l,
            _ => {
                return (
                    Err(TransportError::Unsent(
                        "the connection pool has no room within the budget".into(),
                    )),
                    None,
                );
            }
        };
        let clock = self
            .phases
            .policy()
            .map(|p| PhaseClock::start(*p, *budget, TransportPhase::Resolution));
        let run = async {
            let exchange = self.pooled(
                &mut lease,
                path,
                body,
                max_response_bytes,
                sent,
                clock.clone(),
            );
            match &clock {
                Some(c) => phased(c, sent, exchange).await,
                None => exchange.await,
            }
        };
        let result = match tokio::time::timeout_at(deadline, run).await {
            Ok(r) => r,
            Err(_) => Err(TransportError::Expired {
                sent: sent.may_have_sent(),
            }),
        };
        let mut observed = lease.observation(key.digest.as_deref().unwrap_or("none"));
        if let Some(c) = lease.conn() {
            // Idle: no exchange's tracker or clock is reachable from it.
            let idle = SentTracker::new();
            idle.try_abort();
            *c.hooks.lock().unwrap_or_else(|e| e.into_inner()) = IoHooks {
                sent: idle,
                clock: None,
            };
        }
        let eviction = pu.pool.release(lease, result.is_ok());
        if let Some(o) = &mut observed {
            o.eviction = eviction;
        }
        (result, observed)
    }

    async fn pooled(
        &self,
        lease: &mut Lease<HttpConn>,
        path: &str,
        body: Vec<u8>,
        max: usize,
        sent: &SentTracker,
        clock: Option<PhaseClock>,
    ) -> Result<HttpReply, TransportError> {
        let failed = |what: &str, e: &dyn fmt::Display| {
            let d = format!("{what}: {e}");
            if sent.may_have_sent() {
                TransportError::Interrupted(d)
            } else {
                TransportError::Unsent(d)
            }
        };
        let enter = |p| {
            if let Some(c) = &clock {
                c.enter(p);
            }
        };
        let hooks = IoHooks {
            sent: sent.clone(),
            clock: clock.clone(),
        };
        if lease.conn().is_none() {
            let tcp = self.connect(&clock).await?;
            let shared: SharedHooks = Arc::new(std::sync::Mutex::new(hooks.clone()));
            let sender = match &self.tls {
                None => {
                    enter(TransportPhase::RequestWrite);
                    spawn_http1(TrackedIo::shared(tcp, shared.clone()))
                        .await
                        .map_err(|e| failed("http handshake", &e))?
                }
                Some(connector) => {
                    let name = rustls::pki_types::ServerName::try_from(self.endpoint.host.clone())
                        .map_err(|e| TransportError::Unsent(format!("server name: {e}")))?;
                    enter(TransportPhase::SecureHandshake);
                    let tls = connector
                        .connect(name, tcp)
                        .await
                        .map_err(|e| TransportError::Unsent(format!("TLS handshake: {e}")))?;
                    enter(TransportPhase::RequestWrite);
                    spawn_http1(TrackedIo::shared(tls, shared.clone()))
                        .await
                        .map_err(|e| failed("http handshake", &e))?
                }
            };
            lease.fill(HttpConn {
                sender,
                hooks: shared,
            });
        } else {
            // Reuse skips resolution, connect and handshake; their unused
            // ceilings are not carried over (spec 020, 3.4).
            enter(TransportPhase::RequestWrite);
        }
        let conn = lease.conn_mut().expect("filled above");
        *conn.hooks.lock().unwrap_or_else(|e| e.into_inner()) = hooks;
        // A stale connection found closed here has sent nothing.
        conn.sender
            .ready()
            .await
            .map_err(|e| failed("pooled connection", &e))?;
        let req = self.request(path, body, clock)?;
        let resp = conn
            .sender
            .send_request(req)
            .await
            .map_err(|e| failed("request", &e))?;
        let status = resp.status();
        let retry_after = resp
            .headers()
            .get(RETRY_AFTER)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
        let declared = resp
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok());
        if declared.is_some_and(|n| n > max as u64) {
            return Err(TransportError::TooLarge { limit: max });
        }
        let mut body = resp.into_body();
        let mut buf = Vec::new();
        loop {
            match body.frame().await {
                None => break,
                Some(Err(e)) => return Err(failed("response body", &e)),
                Some(Ok(f)) => {
                    if let Ok(data) = f.into_data() {
                        if buf.len() + data.len() > max {
                            return Err(TransportError::TooLarge { limit: max });
                        }
                        buf.extend_from_slice(&data);
                    }
                }
            }
        }
        Ok(HttpReply {
            status: status_code(status),
            retry_after,
            body: buf,
        })
    }
}

/// An HTTP/1.1 handshake whose connection is driven by its own task, so the
/// sender can carry later exchanges.
async fn spawn_http1<S>(
    stream: S,
) -> Result<hyper::client::conn::http1::SendRequest<SignalBody>, hyper::Error>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (sender, conn) =
        hyper::client::conn::http1::handshake::<_, SignalBody>(TokioIo::new(stream)).await?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    Ok(sender)
}

/// A request body that tells the phase clock when the connection took it,
/// so the next completed flush ends the request-write phase (spec 020, 3.4).
struct SignalBody {
    inner: Full<Bytes>,
    clock: Option<PhaseClock>,
}

impl Body for SignalBody {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let r = std::pin::Pin::new(&mut self.inner).poll_frame(cx);
        if r.is_ready()
            && let Some(c) = &self.clock
        {
            c.body_taken();
        }
        r
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

fn status_code(s: StatusCode) -> u16 {
    s.as_u16()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_parse_and_plaintext_is_loopback_only() {
        let e = Endpoint::parse("http://127.0.0.1:8080/base/").unwrap();
        assert_eq!(
            (e.scheme, e.host.as_str(), e.port, e.base_path.as_str()),
            (Scheme::Http, "127.0.0.1", 8080, "/base")
        );
        assert!(e.is_loopback());
        let v6 = Endpoint::parse("http://[::1]:9").unwrap();
        assert!(v6.is_loopback());
        assert_eq!(v6.authority(), "[::1]:9");
        assert_eq!(
            Endpoint::parse("https://example.invalid").unwrap().port,
            443
        );
        for bad in [
            "ftp://x",
            "http://u:p@127.0.0.1",
            "http://127.0.0.1/?q",
            "http://:80",
            "http://127.0.0.1:x",
        ] {
            assert!(Endpoint::parse(bad).is_err(), "{bad}");
        }
        let far = Endpoint::parse("http://192.0.2.1:80").unwrap();
        assert_eq!(
            HttpTransport::new(far, None, None, None).err(),
            Some(EndpointError::PlaintextNotLoopback)
        );
        let tls = Endpoint::parse("https://192.0.2.1").unwrap();
        assert!(HttpTransport::new(tls, None, None, None).is_ok());
    }

    #[test]
    fn secrets_never_print() {
        let s = Secret::new("SYNTHETIC-TOKEN");
        assert!(!format!("{s:?}").contains("SYNTHETIC-TOKEN"));
        let t = HttpTransport::new(
            Endpoint::parse("http://127.0.0.1:1").unwrap(),
            None,
            Some(s),
            None,
        )
        .unwrap();
        assert!(!format!("{t:?}").contains("SYNTHETIC-TOKEN"));
    }

    fn reference(bytes: &[u8]) -> (WirePrincipal, String) {
        let p = WirePrincipal::encode(bytes, "synthetic-map/1", "s").unwrap();
        let digest = p.evidence().digest;
        (p, digest)
    }

    fn redacted(r: &Redactor, s: &str) -> String {
        let mut body = s.as_bytes().to_vec();
        r.body(&mut body);
        String::from_utf8(body).unwrap()
    }

    #[test]
    fn a_stand_in_replaces_a_value_as_sent_and_as_escaped() {
        let r = Redactor::default().credential("SYNTHETIC/key\"0123456789");
        for echo in [
            r#"SYNTHETIC/key"0123456789"#,
            r#"SYNTHETIC/key\"0123456789"#,
            r#"SYNTHETIC\/key\"0123456789"#,
            r#"SYNTHETIC\\/key\\\"0123456789"#,
            r#"\u0053YNTHETIC\u002Fkey\u00220123456789"#,
            r#"\u0053YNTHETIC\u002fkey\\u00220123456789"#,
        ] {
            assert_eq!(
                redacted(&r, &format!("a {echo} b{echo}")),
                "a <redacted> b<redacted>"
            );
        }
        let (p, digest) = reference("jos\u{e9}\\\u{1f600}\n-SYNTHETIC".as_bytes());
        let r = Redactor::default().principal(Some(&p));
        for echo in [
            p.reference.clone(),
            p.reference.to_uppercase(),
            "jos\u{e9}\\\u{1f600}\n-SYNTHETIC".to_string(),
            r#"jos\u00E9\\\ud83d\uDE00\n-SYNTHETIC"#.to_string(),
        ] {
            assert_eq!(redacted(&r, &format!("[{echo}]")), format!("[{digest}]"));
        }
    }

    #[test]
    fn text_without_the_value_keeps_its_bytes() {
        let (p, _) = reference(b"SYNTHETIC-principal");
        let r = Redactor::default()
            .credential("SYNTHETIC-key-0123456789")
            .principal(Some(&p));
        let mut body = b"{ \"a\" : \"SYNTHETIC-key-012345678\",\xff\\u12 \\\\\\ }\\".to_vec();
        let before = body.clone();
        r.body(&mut body);
        assert_eq!(body, before);
        // An empty credential is no value.
        assert_eq!(redacted(&Redactor::default().credential(""), "a b"), "a b");
    }

    #[test]
    fn a_short_value_is_replaced_only_as_a_whole_word() {
        let r = Redactor::default().credential("type");
        for same in [
            r#"{"type":"a typed prototype"}"#,
            "error.type",
            "type_id sub-type",
        ] {
            assert_eq!(redacted(&r, same), same);
        }
        assert_eq!(
            redacted(&r, r#"{"note":"no type.","n":"\ntype\n","v":"type"}"#),
            r#"{"note":"no <redacted>.","n":"\n<redacted>\n","v":"<redacted>"}"#
        );
        // Numbers and literals of a body are its structure.
        for (v, same) in [
            ("12345", r#"{"n":12345,"p":0.12345}"#),
            ("true", r#"{"ok":true}"#),
        ] {
            assert_eq!(redacted(&Redactor::default().credential(v), same), same);
        }
        // Under four bytes, only a whole value.
        let r = Redactor::default().credential("a");
        assert_eq!(
            redacted(&r, r#"{"a":"not a number","v":"a"}"#),
            r#"{"a":"not a number","v":"<redacted>"}"#
        );
    }

    #[test]
    fn a_member_name_is_replaced_unless_it_may_be_a_field_of_the_wire() {
        let name = |v: &str| {
            redacted(
                &Redactor::default().credential(v),
                &format!(r#"{{"{v}": {{"n":1}}}}"#),
            )
        };
        for v in [
            "user-1234",
            "12345",
            "a.b@c",
            "jos\u{e9}",
            "SYNTHETIC_0123456789",
        ] {
            assert_eq!(name(v), r#"{"<redacted>": {"n":1}}"#, "{v}");
        }
        for v in ["usage", "input_tokens", "q0"] {
            assert_eq!(name(v), format!(r#"{{"{v}": {{"n":1}}}}"#));
        }
        let (p, digest) = reference(b"user-1234");
        let r = Redactor::default().principal(Some(&p));
        for echo in ["user-1234", &p.reference, &p.reference.to_uppercase()] {
            assert_eq!(
                redacted(&r, &format!(r#"{{"{echo}" : 1}}"#)),
                format!(r#"{{"{digest}" : 1}}"#)
            );
        }
    }

    #[test]
    fn a_long_number_becomes_a_string_so_the_body_still_parses() {
        let r = Redactor::default().credential("12345678901234567890");
        assert_eq!(
            redacted(&r, r#"{"n": 12345678901234567890}"#),
            r#"{"n": "<redacted>"}"#
        );
    }

    #[test]
    fn an_answer_keeps_what_the_request_held() {
        let (p, digest) = reference(b"SYNTHETIC-principal");
        let r = Redactor::default().principal(Some(&p));
        let after = |request: &[u8]| {
            let mut o = Ok(RawOutput::Label("SYNTHETIC-principal".into()));
            r.outcome(&mut o, request, ());
            o
        };
        assert_eq!(after(b"{}"), Ok(RawOutput::Label(digest)));
        assert_eq!(
            after(br#"{"options":["SYNTHETIC-principal"]}"#),
            Ok(RawOutput::Label("SYNTHETIC-principal".into()))
        );
    }

    #[test]
    fn a_redactor_never_prints_its_values() {
        let r = Redactor::default().credential("SYNTHETIC-key");
        assert_eq!(format!("{r:?}"), "Redactor(<redacted>)");
    }
}
