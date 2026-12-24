//! What a page that an agent wrote may load: everything public and nothing of this computer or its
//! network. Chrome's own check of local addresses misses some requests, so all of them go through
//! this proxy (SOCKS5, RFC 1928), which looks at the address it connects to.

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::future::select_ok;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{AbortHandle, JoinSet};

/// Connections at once; a page that wants more waits.
const CONNECTIONS: usize = 256;
const ASK_WITHIN: Duration = Duration::from_secs(10);
/// An address that does not answer gives way to the next one, so that a broken IPv6 route does not
/// block IPv4.
const NEXT_ADDRESS_AFTER: Duration = Duration::from_millis(250);

const LOCAL_V4: [([u8; 4], u32); 10] = [
    ([0, 0, 0, 0], 8),
    ([10, 0, 0, 0], 8),
    ([100, 64, 0, 0], 10),
    ([127, 0, 0, 0], 8),
    ([169, 254, 0, 0], 16),
    ([172, 16, 0, 0], 12),
    ([192, 0, 0, 0], 24),
    ([192, 168, 0, 0], 16),
    ([198, 18, 0, 0], 15),
    ([224, 0, 0, 0], 3),
];
/// Those that carry an IPv4 address too: a translator may route them without a check.
const LOCAL_V6: [([u16; 3], u32); 7] = [
    ([0, 0, 0], 96),
    ([0x64, 0xff9b, 1], 48),
    ([0x2001, 0, 0], 32),
    ([0xfc00, 0, 0], 7),
    ([0xfe80, 0, 0], 10),
    ([0xfec0, 0, 0], 10),
    ([0xff00, 0, 0], 8),
];
const NAT64: ([u16; 3], u32) = ([0x64, 0xff9b, 0], 96);

/// Clash and Mihomo answer names from here instead of telling the address.
const FAKE: ([u8; 4], u32) = ([198, 18, 0, 0], 15);
const FAKE_HOSTS: usize = 3;

const DONE: u8 = 0;
const FORBIDDEN: u8 = 2;
const UNREACHABLE: u8 = 4;
const UNSUPPORTED: u8 = 7;

fn in_v4(address: Ipv4Addr, (network, prefix): ([u8; 4], u32)) -> bool {
    (u32::from(address) ^ u32::from(Ipv4Addr::from(network))) >> (32 - prefix) == 0
}

fn in_v6(address: Ipv6Addr, ([a, b, c], prefix): ([u16; 3], u32)) -> bool {
    let network = Ipv6Addr::new(a, b, c, 0, 0, 0, 0, 0);
    (u128::from(address) ^ u128::from(network)) >> (128 - prefix) == 0
}

/// The IPv4 address that a translator reads out of an IPv6 one. A public one stays allowed: on
/// networks that only have IPv6 it is the way to the others.
fn carried(address: Ipv6Addr) -> Option<Ipv4Addr> {
    let [_, a, b, _, _, _, c, d] = address.segments();
    let halves = |high: u16, low: u16| Ipv4Addr::from((u32::from(high) << 16) | u32::from(low));
    if in_v6(address, NAT64) {
        Some(halves(c, d))
    } else {
        (address.segments().first() == Some(&0x2002)).then(|| halves(a, b))
    }
}

fn is_local(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => LOCAL_V4.iter().any(|network| in_v4(address, *network)),
        IpAddr::V6(address) => {
            if let Some(address) = address.to_ipv4_mapped().or_else(|| carried(address)) {
                return is_local(address.into());
            }
            LOCAL_V6.iter().any(|network| in_v6(address, *network))
        }
    }
}

/// Whether an address belongs to this computer or, with IPv6, to its network: a packet to an own
/// address leaves from that address, one to the network from an address beside it. Nothing is sent.
fn is_own(address: IpAddr) -> bool {
    let any: SocketAddr = match address {
        IpAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
        IpAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
    };
    UdpSocket::bind(any)
        .and_then(|socket| {
            socket.connect((address, 9))?;
            socket.local_addr()
        })
        .is_ok_and(|from| match (from.ip(), address) {
            (IpAddr::V6(from), IpAddr::V6(address)) => are_neighbors(from, address),
            (from, address) => from == address,
        })
}

/// Every device at home has a public IPv6 address. A provider gives a home up to a /56, which its
/// router divides among the networks there.
fn are_neighbors(one: Ipv6Addr, other: Ipv6Addr) -> bool {
    (u128::from(one) ^ u128::from(other)) >> (128 - 56) == 0
}

/// What a page may reach.
pub(crate) fn is_public(address: IpAddr) -> bool {
    !is_local(address) && !is_own(address)
}

type Rule = fn(IpAddr) -> bool;
type FakeHosts = Arc<Mutex<BTreeMap<String, IpAddr>>>;

/// Runs until it is dropped, and its connections with it.
pub(crate) struct Proxy {
    port: u16,
    fakes: FakeHosts,
    task: AbortHandle,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Proxy {
    pub(crate) async fn start(rule: Rule) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let fakes = FakeHosts::default();
        let task = tokio::spawn(accept(listener, rule, Arc::clone(&fakes)));
        Ok(Self {
            port,
            fakes,
            task: task.abort_handle(),
        })
    }

    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    /// Hosts whose name was answered with an address that only their DNS server understands.
    pub(crate) fn fake_hosts(&self) -> Vec<(String, IpAddr)> {
        let fakes = self.fakes.lock().unwrap_or_else(PoisonError::into_inner);
        fakes.iter().map(|(host, at)| (host.clone(), *at)).collect()
    }
}

async fn accept(listener: TcpListener, rule: Rule, fakes: FakeHosts) {
    let mut open = JoinSet::new();
    loop {
        while open.try_join_next().is_some() {}
        if open.len() >= CONNECTIONS {
            open.join_next().await;
        }
        match listener.accept().await {
            Ok((client, _)) => {
                let fakes = Arc::clone(&fakes);
                open.spawn(async move {
                    if let Err(error) = serve(client, rule, &fakes).await {
                        tracing::debug!(%error, "a connection of a page ended");
                    }
                });
            }
            Err(error) => {
                tracing::warn!(%error, "the proxy for pages of agents takes no connection");
                tokio::time::sleep(ASK_WITHIN).await;
            }
        }
    }
}

async fn serve(mut client: TcpStream, rule: Rule, fakes: &FakeHosts) -> io::Result<()> {
    let Some((host, port)) = tokio::time::timeout(ASK_WITHIN, asked(&mut client)).await?? else {
        return answer(&mut client, UNSUPPORTED).await;
    };
    let Some(addresses) = allowed(&host, port, rule, fakes).await else {
        return answer(&mut client, FORBIDDEN).await;
    };
    let attempts = (0u32..).zip(addresses).map(|(number, address)| {
        Box::pin(async move {
            tokio::time::sleep(NEXT_ADDRESS_AFTER * number).await;
            TcpStream::connect(address).await
        })
    });
    match select_ok(attempts).await {
        Ok((mut server, _)) => {
            answer(&mut client, DONE).await?;
            copy_bidirectional(&mut client, &mut server).await?;
            Ok(())
        }
        Err(_) => answer(&mut client, UNREACHABLE).await,
    }
}

async fn answer(client: &mut TcpStream, code: u8) -> io::Result<()> {
    client.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await
}

/// Where the browser wants to connect; none when it asks for something else.
async fn asked(client: &mut TcpStream) -> io::Result<Option<(String, u16)>> {
    let [version, count] = read::<2>(client).await?;
    let mut methods = vec![0; usize::from(count)];
    client.read_exact(&mut methods).await?;
    if version != 5 || !methods.contains(&0) {
        client.write_all(&[5, 0xff]).await?;
        return Err(io::ErrorKind::InvalidData.into());
    }
    client.write_all(&[5, 0]).await?;
    let [version, command, _, kind] = read::<4>(client).await?;
    let host = match kind {
        1 => Ipv4Addr::from(read::<4>(client).await?).to_string(),
        3 => {
            let [length] = read::<1>(client).await?;
            let mut name = vec![0; usize::from(length)];
            client.read_exact(&mut name).await?;
            String::from_utf8_lossy(&name).into_owned()
        }
        4 => Ipv6Addr::from(read::<16>(client).await?).to_string(),
        _ => return Ok(None),
    };
    let port = u16::from_be_bytes(read::<2>(client).await?);
    Ok((version == 5 && command == 1 && port != 0).then_some((host, port)))
}

async fn read<const N: usize>(client: &mut TcpStream) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    client.read_exact(&mut bytes).await?;
    Ok(bytes)
}

/// The addresses of a host when all of them are allowed. Only these are used afterwards: a name
/// that is asked twice can give another answer the second time.
async fn allowed(host: &str, port: u16, rule: Rule, fakes: &FakeHosts) -> Option<Vec<SocketAddr>> {
    let found: Vec<SocketAddr> = tokio::net::lookup_host((host, port)).await.ok()?.collect();
    if found.iter().all(|address| rule(address.ip())) {
        return (!found.is_empty()).then_some(found);
    }
    let fake = |address: &SocketAddr| match address.ip() {
        IpAddr::V4(address) => in_v4(address, FAKE),
        IpAddr::V6(_) => false,
    };
    if host.parse::<IpAddr>().is_err()
        && found.iter().all(fake)
        && let Some(first) = found.first()
    {
        let mut fakes = fakes.lock().unwrap_or_else(PoisonError::into_inner);
        if fakes.len() < FAKE_HOSTS {
            fakes.insert(host.to_owned(), first.ip());
        }
    }
    None
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn local_addresses_are_told_from_public_ones() {
        for address in [
            "0.0.0.0",
            "10.1.2.3",
            "100.64.0.1",
            "100.127.255.255",
            "127.0.0.1",
            "127.9.9.9",
            "169.254.169.254",
            "172.16.0.1",
            "172.31.255.255",
            "192.0.0.192",
            "192.168.1.1",
            "198.19.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::7f00:1",
            "::ffff:127.0.0.1",
            "::ffff:192.168.1.1",
            "64:ff9b::7f00:1",
            "64:ff9b::a00:1",
            "64:ff9b:1::1",
            "2001::1",
            "2002:7f00:1::",
            "2002:c0a8:101::1",
            "fc00::1",
            "fd7a:115c:a1e0::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
        ] {
            assert!(is_local(address.parse().unwrap()), "{address}");
        }
        for address in [
            "1.1.1.1",
            "11.0.0.1",
            "100.128.0.1",
            "172.32.0.1",
            "192.169.0.1",
            "198.20.0.1",
            "223.255.255.255",
            "2606:4700::1111",
            "::ffff:1.1.1.1",
            "64:ff9b::101:101",
            "2002:101:101::1",
        ] {
            assert!(!is_local(address.parse().unwrap()), "{address}");
        }
    }

    #[test]
    fn this_computer_knows_its_own_addresses() {
        assert!(is_own(Ipv4Addr::LOCALHOST.into()));
        // Reserved for documentation: nobody has it.
        assert!(!is_own(Ipv4Addr::new(192, 0, 2, 1).into()));
        let beside = |other: &str| {
            are_neighbors("2001:db8:1:200::7".parse().unwrap(), other.parse().unwrap())
        };
        assert!(beside("2001:db8:1:200::1") && beside("2001:db8:1:2ff::1"));
        assert!(!beside("2001:db8:1:300::1"));
    }

    /// Asks a proxy for a host as the browser does and gives its code.
    async fn ask(proxy: &Proxy, host: &str, port: u16) -> (TcpStream, u8) {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, proxy.port()))
            .await
            .unwrap();
        stream.write_all(&[5, 1, 0]).await.unwrap();
        assert_eq!(read::<2>(&mut stream).await.unwrap(), [5, 0]);
        let mut request = vec![5, 1, 0, 3, u8::try_from(host.len()).unwrap()];
        request.extend(host.as_bytes());
        request.extend(port.to_be_bytes());
        stream.write_all(&request).await.unwrap();
        let [_, code, ..] = read::<10>(&mut stream).await.unwrap();
        (stream, code)
    }

    #[tokio::test]
    async fn only_what_the_rule_allows_is_connected() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let strict = Proxy::start(is_public).await.unwrap();
        for host in ["127.0.0.1", "localhost", "::1", "127.1"] {
            let (_, code) = ask(&strict, host, port).await;
            assert_eq!(code, FORBIDDEN, "{host}");
        }
        let open = Proxy::start(|_| true).await.unwrap();
        let (mut near, code) = ask(&open, "127.0.0.1", port).await;
        assert_eq!(code, DONE);
        let (mut far, _) = listener.accept().await.unwrap();
        near.write_all(b"hello").await.unwrap();
        assert_eq!(&read::<5>(&mut far).await.unwrap(), b"hello");
        far.write_all(b"yes").await.unwrap();
        assert_eq!(&read::<3>(&mut near).await.unwrap(), b"yes");
        drop(open);
        assert_eq!(near.read(&mut [0]).await.unwrap_or(0), 0);
    }
}
