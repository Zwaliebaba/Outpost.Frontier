//! A server's address as the player types it or the command line gives it:
//! a host name, an IPv4 or an IPv6 address, with or without a port.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

/// The port of an address without one: the server's default (D912).
pub const DEFAULT_PORT: u16 = 14041;

/// The longest host name.
const HOST_LIMIT: usize = 253;
/// The longest label of a host name.
const LABEL_LIMIT: usize = 63;

/// The host of an address.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Host {
    /// A name to look up, in lower case.
    Name(String),
    Ip(IpAddr),
}

/// A server's address.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ServerAddress {
    pub host: Host,
    pub port: u16,
}

/// Why a text is not an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressError {
    Empty,
    /// Not a host name, an IPv4 or an IPv6 address, or an address no
    /// server can have (unspecified, multicast, broadcast).
    Host,
    /// Not a number from 1 to 65535.
    Port,
}

impl fmt::Display for AddressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "no address",
            Self::Host => "not a host name or an IP address",
            Self::Port => "not a port from 1 to 65535",
        })
    }
}

impl std::error::Error for AddressError {}

/// Digits only: `u16::from_str` takes a sign.
fn port(text: &str) -> Result<u16, AddressError> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AddressError::Port);
    }
    match text.parse() {
        Ok(0) | Err(_) => Err(AddressError::Port),
        Ok(port) => Ok(port),
    }
}

fn ip(address: IpAddr) -> Result<Host, AddressError> {
    let broadcast = address == IpAddr::V4(Ipv4Addr::BROADCAST);
    if address.is_unspecified() || address.is_multicast() || broadcast {
        return Err(AddressError::Host);
    }
    Ok(Host::Ip(address))
}

/// An IPv4 address or a host name (RFC 1123: letters, digits and inner
/// hyphens, labels of 1 to 63 characters). A last label of digits is an
/// IPv4 address or nothing, so a mistyped one is not looked up as a name.
fn name_or_v4(text: &str) -> Result<Host, AddressError> {
    if let Ok(v4) = text.parse::<Ipv4Addr>() {
        return ip(IpAddr::V4(v4));
    }
    let label = |l: &str| {
        (1..=LABEL_LIMIT).contains(&l.len())
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    let numeric = |l: &str| l.bytes().all(|b| b.is_ascii_digit());
    if text.len() > HOST_LIMIT
        || !text.split('.').all(label)
        || text.rsplit('.').next().is_none_or(numeric)
    {
        return Err(AddressError::Host);
    }
    Ok(Host::Name(text.to_ascii_lowercase()))
}

fn v6(text: &str) -> Result<Host, AddressError> {
    let address: Ipv6Addr = text.parse().map_err(|_| AddressError::Host)?;
    ip(IpAddr::V6(address))
}

impl FromStr for ServerAddress {
    type Err = AddressError;

    /// `host`, `host:port`, `[v6]`, `[v6]:port` or a bare IPv6 address,
    /// with spaces around it; [`DEFAULT_PORT`] without a port.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        if text.is_empty() {
            return Err(AddressError::Empty);
        }
        if let Some(rest) = text.strip_prefix('[') {
            let (inside, after) = rest.split_once(']').ok_or(AddressError::Host)?;
            let host = v6(inside)?;
            let port = match after.strip_prefix(':') {
                Some(p) => port(p)?,
                None if after.is_empty() => DEFAULT_PORT,
                None => return Err(AddressError::Host),
            };
            return Ok(Self { host, port });
        }
        match text.split_once(':') {
            None => Ok(Self {
                host: name_or_v4(text)?,
                port: DEFAULT_PORT,
            }),
            Some((_, rest)) if rest.contains(':') => Ok(Self {
                host: v6(text)?,
                port: DEFAULT_PORT,
            }),
            Some((host, p)) => Ok(Self {
                host: name_or_v4(host)?,
                port: port(p)?,
            }),
        }
    }
}

impl fmt::Display for ServerAddress {
    /// The host and the port, an IPv6 address in brackets; it reads back
    /// as the same address.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.host {
            Host::Name(name) => write!(f, "{name}:{}", self.port),
            Host::Ip(IpAddr::V4(a)) => write!(f, "{a}:{}", self.port),
            Host::Ip(IpAddr::V6(a)) => write!(f, "[{a}]:{}", self.port),
        }
    }
}

impl ServerAddress {
    /// `FServerInfo::IpAddress`, the address column's key: the IPv4 address
    /// in host order, -1 (`INADDR_NONE`) for anything else.
    #[must_use]
    pub fn sort_key(&self) -> u32 {
        match self.host {
            Host::Ip(IpAddr::V4(a)) => u32::from(a),
            _ => u32::MAX,
        }
    }
}

/// `ApplyClientCommandLineFlags`' `S` (`Client/main.cpp:406-412`) with
/// `AddDirectServer`'s reading: a token `+S` or `-S`, in either case, with
/// `host:port` behind it. Without a `:` it is no server, as in the C++
/// (another option may begin with an S). The tokens that name no address
/// come back beside the servers.
#[must_use]
pub fn command_line_servers<S: AsRef<str>>(
    tokens: &[S],
) -> (Vec<ServerAddress>, Vec<(String, AddressError)>) {
    let mut servers = Vec::new();
    let mut refused = Vec::new();
    for token in tokens {
        let token = token.as_ref();
        let Some(text) = token
            .strip_prefix(['+', '-'])
            .and_then(|t| t.strip_prefix(['s', 'S']))
            .filter(|t| t.contains(':'))
        else {
            continue;
        };
        match text.parse() {
            Ok(address) => servers.push(address),
            Err(e) => refused.push((token.to_owned(), e)),
        }
    }
    (servers, refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<String, AddressError> {
        text.parse::<ServerAddress>().map(|a| a.to_string())
    }

    #[test]
    fn addresses_read_strictly_and_print_back() {
        for (text, expected) in [
            ("play.example.org", "play.example.org:14041"),
            (" Play.Example.ORG:2302 ", "play.example.org:2302"),
            ("localhost", "localhost:14041"),
            ("192.168.0.7", "192.168.0.7:14041"),
            ("192.168.0.7:65535", "192.168.0.7:65535"),
            ("::1", "[::1]:14041"),
            ("[::1]", "[::1]:14041"),
            ("[2001:DB8::5]:2302", "[2001:db8::5]:2302"),
            ("2001:db8::5", "[2001:db8::5]:14041"),
        ] {
            assert_eq!(parse(text).as_deref(), Ok(expected), "{text}");
            assert_eq!(parse(expected).as_deref(), Ok(expected));
        }
    }

    #[test]
    fn anything_else_is_refused() {
        use AddressError::{Empty, Host, Port};
        let long_label = format!("{}.org", "a".repeat(64));
        let long_name = format!("{}org", "abcdefg.".repeat(32));
        for (text, error) in [
            ("", Empty),
            ("  ", Empty),
            (":2302", Host),
            ("host:", Port),
            ("host:0", Port),
            ("host:65536", Port),
            ("host:+80", Port),
            ("host:80 80", Port),
            ("ho st", Host),
            ("host/path", Host),
            ("user@host", Host),
            ("-host", Host),
            ("host-.org", Host),
            ("a..b", Host),
            ("host.", Host),
            ("h\u{f6}st", Host),
            ("host\u{0}", Host),
            ("1.2.3", Host),
            ("1.2.3.256", Host),
            ("0.0.0.0", Host),
            ("255.255.255.255", Host),
            ("224.0.0.1", Host),
            ("[::]", Host),
            ("[ff02::1]:80", Host),
            ("[::1", Host),
            ("[::1]80", Host),
            ("[1.2.3.4]", Host),
            ("fe80::1%3", Host),
            ("1:2:3", Host),
            (&long_label, Host),
            (&long_name, Host),
        ] {
            assert_eq!(parse(text), Err(error), "{text:?}");
        }
    }

    #[test]
    fn the_command_line_names_servers_as_add_direct_server_reads_them() {
        let (servers, refused) = command_line_servers(&[
            "OutpostFrontier.exe",
            "-s10.0.0.1:2302",
            "+Splay.example.org:1",
            "-skipintro",
            "-s10.0.0.1:99999",
            "+w",
            "s10.0.0.2:1",
        ]);
        let servers: Vec<String> = servers.iter().map(ToString::to_string).collect();
        assert_eq!(servers, ["10.0.0.1:2302", "play.example.org:1"]);
        assert_eq!(
            refused,
            [("-s10.0.0.1:99999".to_owned(), AddressError::Port)]
        );
    }
}
