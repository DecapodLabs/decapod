//! Cloud MFA browser handoff, secret redaction, and interactive masked verification.
//!
//! Security boundary:
//! - TOTP setup keys (`otpauth://`, base32 shared secrets) and QR payloads remain
//!   strictly in the first-party browser enrollment UI.
//! - Terminal transcripts, agent messages, logs, error strings, and JSON diagnostics
//!   never emit TOTP setup keys, QR payloads, one-time codes, session tokens, or
//!   refresh material.
//! - Interactive 6-digit terminal prompts echo only `*` masked feedback, keep the
//!   prompt open after rejected or expired codes, require an explicit retry to create
//!   a fresh challenge, and reconcile ambiguous verification responses via authoritative
//!   readback before any replay.

use crate::core::cloud_session::Session;
use crate::core::error::{
    CloudAuthDiagnostic, CloudAuthErrorCode, CloudAuthStatus, CloudFailureClass, DecapodError,
};
use serde_json::Value;
use std::fmt;
use std::io::{self, Read, Write};

/// First-party Darkmatter browser destination for authenticator setup.
pub const CLOUD_MFA_SETUP_URL: &str = crate::core::cloud_client::CLOUD_DARKMATTER_URL;

const FORBIDDEN_HANDOFF_QUERY_KEYS: &[&str] = &[
    "secret",
    "totp_secret",
    "setup_key",
    "enrollment_key",
    "manual_entry_key",
    "shared_secret",
    "base32_secret",
    "otpauth",
    "totp",
    "otp",
    "totp_code",
    "mfa_code",
    "one_time_code",
    "verification_code",
    "qr",
    "qr_code",
    "qr_svg",
    "qr_payload",
    "token",
    "access_token",
    "refresh_token",
    "id_token",
    "session_token",
    "pkce_verifier",
    "poll_secret",
    "api_key",
    "apikey",
    "password",
    "recovery_code",
    "backup_code",
];

/// Build the clean first-party browser handoff URL for MFA authenticator setup or step-up.
///
/// Never embeds setup keys, QR payloads, one-time codes, or session tokens.
pub fn mfa_handoff_url(repo_slug: Option<&str>) -> String {
    crate::core::cloud_client::darkmatter_destination_url(repo_slug, Some("mfa"))
}

/// Validate that a browser handoff URL is safe to emit to terminal output or agents.
///
/// Enforces `https://` (or loopback `http://127.0.0.1:` / `http://[::1]:` exclusively
/// in `DECAPOD_TEST_MODE=1`), forbids userinfo, URI fragments, control characters,
/// `otpauth://` / `data:` schemes, and sensitive query parameters or token values.
pub fn validate_mfa_handoff_url(raw: &str) -> Result<String, DecapodError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 2048
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(DecapodError::ValidationError(
            "Cloud MFA browser handoff URL is empty, oversized, or contains invalid characters."
                .into(),
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("otpauth://") || lower.starts_with("data:") {
        return Err(DecapodError::ValidationError(
            "Cloud MFA browser handoff URL must never carry an otpauth URI or inline QR payload."
                .into(),
        ));
    }
    let test_mode = std::env::var("DECAPOD_TEST_MODE").as_deref() == Ok("1");
    let after_scheme = if let Some(rest) = trimmed.strip_prefix("https://") {
        rest
    } else if test_mode
        && (trimmed.starts_with("http://127.0.0.1:") || trimmed.starts_with("http://[::1]:"))
    {
        &trimmed["http://".len()..]
    } else {
        return Err(DecapodError::ValidationError(
            "Cloud MFA browser handoff URL must use an explicit https:// scheme.".into(),
        ));
    };
    if trimmed.contains('#') {
        return Err(DecapodError::ValidationError(
            "Cloud MFA browser handoff URL must not include a URI fragment.".into(),
        ));
    }
    let authority = after_scheme.split(['/', '?']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return Err(DecapodError::ValidationError(
            "Cloud MFA browser handoff URL authority is invalid or embeds userinfo.".into(),
        ));
    }
    if let Some((_, query)) = trimmed.split_once('?') {
        for pair in query.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let key_lc = k.to_ascii_lowercase();
            if FORBIDDEN_HANDOFF_QUERY_KEYS.contains(&key_lc.as_str()) {
                return Err(DecapodError::ValidationError(
                    "Cloud MFA browser handoff URL must not embed sensitive query parameters."
                        .into(),
                ));
            }
            if contains_sensitive_mfa_or_token_material(v) {
                return Err(DecapodError::ValidationError(
                    "Cloud MFA browser handoff URL query value contains sensitive material.".into(),
                ));
            }
        }
    }
    Ok(trimmed.to_owned())
}

/// Whether a JSON object field name denotes sensitive MFA, OTP, QR, or credential material.
pub fn is_sensitive_mfa_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    if lower == "authorization_url" || lower == "authorization_state" {
        return false;
    }
    lower.contains("secret")
        || lower.contains("otpauth")
        || lower.contains("totp")
        || lower.contains("setup_key")
        || lower.contains("enrollment_key")
        || lower.contains("manual_entry")
        || lower.contains("provisioning_uri")
        || lower.contains("qr_code")
        || lower.contains("qr_svg")
        || lower.contains("qr_payload")
        || lower == "qr"
        || lower == "otp"
        || lower.contains("one_time_code")
        || lower.contains("mfa_code")
        || lower.contains("verification_code")
        || lower.contains("recovery_code")
        || lower.contains("backup_code")
        || lower.contains("token")
        || lower == "refresh"
        || lower.contains("refresh_material")
        || lower.contains("password")
        || lower.contains("credential")
        || lower == "authorization"
        || lower == "authorization_header"
        || lower == "apikey"
        || lower == "api_key"
        || lower == "pkce_verifier"
        || lower == "poll_secret"
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+' | b'/' | b'=' | b'~')
}

fn is_uri_char(b: u8) -> bool {
    !b.is_ascii_whitespace()
        && !matches!(
            b,
            b'"' | b'\'' | b'<' | b'>' | b')' | b']' | b'}' | b',' | b';'
        )
}

fn is_jwt_segment(seg: &str) -> bool {
    seg.len() >= 4
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn looks_like_jwt(token: &str) -> bool {
    if !token.starts_with("eyJ") {
        return false;
    }
    let mut parts = token.split('.');
    let Some(h) = parts.next() else {
        return false;
    };
    let Some(p) = parts.next() else {
        return false;
    };
    let Some(s) = parts.next() else {
        return false;
    };
    parts.next().is_none() && is_jwt_segment(h) && is_jwt_segment(p) && is_jwt_segment(s)
}

fn is_base32_totp_secret(candidate: &str) -> bool {
    let trimmed = candidate.trim_end_matches('=');
    trimmed.len() >= 16
        && trimmed.len() <= 128
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_uppercase() || (b'2'..=b'7').contains(&b))
        && trimmed.bytes().any(|b| b.is_ascii_uppercase())
        && trimmed.bytes().any(|b| (b'2'..=b'7').contains(&b))
}

fn is_six_to_eight_digit_otp(value: &str) -> bool {
    let trimmed = value.trim();
    (6..=8).contains(&trimmed.len()) && trimmed.bytes().all(|b| b.is_ascii_digit())
}

fn scrub_prefixed_span(input: &str, prefix: &str, replacement: &str, uri_mode: bool) -> String {
    let lower = input.to_ascii_lowercase();
    let needle = prefix.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    while let Some(rel) = lower[cursor..].find(&needle) {
        let start = cursor + rel;
        out.push_str(&input[cursor..start]);
        out.push_str(replacement);
        let mut end = start + needle.len();
        let bytes = input.as_bytes();
        while end < bytes.len() {
            let keep = if uri_mode {
                is_uri_char(bytes[end])
            } else {
                is_token_char(bytes[end])
            };
            if !keep {
                break;
            }
            end += 1;
        }
        cursor = end;
    }
    out.push_str(&input[cursor..]);
    out
}

fn scrub_svg_payloads(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    while let Some(rel) = lower[cursor..].find("<svg") {
        let start = cursor + rel;
        out.push_str(&input[cursor..start]);
        out.push_str("[REDACTED_QR_PAYLOAD]");
        if let Some(close_rel) = lower[start..].find("</svg>") {
            cursor = start + close_rel + "</svg>".len();
        } else {
            cursor = input.len();
            break;
        }
    }
    out.push_str(&input[cursor..]);
    out
}

fn scrub_auth_headers(input: &str, scheme: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let needle = format!("{} ", scheme.to_ascii_lowercase());
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    while let Some(rel) = lower[cursor..].find(&needle) {
        let start = cursor + rel;
        let prev_ok = start == 0
            || !input.as_bytes()[start - 1].is_ascii_alphanumeric()
                && input.as_bytes()[start - 1] != b'_';
        if !prev_ok {
            out.push_str(&input[cursor..start + needle.len()]);
            cursor = start + needle.len();
            continue;
        }
        let val_start = start + needle.len();
        let rest = &input[val_start..];
        if rest.starts_with("[REDACTED") {
            out.push_str(&input[cursor..val_start]);
            cursor = val_start;
            continue;
        }
        let mut end = val_start;
        let bytes = input.as_bytes();
        while end < bytes.len() && is_token_char(bytes[end]) {
            end += 1;
        }
        if end > val_start {
            out.push_str(&input[cursor..val_start]);
            out.push_str("[REDACTED]");
            cursor = end;
        } else {
            out.push_str(&input[cursor..val_start]);
            cursor = val_start;
        }
    }
    out.push_str(&input[cursor..]);
    out
}

fn scrub_sensitive_kv_pairs(input: &str) -> String {
    const KEYS: &[&str] = &[
        "totp_secret",
        "setup_key",
        "enrollment_key",
        "manual_entry_key",
        "shared_secret",
        "base32_secret",
        "qr_code",
        "qr_svg",
        "qr_payload",
        "one_time_code",
        "mfa_code",
        "totp_code",
        "verification_code",
        "access_token",
        "refresh_token",
        "session_token",
        "id_token",
        "pkce_verifier",
        "poll_secret",
        "secret",
        "otp",
    ];
    let mut current = input.to_owned();
    for key in KEYS {
        let lower = current.to_ascii_lowercase();
        let mut out = String::with_capacity(current.len());
        let mut cursor = 0;
        while let Some(rel) = lower[cursor..].find(key) {
            let start = cursor + rel;
            let before_ok = start == 0
                || (!current.as_bytes()[start - 1].is_ascii_alphanumeric()
                    && current.as_bytes()[start - 1] != b'_');
            let after_key = start + key.len();
            if !before_ok || after_key >= current.len() {
                out.push_str(&current[cursor..after_key]);
                cursor = after_key;
                continue;
            }
            let bytes = current.as_bytes();
            let mut sep = after_key;
            if sep < bytes.len() && matches!(bytes[sep], b'"' | b'\'') {
                sep += 1;
            }
            while sep < bytes.len() && bytes[sep] == b' ' {
                sep += 1;
            }
            if sep >= bytes.len() || !matches!(bytes[sep], b'=' | b':') {
                out.push_str(&current[cursor..after_key]);
                cursor = after_key;
                continue;
            }
            sep += 1;
            while sep < bytes.len() && bytes[sep] == b' ' {
                sep += 1;
            }
            let quote = if sep < bytes.len() && matches!(bytes[sep], b'"' | b'\'') {
                let q = bytes[sep];
                sep += 1;
                Some(q)
            } else {
                None
            };
            let val_start = sep;
            let mut end = val_start;
            while end < bytes.len() {
                if let Some(q) = quote {
                    if bytes[end] == q {
                        break;
                    }
                } else if !is_uri_char(bytes[end]) {
                    break;
                }
                end += 1;
            }
            if end > val_start && !current[val_start..end].starts_with("[REDACTED") {
                out.push_str(&current[cursor..val_start]);
                out.push_str("[REDACTED]");
                cursor = end;
            } else {
                out.push_str(&current[cursor..val_start]);
                cursor = val_start;
            }
        }
        out.push_str(&current[cursor..]);
        current = out;
    }
    current
}

fn scrub_jwts_and_base32_tokens(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut start = 0;
    let bytes = input.as_bytes();
    while start < bytes.len() {
        if !is_token_char(bytes[start]) {
            let ch = input[start..].chars().next().unwrap_or(' ');
            out.push(ch);
            start += ch.len_utf8();
            continue;
        }
        let mut end = start;
        while end < bytes.len() && is_token_char(bytes[end]) {
            end += 1;
        }
        let token = &input[start..end];
        if looks_like_jwt(token) {
            out.push_str("[REDACTED_JWT]");
        } else if is_base32_totp_secret(token) {
            out.push_str("[REDACTED_SECRET]");
        } else {
            out.push_str(token);
        }
        start = end;
    }
    out
}

/// Redact TOTP setup keys (`otpauth://`, base32 secrets), QR payloads, one-time codes,
/// session tokens, JWTs, and refresh material from arbitrary text before emitting it
/// to terminal transcripts, agent messages, logs, or error strings.
pub fn redact_mfa_text(raw: &str) -> String {
    let s = scrub_prefixed_span(raw, "otpauth://", "[REDACTED_OTPAUTH]", true);
    let s = scrub_prefixed_span(&s, "data:image/", "[REDACTED_QR_PAYLOAD]", true);
    let s = scrub_svg_payloads(&s);
    let s = scrub_prefixed_span(&s, "dpc_at_", "[REDACTED_TOKEN]", false);
    let s = scrub_prefixed_span(&s, "dpc_rt_", "[REDACTED_TOKEN]", false);
    let s = scrub_auth_headers(&s, "Bearer");
    let s = scrub_auth_headers(&s, "DPoP");
    let s = scrub_sensitive_kv_pairs(&s);
    scrub_jwts_and_base32_tokens(&s)
}

/// Recursively omit TOTP setup keys, QR payloads, one-time codes, session tokens,
/// and refresh material from a JSON value, and redact sensitive substrings in all
/// remaining string values.
pub fn omit_sensitive_mfa_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                let lower = k.to_ascii_lowercase();
                if is_sensitive_mfa_key(k) {
                    continue;
                }
                if lower == "code" && v.as_str().is_some_and(is_six_to_eight_digit_otp) {
                    continue;
                }
                if (lower == "uri" || lower.ends_with("_uri"))
                    && v.as_str().is_some_and(|raw| {
                        let l = raw.to_ascii_lowercase();
                        l.starts_with("otpauth://") || l.starts_with("data:image/")
                    })
                {
                    continue;
                }
                if (lower.ends_with("_url") || lower == "url")
                    && let Some(raw_url) = v.as_str()
                {
                    match validate_mfa_handoff_url(raw_url) {
                        Ok(safe_url) => {
                            out.insert(k.clone(), Value::String(safe_url));
                        }
                        Err(_) => {
                            continue;
                        }
                    }
                } else {
                    out.insert(k.clone(), omit_sensitive_mfa_json(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(omit_sensitive_mfa_json).collect()),
        Value::String(text) => Value::String(redact_mfa_text(text)),
        other => other.clone(),
    }
}

/// Audit helper returning `true` when `text` contains any unredacted TOTP setup key,
/// `otpauth://` URI, QR payload, device/JWT token, auth header secret, or sensitive
/// MFA key=value pair.
pub fn contains_sensitive_mfa_or_token_material(text: &str) -> bool {
    redact_mfa_text(text) != text
}

/// Sanitize a [`CloudAuthDiagnostic`] so terminal output, error display, and JSON
/// diagnostics can never leak TOTP setup keys, QR payloads, one-time codes, or tokens.
pub fn sanitize_diagnostic(mut diagnostic: CloudAuthDiagnostic) -> CloudAuthDiagnostic {
    diagnostic.message = redact_mfa_text(&diagnostic.message);
    diagnostic.next_action = redact_mfa_text(&diagnostic.next_action);
    if let Some(url) = diagnostic.authorization_url.as_deref() {
        let lower = url.to_ascii_lowercase();
        let unsafe_url = lower.starts_with("otpauth://")
            || lower.starts_with("data:")
            || url.contains('#')
            || contains_sensitive_mfa_or_token_material(url)
            || has_forbidden_query_key(url);
        if unsafe_url {
            diagnostic.authorization_url = None;
        }
    }
    if let Some(url) = diagnostic.enrollment_url.as_deref() {
        let lower = url.to_ascii_lowercase();
        let unsafe_url = lower.starts_with("otpauth://")
            || lower.starts_with("data:")
            || url.contains('#')
            || contains_sensitive_mfa_or_token_material(url)
            || has_forbidden_query_key(url);
        if unsafe_url {
            diagnostic.enrollment_url = None;
        }
    }
    if let Some(url) = diagnostic.purchase_url.as_deref() {
        let lower = url.to_ascii_lowercase();
        let unsafe_url = lower.starts_with("otpauth://")
            || lower.starts_with("data:")
            || url.contains('#')
            || contains_sensitive_mfa_or_token_material(url)
            || has_forbidden_query_key(url);
        if unsafe_url {
            diagnostic.purchase_url = None;
        }
    }
    diagnostic
}

fn has_forbidden_query_key(url: &str) -> bool {
    let Some((_, query)) = url.split_once('?') else {
        return false;
    };
    query.split('&').any(|pair| {
        let key = pair.split_once('=').map_or(pair, |(k, _)| k);
        FORBIDDEN_HANDOFF_QUERY_KEYS.contains(&key.to_ascii_lowercase().as_str())
    })
}

/// Zeroizing 6-digit TOTP verification code wrapper.
///
/// Never formats or displays its digits; always renders `[REDACTED]`.
#[derive(Clone, PartialEq, Eq)]
pub struct MfaCode {
    raw: String,
}

impl MfaCode {
    /// Validate and wrap a 6-digit ASCII numeric TOTP code.
    pub fn parse(input: &str) -> Result<Self, DecapodError> {
        let trimmed = input.trim();
        if trimmed.len() != 6 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
            return Err(DecapodError::ValidationError(
                "Authenticator verification code must be exactly 6 digits.".into(),
            ));
        }
        Ok(Self {
            raw: trimmed.to_owned(),
        })
    }

    /// Expose the raw 6-digit code strictly at the network verification sink.
    pub fn expose(&self) -> &str {
        &self.raw
    }
}

impl fmt::Debug for MfaCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MfaCode([REDACTED])")
    }
}

impl fmt::Display for MfaCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl Drop for MfaCode {
    fn drop(&mut self) {
        // SAFETY: zeroizing raw UTF-8 byte buffer before freeing.
        unsafe {
            crate::core::cloud_dpop::zeroize_bytes(self.raw.as_bytes_mut());
        }
    }
}

/// Result of a single interactive masked terminal code entry turn.
#[derive(Debug, PartialEq, Eq)]
pub enum MaskedCodeInput {
    /// Six digits entered with masked `*` feedback.
    Code(MfaCode),
    /// User explicitly requested a fresh MFA challenge (`r` / `R`).
    RetryChallenge,
    /// User cancelled via Esc, Ctrl-C, Ctrl-D, or EOF.
    Cancelled,
}

/// Read a 6-digit MFA code from raw byte input while writing visible masked `*`
/// feedback to `writer` and never echoing digits.
///
/// - Digits `'0'..='9'` append to the private buffer (up to 6 digits) and write `*`.
/// - Backspace (`8` / `127`) removes the last digit and erases one `*` (`\x08 \x08`).
/// - `'r'` / `'R'` when the buffer is empty requests an explicit fresh challenge.
/// - Enter submits only when 6 digits are entered; fewer digits keep the prompt open.
/// - Esc (`27`), Ctrl-C (`3`), Ctrl-D (`4`), or EOF cancels cleanly and zeroizes the buffer.
pub fn read_masked_totp_code<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    prompt: &str,
) -> io::Result<MaskedCodeInput> {
    write!(writer, "{prompt}")?;
    writer.flush()?;

    let mut digits = Vec::<u8>::with_capacity(6);
    let mut byte = [0u8; 1];

    loop {
        let n = reader.read(&mut byte)?;
        if n == 0 {
            crate::core::cloud_dpop::zeroize_bytes(&mut digits);
            return Ok(MaskedCodeInput::Cancelled);
        }
        match byte[0] {
            3 | 4 | 27 => {
                crate::core::cloud_dpop::zeroize_bytes(&mut digits);
                write!(writer, "\r\n")?;
                writer.flush()?;
                return Ok(MaskedCodeInput::Cancelled);
            }
            b'0'..=b'9' => {
                if digits.len() < 6 {
                    digits.push(byte[0]);
                    writer.write_all(b"*")?;
                    writer.flush()?;
                }
            }
            8 | 127 => {
                if let Some(last) = digits.last_mut() {
                    *last = 0;
                    digits.pop();
                    writer.write_all(b"\x08 \x08")?;
                    writer.flush()?;
                }
            }
            b'r' | b'R' if digits.is_empty() => {
                write!(writer, "\r\n")?;
                writer.flush()?;
                return Ok(MaskedCodeInput::RetryChallenge);
            }
            b'\r' | b'\n' => {
                if digits.len() == 6 {
                    write!(writer, "\r\n")?;
                    writer.flush()?;
                    let raw = String::from_utf8(std::mem::take(&mut digits)).map_err(|_| {
                        io::Error::new(io::ErrorKind::InvalidData, "invalid digits")
                    })?;
                    return Ok(MaskedCodeInput::Code(MfaCode { raw }));
                }
                write!(
                    writer,
                    "\r\nEnter all 6 digits from your authenticator app (or press 'r' for a fresh challenge, Esc to cancel).\r\n{prompt}"
                )?;
                for _ in 0..digits.len() {
                    writer.write_all(b"*")?;
                }
                writer.flush()?;
            }
            _ => {}
        }
    }
}

#[cfg(unix)]
struct RawTtyGuard {
    fd: std::os::fd::RawFd,
    saved: libc::termios,
}

#[cfg(unix)]
impl Drop for RawTtyGuard {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.saved);
        }
    }
}

/// Read a masked 6-digit MFA code directly from the controlling Unix TTY with OS
/// echo disabled so digits never appear in terminal transcripts.
#[cfg(unix)]
pub fn read_masked_totp_code_tty(prompt: &str) -> io::Result<MaskedCodeInput> {
    use std::io::IsTerminal;
    use std::os::fd::{AsFd, AsRawFd};

    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Ok(MaskedCodeInput::Cancelled);
    }
    let mut tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .or_else(|_| {
            io::stdin()
                .as_fd()
                .try_clone_to_owned()
                .map(std::fs::File::from)
        })?;
    let fd = tty.as_raw_fd();
    let mut saved: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(fd, &mut saved) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut raw = saved;
    unsafe {
        libc::cfmakeraw(&mut raw);
    }
    raw.c_cc[libc::VMIN] = 1;
    raw.c_cc[libc::VTIME] = 0;
    if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &raw) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let _guard = RawTtyGuard { fd, saved };
    let mut writer = tty.try_clone()?;
    read_masked_totp_code(&mut tty, &mut writer, prompt)
}

/// Authoritative server-observed MFA state for the current human session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MfaAccountState {
    /// The session already satisfies AAL2 step-up.
    AlreadyAal2,
    /// The account has no verified authenticator factor yet; setup stays strictly
    /// in the first-party browser UI (`handoff_url`).
    NoVerifiedFactor { handoff_url: String },
    /// The account has a verified factor eligible for interactive challenge/verify.
    VerifiedFactor {
        factor_id: String,
        factor_type: String,
    },
}

/// Server-issued one-time MFA verification challenge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MfaChallenge {
    pub challenge_id: String,
    pub factor_id: String,
    pub expires_at: Option<i64>,
}

/// Outcome of a verification attempt against a specific MFA challenge.
#[derive(Debug)]
pub enum MfaVerifyError {
    /// Code was rejected (wrong 6-digit code); prompt stays open.
    Rejected { code: String, message: String },
    /// Challenge or OTP window expired; prompt stays open and requires explicit
    /// retry to allocate a fresh challenge before verifying again.
    Expired { code: String, message: String },
    /// Transport timeout/drop or uncertain response after dispatch; caller MUST
    /// reconcile live state before any replay.
    Ambiguous { attempt_id: String, reason: String },
    /// Unrecoverable authentication/session failure.
    Fatal(DecapodError),
}

/// Result of reconciling an ambiguous MFA verification attempt via authoritative readback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MfaReconcileState {
    /// Live readback proved verification already succeeded; do NOT replay.
    Verified { session: Option<Session> },
    /// Live readback confirmed MFA is still required; safe to allocate a fresh
    /// challenge on explicit user retry.
    StillRequired,
    /// Authoritative readback could not confirm outcome; fail closed with
    /// `OutcomeUnknown` and never replay blindly.
    Unknown,
}

/// Terminal outcome of [`run_interactive_mfa_step_up`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MfaStepUpOutcome {
    /// AAL2 verification confirmed (either directly or by reconciling an ambiguous response).
    Verified {
        session: Option<Session>,
        reconciled: bool,
    },
    /// First-time account without a verified factor; browser handoff URL was emitted
    /// without exposing setup keys or QR payloads.
    BrowserHandoffRequired { handoff_url: String },
    /// User cancelled before completing verification.
    Cancelled,
}

/// Transport boundary for interactive Cloud MFA step-up verification.
pub trait MfaStepUpTransport {
    fn inspect_mfa_state(&mut self) -> Result<MfaAccountState, DecapodError>;
    fn create_challenge(&mut self, factor_id: &str) -> Result<MfaChallenge, DecapodError>;
    fn verify_challenge(
        &mut self,
        factor_id: &str,
        challenge_id: &str,
        code: &MfaCode,
    ) -> Result<Option<Session>, MfaVerifyError>;
    fn reconcile_verification(
        &mut self,
        factor_id: &str,
        challenge_id: &str,
        attempt_id: &str,
    ) -> Result<MfaReconcileState, DecapodError>;
}

/// Execute the interactive Cloud MFA step-up state machine.
///
/// Enforces:
/// 1. Accounts without a verified factor receive ONLY a validated first-party browser
///    handoff URL (never TOTP setup keys or QR payloads).
/// 2. Existing-factor verification reads a 6-digit code with masked `*` feedback.
/// 3. Rejected or expired codes keep the prompt open; expired or unapplied ambiguous
///    challenges require an explicit retry (`r`) to create a fresh server challenge.
/// 4. Ambiguous verification responses always reconcile via live readback before any
///    replay, returning immediately if verification already took effect and failing
///    closed with `OutcomeUnknown` (`readback_required=true`) if readback is unavailable.
pub fn run_interactive_mfa_step_up<T: MfaStepUpTransport, R: Read, W: Write>(
    transport: &mut T,
    reader: &mut R,
    writer: &mut W,
    max_attempts: usize,
) -> Result<MfaStepUpOutcome, DecapodError> {
    let max_attempts = max_attempts.clamp(1, 20);
    match transport.inspect_mfa_state()? {
        MfaAccountState::AlreadyAal2 => Ok(MfaStepUpOutcome::Verified {
            session: None,
            reconciled: false,
        }),
        MfaAccountState::NoVerifiedFactor { handoff_url } => {
            let safe_url = validate_mfa_handoff_url(&handoff_url)?;
            writeln!(
                writer,
                "Complete authenticator setup in the first-party browser UI:\r\n  {safe_url}\r\nSetup keys and QR codes stay in your browser and are never printed in this terminal."
            )?;
            writer.flush()?;
            Ok(MfaStepUpOutcome::BrowserHandoffRequired {
                handoff_url: safe_url,
            })
        }
        MfaAccountState::VerifiedFactor { factor_id, .. } => {
            let mut challenge = transport.create_challenge(&factor_id)?;
            let mut challenge_requires_refresh = false;
            let mut attempts = 0usize;

            while attempts < max_attempts {
                let prompt = if challenge_requires_refresh {
                    "Press 'r' to create a fresh challenge (Esc to cancel): "
                } else {
                    "Enter 6-digit authenticator code (or 'r' for fresh challenge, Esc to cancel): "
                };
                match read_masked_totp_code(reader, writer, prompt)? {
                    MaskedCodeInput::Cancelled => return Ok(MfaStepUpOutcome::Cancelled),
                    MaskedCodeInput::RetryChallenge => {
                        challenge = transport.create_challenge(&factor_id)?;
                        challenge_requires_refresh = false;
                        writeln!(
                            writer,
                            "Created a fresh verification challenge. Enter the current 6-digit code."
                        )?;
                        writer.flush()?;
                    }
                    MaskedCodeInput::Code(code) => {
                        if challenge_requires_refresh {
                            writeln!(
                                writer,
                                "The previous challenge expired or could not be reused. Press 'r' to create a fresh challenge first."
                            )?;
                            writer.flush()?;
                            continue;
                        }
                        attempts += 1;
                        match transport.verify_challenge(&factor_id, &challenge.challenge_id, &code)
                        {
                            Ok(session) => {
                                writeln!(writer, "Authenticator verification confirmed.")?;
                                writer.flush()?;
                                return Ok(MfaStepUpOutcome::Verified {
                                    session,
                                    reconciled: false,
                                });
                            }
                            Err(MfaVerifyError::Rejected { message, .. }) => {
                                let safe_msg = redact_mfa_text(&message);
                                writeln!(
                                    writer,
                                    "Code rejected ({safe_msg}). Prompt remains open — enter a new 6-digit code or press 'r' for a fresh challenge."
                                )?;
                                writer.flush()?;
                            }
                            Err(MfaVerifyError::Expired { message, .. }) => {
                                let safe_msg = redact_mfa_text(&message);
                                challenge_requires_refresh = true;
                                writeln!(
                                    writer,
                                    "Challenge or code expired ({safe_msg}). Prompt remains open — press 'r' to create a fresh challenge."
                                )?;
                                writer.flush()?;
                            }
                            Err(MfaVerifyError::Ambiguous { attempt_id, reason }) => {
                                let safe_reason = redact_mfa_text(&reason);
                                writeln!(
                                    writer,
                                    "Verification outcome uncertain ({safe_reason}); reconciling live state before retrying..."
                                )?;
                                writer.flush()?;
                                match transport.reconcile_verification(
                                    &factor_id,
                                    &challenge.challenge_id,
                                    &attempt_id,
                                )? {
                                    MfaReconcileState::Verified { session } => {
                                        writeln!(
                                            writer,
                                            "Reconciliation confirmed authenticator verification already succeeded; no duplicate code was replayed."
                                        )?;
                                        writer.flush()?;
                                        return Ok(MfaStepUpOutcome::Verified {
                                            session,
                                            reconciled: true,
                                        });
                                    }
                                    MfaReconcileState::StillRequired => {
                                        challenge_requires_refresh = true;
                                        writeln!(
                                            writer,
                                            "Reconciliation confirmed MFA is still required. Prompt remains open — press 'r' to create a fresh challenge."
                                        )?;
                                        writer.flush()?;
                                    }
                                    MfaReconcileState::Unknown => {
                                        return Err(DecapodError::CloudAuth(
                                            CloudAuthDiagnostic::new(
                                                CloudAuthStatus::OutcomeUnknown,
                                                "MFA verification outcome could not be confirmed after dispatch; Decapod did not blindly replay the code.",
                                                "Check account MFA status or rerun `decapod cloud login --format json` after connectivity recovers.",
                                            )
                                            .with_error_code(CloudAuthErrorCode::OutcomeUnknown)
                                            .with_failure_class(
                                                CloudFailureClass::UnknownMutationOutcome,
                                            )
                                            .with_readback_required(true)
                                            .with_request_id(attempt_id),
                                        ));
                                    }
                                }
                            }
                            Err(MfaVerifyError::Fatal(err)) => return Err(err),
                        }
                    }
                }
            }

            Err(DecapodError::CloudAuth(
                CloudAuthDiagnostic::new(
                    CloudAuthStatus::MfaRequired,
                    "Authenticator verification reached the attempt limit without confirming AAL2.",
                    "Complete verification in the browser handoff or rerun `decapod cloud login` to start a fresh challenge.",
                )
                .with_error_code(CloudAuthErrorCode::MfaStepUpRequired)
                .with_authorization_url(mfa_handoff_url(None)),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::VecDeque;
    use std::io::Cursor;

    const SYNTHETIC_OTPAUTH: &str =
        "otpauth://totp/Decapod:alice@example.com?secret=JBSWY3DPEHPK3PXP&issuer=Decapod";
    const SYNTHETIC_BASE32: &str = "JBSWY3DPEHPK3PXP";
    const SYNTHETIC_QR_DATA: &str = "data:image/svg+xml;base64,PHN2Zz48cmVjdC8+PC9zdmc+";
    const SYNTHETIC_QR_SVG: &str =
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><path d=\"M0 0\"/></svg>";
    const SYNTHETIC_JWT: &str =
        "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJ1MSIsImFhbCI6ImFhbDEifQ.c2lnbmF0dXJlMTIz";
    const SYNTHETIC_DPOP_AT: &str = "dpc_at_secret_device_access_token_999";
    const SYNTHETIC_DPOP_RT: &str = "dpc_rt_secret_device_refresh_token_888";

    #[test]
    fn redacts_and_omits_all_totp_qr_otp_token_and_refresh_material() {
        let leaky_text = format!(
            "enroll failed: {SYNTHETIC_OTPAUTH} setup_key={SYNTHETIC_BASE32} qr={SYNTHETIC_QR_DATA} {SYNTHETIC_QR_SVG} otp=654321 Bearer {SYNTHETIC_JWT} DPoP {SYNTHETIC_DPOP_AT} refresh_token={SYNTHETIC_DPOP_RT}"
        );
        let scrubbed = redact_mfa_text(&leaky_text);
        for forbidden in [
            "otpauth://",
            SYNTHETIC_BASE32,
            "data:image/svg+xml",
            "<svg",
            "654321",
            SYNTHETIC_JWT,
            SYNTHETIC_DPOP_AT,
            SYNTHETIC_DPOP_RT,
        ] {
            assert!(
                !scrubbed.contains(forbidden),
                "leaked `{forbidden}` in scrubbed text: {scrubbed}"
            );
        }
        assert!(!contains_sensitive_mfa_or_token_material(&scrubbed));

        let leaky_json = json!({
            "status": "mfa_required",
            "error_code": "mfa_step_up_required",
            "authorization_url": "https://decapodlabs.ai/signup/?step=mfa&repo=DecapodLabs%2Fdecapod",
            "totp": {
                "uri": SYNTHETIC_OTPAUTH,
                "secret": SYNTHETIC_BASE32,
                "qr_code": SYNTHETIC_QR_SVG
            },
            "setup_key": SYNTHETIC_BASE32,
            "qr_payload": SYNTHETIC_QR_DATA,
            "one_time_code": "654321",
            "code": "654321",
            "access_token": SYNTHETIC_JWT,
            "refresh_token": SYNTHETIC_DPOP_RT,
            "nested_message": format!("token {SYNTHETIC_DPOP_AT} and {SYNTHETIC_OTPAUTH}")
        });
        let safe = omit_sensitive_mfa_json(&leaky_json);
        let rendered = serde_json::to_string(&safe).unwrap();
        assert_eq!(safe["status"], "mfa_required");
        assert_eq!(
            safe["authorization_url"],
            "https://decapodlabs.ai/signup/?step=mfa&repo=DecapodLabs%2Fdecapod"
        );
        assert!(safe.get("totp").is_none());
        assert!(safe.get("setup_key").is_none());
        assert!(safe.get("qr_payload").is_none());
        assert!(safe.get("one_time_code").is_none());
        assert!(safe.get("code").is_none());
        assert!(safe.get("access_token").is_none());
        assert!(safe.get("refresh_token").is_none());
        for forbidden in [
            "otpauth://",
            SYNTHETIC_BASE32,
            "data:image/svg+xml",
            "<svg",
            "654321",
            SYNTHETIC_JWT,
            SYNTHETIC_DPOP_AT,
            SYNTHETIC_DPOP_RT,
        ] {
            assert!(
                !rendered.contains(forbidden),
                "leaked `{forbidden}` in sanitized JSON: {rendered}"
            );
        }
    }

    #[test]
    fn sanitize_diagnostic_strips_secret_urls_and_messages() {
        let diag = CloudAuthDiagnostic::new(
            CloudAuthStatus::MfaRequired,
            format!("Step-up needed: {SYNTHETIC_OTPAUTH} Bearer {SYNTHETIC_JWT}"),
            format!("Do not echo setup_key={SYNTHETIC_BASE32}"),
        )
        .with_authorization_url(SYNTHETIC_OTPAUTH)
        .with_enrollment_url(format!(
            "https://decapodlabs.ai/signup/?step=mfa&secret={SYNTHETIC_BASE32}"
        ));
        let clean = sanitize_diagnostic(diag);
        assert!(clean.authorization_url.is_none());
        assert!(clean.enrollment_url.is_none());
        let json = serde_json::to_string(&clean).unwrap();
        assert!(!json.contains("otpauth://"));
        assert!(!json.contains(SYNTHETIC_BASE32));
        assert!(!json.contains(SYNTHETIC_JWT));
    }

    #[test]
    fn mfa_handoff_url_validation_accepts_first_party_and_rejects_leaks() {
        let url = mfa_handoff_url(Some("DecapodLabs/decapod"));
        assert_eq!(
            url,
            "https://decapodlabs.ai/darkmatter/?step=mfa&repo=DecapodLabs%2Fdecapod"
        );
        assert_eq!(validate_mfa_handoff_url(&url).unwrap(), url);
        // Preserve released-client compatibility for legacy signup handoff links.
        let legacy_url = "https://decapodlabs.ai/signup/?step=mfa&repo=DecapodLabs%2Fdecapod";
        assert_eq!(validate_mfa_handoff_url(legacy_url).unwrap(), legacy_url);
        assert!(validate_mfa_handoff_url(SYNTHETIC_OTPAUTH).is_err());
        assert!(validate_mfa_handoff_url(SYNTHETIC_QR_DATA).is_err());
        assert!(
            validate_mfa_handoff_url("https://decapodlabs.ai/darkmatter/#access_token=abc")
                .is_err()
        );
        assert!(validate_mfa_handoff_url("https://user:pass@decapodlabs.ai/darkmatter/").is_err());
        assert!(
            validate_mfa_handoff_url(&format!(
                "https://decapodlabs.ai/darkmatter/?step=mfa&secret={SYNTHETIC_BASE32}"
            ))
            .is_err()
        );
        assert!(
            validate_mfa_handoff_url("https://decapodlabs.ai/darkmatter/?step=mfa&otp=123456")
                .is_err()
        );
    }

    #[test]
    fn mfa_code_masks_debug_and_display() {
        let code = MfaCode::parse("482910").unwrap();
        assert_eq!(code.expose(), "482910");
        assert!(!format!("{code:?}").contains("482910"));
        assert!(!format!("{code}").contains("482910"));
        assert!(MfaCode::parse("12345").is_err());
        assert!(MfaCode::parse("12345a").is_err());
    }

    struct MockMfaTransport {
        state: MfaAccountState,
        challenge_seq: usize,
        created_challenges: Vec<String>,
        verify_calls: Vec<(String, String)>,
        verify_replies: VecDeque<Result<Option<Session>, MfaVerifyError>>,
        reconcile_calls: Vec<(String, String)>,
        reconcile_replies: VecDeque<MfaReconcileState>,
    }

    impl MockMfaTransport {
        fn new(state: MfaAccountState) -> Self {
            Self {
                state,
                challenge_seq: 0,
                created_challenges: Vec::new(),
                verify_calls: Vec::new(),
                verify_replies: VecDeque::new(),
                reconcile_calls: Vec::new(),
                reconcile_replies: VecDeque::new(),
            }
        }
    }

    impl MfaStepUpTransport for MockMfaTransport {
        fn inspect_mfa_state(&mut self) -> Result<MfaAccountState, DecapodError> {
            Ok(self.state.clone())
        }

        fn create_challenge(&mut self, factor_id: &str) -> Result<MfaChallenge, DecapodError> {
            self.challenge_seq += 1;
            let challenge_id = format!("chal-{}", self.challenge_seq);
            self.created_challenges.push(challenge_id.clone());
            Ok(MfaChallenge {
                challenge_id,
                factor_id: factor_id.to_owned(),
                expires_at: Some(9_999_999_999),
            })
        }

        fn verify_challenge(
            &mut self,
            _factor_id: &str,
            challenge_id: &str,
            code: &MfaCode,
        ) -> Result<Option<Session>, MfaVerifyError> {
            self.verify_calls
                .push((challenge_id.to_owned(), code.expose().to_owned()));
            self.verify_replies.pop_front().unwrap_or(Ok(None))
        }

        fn reconcile_verification(
            &mut self,
            _factor_id: &str,
            challenge_id: &str,
            attempt_id: &str,
        ) -> Result<MfaReconcileState, DecapodError> {
            self.reconcile_calls
                .push((challenge_id.to_owned(), attempt_id.to_owned()));
            Ok(self
                .reconcile_replies
                .pop_front()
                .unwrap_or(MfaReconcileState::StillRequired))
        }
    }

    #[test]
    fn first_time_enrollment_emits_only_clean_browser_handoff_without_secrets() {
        let handoff = mfa_handoff_url(Some("DecapodLabs/decapod"));
        let mut transport = MockMfaTransport::new(MfaAccountState::NoVerifiedFactor {
            handoff_url: handoff.clone(),
        });
        let mut input = Cursor::new(Vec::<u8>::new());
        let mut output = Vec::<u8>::new();

        let outcome = run_interactive_mfa_step_up(&mut transport, &mut input, &mut output, 5)
            .expect("browser handoff succeeds");
        assert_eq!(
            outcome,
            MfaStepUpOutcome::BrowserHandoffRequired {
                handoff_url: handoff.clone()
            }
        );
        assert!(transport.created_challenges.is_empty());
        assert!(transport.verify_calls.is_empty());
        let transcript = String::from_utf8(output).unwrap();
        assert!(transcript.contains(&handoff));
        assert!(!contains_sensitive_mfa_or_token_material(&transcript));
        assert!(!transcript.contains("otpauth://"));
    }

    #[test]
    fn existing_factor_verification_masks_digits_and_handles_backspace() {
        let mut transport = MockMfaTransport::new(MfaAccountState::VerifiedFactor {
            factor_id: "factor-totp-1".into(),
            factor_type: "totp".into(),
        });
        let upgraded = Session {
            access_token: SYNTHETIC_JWT.into(),
            refresh_token: Some(SYNTHETIC_DPOP_RT.into()),
            expires_at: 9_999_999_999,
        };
        transport
            .verify_replies
            .push_back(Ok(Some(upgraded.clone())));

        let mut input = Cursor::new(b"4829\x7f510\n".to_vec());
        let mut output = Vec::<u8>::new();

        let outcome = run_interactive_mfa_step_up(&mut transport, &mut input, &mut output, 5)
            .expect("verified");
        assert_eq!(
            outcome,
            MfaStepUpOutcome::Verified {
                session: Some(upgraded),
                reconciled: false,
            }
        );
        assert_eq!(transport.created_challenges, vec!["chal-1"]);
        assert_eq!(
            transport.verify_calls,
            vec![("chal-1".to_owned(), "482510".to_owned())]
        );

        let transcript = String::from_utf8(output).unwrap();
        assert!(transcript.contains("****\x08 \x08***"));
        assert!(!transcript.contains("482510"));
        assert!(!transcript.contains("4829"));
        assert!(!transcript.contains(SYNTHETIC_JWT));
        assert!(!transcript.contains(SYNTHETIC_DPOP_RT));
    }

    #[test]
    fn rejected_and_expired_codes_keep_prompt_open_and_explicit_retry_creates_fresh_challenge() {
        let mut transport = MockMfaTransport::new(MfaAccountState::VerifiedFactor {
            factor_id: "factor-totp-2".into(),
            factor_type: "totp".into(),
        });
        transport
            .verify_replies
            .push_back(Err(MfaVerifyError::Rejected {
                code: "invalid_otp".into(),
                message: format!("invalid code otp=111111 secret={SYNTHETIC_BASE32}"),
            }));
        transport
            .verify_replies
            .push_back(Err(MfaVerifyError::Expired {
                code: "challenge_expired".into(),
                message: "challenge expired".into(),
            }));
        transport.verify_replies.push_back(Ok(None));

        let mut input = Cursor::new(b"111111\n222222\n999999\nr333333\n".to_vec());
        let mut output = Vec::<u8>::new();

        let outcome = run_interactive_mfa_step_up(&mut transport, &mut input, &mut output, 6)
            .expect("succeeds after explicit retry");
        assert_eq!(
            outcome,
            MfaStepUpOutcome::Verified {
                session: None,
                reconciled: false,
            }
        );
        assert_eq!(transport.created_challenges, vec!["chal-1", "chal-2"]);
        assert_eq!(
            transport.verify_calls,
            vec![
                ("chal-1".to_owned(), "111111".to_owned()),
                ("chal-1".to_owned(), "222222".to_owned()),
                ("chal-2".to_owned(), "333333".to_owned()),
            ]
        );

        let transcript = String::from_utf8(output).unwrap();
        for forbidden in ["111111", "222222", "999999", "333333", SYNTHETIC_BASE32] {
            assert!(
                !transcript.contains(forbidden),
                "leaked `{forbidden}` in transcript: {transcript}"
            );
        }
    }

    #[test]
    fn ambiguous_verification_reconciles_before_replay_when_already_verified() {
        let mut transport = MockMfaTransport::new(MfaAccountState::VerifiedFactor {
            factor_id: "factor-totp-3".into(),
            factor_type: "totp".into(),
        });
        transport
            .verify_replies
            .push_back(Err(MfaVerifyError::Ambiguous {
                attempt_id: "req-ambig-1".into(),
                reason: format!("timed out waiting for response Bearer {SYNTHETIC_JWT}"),
            }));
        transport
            .reconcile_replies
            .push_back(MfaReconcileState::Verified { session: None });

        let mut input = Cursor::new(b"444444\n".to_vec());
        let mut output = Vec::<u8>::new();

        let outcome = run_interactive_mfa_step_up(&mut transport, &mut input, &mut output, 5)
            .expect("reconciles to verified without replay");
        assert_eq!(
            outcome,
            MfaStepUpOutcome::Verified {
                session: None,
                reconciled: true,
            }
        );
        assert_eq!(transport.verify_calls.len(), 1, "must never blindly replay");
        assert_eq!(
            transport.reconcile_calls,
            vec![("chal-1".to_owned(), "req-ambig-1".to_owned())]
        );
        let transcript = String::from_utf8(output).unwrap();
        assert!(!transcript.contains("444444"));
        assert!(!transcript.contains(SYNTHETIC_JWT));
    }

    #[test]
    fn ambiguous_verification_reconciles_still_required_and_unknown_without_blind_replay() {
        let mut transport = MockMfaTransport::new(MfaAccountState::VerifiedFactor {
            factor_id: "factor-totp-4".into(),
            factor_type: "totp".into(),
        });
        transport
            .verify_replies
            .push_back(Err(MfaVerifyError::Ambiguous {
                attempt_id: "req-ambig-2".into(),
                reason: "connection reset".into(),
            }));
        transport
            .reconcile_replies
            .push_back(MfaReconcileState::StillRequired);
        transport.verify_replies.push_back(Ok(None));

        let mut input = Cursor::new(b"555555\nr666666\n".to_vec());
        let mut output = Vec::<u8>::new();

        let outcome = run_interactive_mfa_step_up(&mut transport, &mut input, &mut output, 5)
            .expect("recovers with fresh challenge after reconciliation");
        assert_eq!(
            outcome,
            MfaStepUpOutcome::Verified {
                session: None,
                reconciled: false,
            }
        );
        assert_eq!(transport.created_challenges, vec!["chal-1", "chal-2"]);
        assert_eq!(
            transport.verify_calls,
            vec![
                ("chal-1".to_owned(), "555555".to_owned()),
                ("chal-2".to_owned(), "666666".to_owned()),
            ]
        );
        let transcript = String::from_utf8(output).unwrap();
        assert!(!transcript.contains("555555"));
        assert!(!transcript.contains("666666"));

        let mut unknown_transport = MockMfaTransport::new(MfaAccountState::VerifiedFactor {
            factor_id: "factor-totp-5".into(),
            factor_type: "totp".into(),
        });
        unknown_transport
            .verify_replies
            .push_back(Err(MfaVerifyError::Ambiguous {
                attempt_id: "req-ambig-3".into(),
                reason: "gateway 504".into(),
            }));
        unknown_transport
            .reconcile_replies
            .push_back(MfaReconcileState::Unknown);

        let mut input2 = Cursor::new(b"777777\n".to_vec());
        let mut output2 = Vec::<u8>::new();
        let err = run_interactive_mfa_step_up(&mut unknown_transport, &mut input2, &mut output2, 5)
            .expect_err("must fail closed on unknown reconciliation");
        assert_eq!(unknown_transport.verify_calls.len(), 1);
        match err {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(diag.status, CloudAuthStatus::OutcomeUnknown);
                assert_eq!(diag.error_code_str(), Some("outcome_unknown"));
                assert_eq!(diag.readback_required, Some(true));
                assert_eq!(diag.request_id(), Some("req-ambig-3"));
            }
            other => panic!("expected CloudAuth OutcomeUnknown, got {other:?}"),
        }
    }
}
