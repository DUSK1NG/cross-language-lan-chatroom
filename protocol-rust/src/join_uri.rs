use std::{collections::BTreeMap, fmt, net::Ipv6Addr, str::FromStr};

/// Longest name a join URI may carry, in bytes after decoding.
pub const JOIN_URI_NAME_MAX_BYTES: usize = 64;
const SCHEME: &str = "lanchat://join?";
const VERSION: &str = "1";
const HOST_MAX_BYTES: usize = 253;

/// The invitation a room owner shows as a QR code: where to connect, the current join code and
/// the four digit certificate check code. It carries no password or key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinUri {
    /// IPv4 address, bracketed IPv6 address or host name.
    pub host: String,
    pub port: u16,
    /// Four uppercase ASCII letters or digits.
    pub code: String,
    /// Four decimal digits shown to the guest on first connection.
    pub fingerprint: String,
    /// Display name for the preview only; never used for a security decision.
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoinUriError {
    NotAJoinUri,
    UnsupportedVersion,
    Missing(&'static str),
    Invalid(&'static str),
    Duplicate(String),
    Encoding,
}

impl fmt::Display for JoinUriError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAJoinUri => formatter.write_str("not a lanchat://join link"),
            Self::UnsupportedVersion => formatter.write_str("unsupported join link version"),
            Self::Missing(field) => write!(formatter, "join link is missing {field}"),
            Self::Invalid(field) => write!(formatter, "join link has an invalid {field}"),
            Self::Duplicate(field) => write!(formatter, "join link repeats {field}"),
            Self::Encoding => formatter.write_str("join link has invalid percent-encoding"),
        }
    }
}

impl std::error::Error for JoinUriError {}

impl fmt::Display for JoinUri {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{SCHEME}v={VERSION}&host={}&port={}&code={}&fp={}",
            encode(&self.host),
            self.port,
            encode(&self.code),
            encode(&self.fingerprint),
        )?;
        if let Some(name) = &self.name {
            write!(formatter, "&name={}", encode(name))?;
        }
        Ok(())
    }
}

impl FromStr for JoinUri {
    type Err = JoinUriError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let query = text.strip_prefix(SCHEME).ok_or(JoinUriError::NotAJoinUri)?;
        let mut fields = BTreeMap::new();
        for pair in query.split('&').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let key = decode(key)?;
            if fields.insert(key.clone(), decode(value)?).is_some() {
                return Err(JoinUriError::Duplicate(key));
            }
        }
        let mut field = |name: &'static str| fields.remove(name).ok_or(JoinUriError::Missing(name));
        if field("v")? != VERSION {
            return Err(JoinUriError::UnsupportedVersion);
        }
        let host = valid_host(&field("host")?)?;
        let port = field("port")?;
        let port = (!port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| port.parse::<u16>().ok())
            .flatten()
            .filter(|port| *port != 0)
            .ok_or(JoinUriError::Invalid("port"))?;
        let code = field("code")?;
        if code.len() != 4 || !code.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return Err(JoinUriError::Invalid("code"));
        }
        let fingerprint = field("fp")?;
        if fingerprint.len() != 4 || !fingerprint.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(JoinUriError::Invalid("fp"));
        }
        let name = fields.remove("name").filter(|name| !name.is_empty());
        if let Some(name) = &name
            && (name.len() > JOIN_URI_NAME_MAX_BYTES || name.chars().any(char::is_control))
        {
            return Err(JoinUriError::Invalid("name"));
        }
        Ok(Self {
            host,
            port,
            code: code.to_ascii_uppercase(),
            fingerprint,
            name,
        })
    }
}

fn valid_host(host: &str) -> Result<String, JoinUriError> {
    let invalid = JoinUriError::Invalid("host");
    if let Some(inner) = host.strip_prefix('[') {
        let inner = inner.strip_suffix(']').ok_or(invalid.clone())?;
        let address = inner.parse::<Ipv6Addr>().map_err(|_| invalid)?;
        return Ok(format!("[{address}]"));
    }
    let label = |label: &str| {
        (1..=63).contains(&label.len())
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    };
    if host.len() > HOST_MAX_BYTES || !host.split('.').all(label) {
        return Err(invalid);
    }
    Ok(host.to_owned())
}

fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn decode(value: &str) -> Result<String, JoinUriError> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = bytes
                .get(index + 1..index + 3)
                .and_then(|pair| std::str::from_utf8(pair).ok())
                .filter(|pair| pair.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .ok_or(JoinUriError::Encoding)?;
            out.push(u8::from_str_radix(hex, 16).map_err(|_| JoinUriError::Encoding)?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).map_err(|_| JoinUriError::Encoding)
}
