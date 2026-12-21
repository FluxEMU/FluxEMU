use std::{
    io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
};

use bytes::{Bytes, BytesMut};
use fluxemu_netplay::{FrameLimit, MAX_FRAME_LENGTH, PeerAddress};
use futures::TryStreamExt;
use socket2::SockRef;
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio_util::codec::{Decoder, Encoder, Framed, LengthDelimitedCodec};
use url::Host;

pub const DEFAULT_PORT: u16 = 3434;
pub const SCHEME: &str = "tcp";

#[derive(Debug, Default, Clone, Copy)]
pub struct Transport;

pub struct Listener {
    listeners: Vec<TcpListener>,
    addresses: Vec<PeerAddress>,
}

impl Listener {
    async fn bind_any(port: u16) -> Result<Self, io::Error> {
        let listeners = match bind_dual_stack(port) {
            Ok((ipv6, true)) => vec![ipv6],
            Ok((ipv6, false)) => {
                let ipv4_port = ipv6.local_addr()?.port();

                match TcpListener::bind((Ipv4Addr::UNSPECIFIED, ipv4_port)).await {
                    Ok(ipv4) => vec![ipv6, ipv4],
                    Err(_) => vec![ipv6],
                }
            }
            Err(_) => vec![TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await?],
        };

        Self::new(listeners)
    }

    fn new(listeners: Vec<TcpListener>) -> Result<Self, io::Error> {
        let addresses = listeners
            .iter()
            .map(|listener| listener.local_addr().map(socket_address_to_peer))
            .collect::<Result<_, _>>()?;

        Ok(Self {
            listeners,
            addresses,
        })
    }
}

impl fluxemu_netplay::Listener for Listener {
    type Error = io::Error;

    async fn accept(
        &self,
        frame_limit: FrameLimit,
    ) -> Result<
        (
            impl fluxemu_netplay::Connection<Error = Self::Error>,
            PeerAddress,
        ),
        io::Error,
    > {
        let accepts = self
            .listeners
            .iter()
            .map(|listener| Box::pin(listener.accept()));
        let (accepted, _, _) = futures::future::select_all(accepts).await;
        let (stream, peer_address) = accepted?;

        Ok((
            framed(stream, frame_limit)?,
            socket_address_to_peer(peer_address),
        ))
    }

    fn local_addresses(&self) -> Vec<PeerAddress> {
        self.addresses.clone()
    }
}

impl fluxemu_netplay::Transport for Transport {
    type Error = io::Error;
    type Listener = Listener;

    const DEFAULT_BIND: &'static str = "tcp://[::]:3434";
    const NAME: &'static str = "tcp";
    const SCHEMES: &'static [&'static str] = &[SCHEME];

    async fn bind(&self, address: &PeerAddress) -> Result<Self::Listener, Self::Error> {
        let any_address = match address.as_url().host() {
            None => true,
            Some(Host::Ipv6(ip)) => ip.is_unspecified(),
            Some(_) => false,
        };

        if any_address {
            return Listener::bind_any(address.port().unwrap_or(DEFAULT_PORT)).await;
        }

        let candidates = resolve(address).await?;

        Listener::new(vec![TcpListener::bind(candidates.as_slice()).await?])
    }

    async fn connect(
        &self,
        peer: &PeerAddress,
        frame_limit: FrameLimit,
    ) -> Result<impl fluxemu_netplay::Connection<Error = Self::Error>, Self::Error> {
        let candidates = resolve(peer).await?;
        let stream = TcpStream::connect(candidates.as_slice()).await?;

        framed(stream, frame_limit)
    }
}

struct LimitedCodec {
    inner: LengthDelimitedCodec,
    frame_limit: FrameLimit,
}

impl Decoder for LimitedCodec {
    type Error = io::Error;
    type Item = BytesMut;

    fn decode(&mut self, source: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        self.inner.set_max_frame_length(self.frame_limit.get());
        self.inner.decode(source)
    }
}

impl Encoder<Bytes> for LimitedCodec {
    type Error = io::Error;

    fn encode(&mut self, frame: Bytes, destination: &mut BytesMut) -> Result<(), Self::Error> {
        self.inner.set_max_frame_length(MAX_FRAME_LENGTH);
        self.inner.encode(frame, destination)
    }
}

fn framed(
    stream: TcpStream,
    frame_limit: FrameLimit,
) -> Result<impl fluxemu_netplay::Connection<Error = io::Error>, io::Error> {
    stream.set_nodelay(true)?;

    let codec = LimitedCodec {
        inner: LengthDelimitedCodec::builder().little_endian().new_codec(),
        frame_limit,
    };

    Ok(Framed::new(stream, codec).map_ok(BytesMut::freeze))
}

async fn resolve(address: &PeerAddress) -> Result<Vec<SocketAddr>, io::Error> {
    let url = address.as_url().clone();

    tokio::task::spawn_blocking(move || url.socket_addrs(|| Some(DEFAULT_PORT)))
        .await
        .map_err(io::Error::other)?
}

fn bind_dual_stack(port: u16) -> Result<(TcpListener, bool), io::Error> {
    let socket = TcpSocket::new_v6()?;
    let dual_stack = SockRef::from(&socket).set_only_v6(false).is_ok();

    #[cfg(not(windows))]
    socket.set_reuseaddr(true)?;

    socket.bind((Ipv6Addr::UNSPECIFIED, port).into())?;

    Ok((socket.listen(1024)?, dual_stack))
}

fn socket_address_to_peer(address: SocketAddr) -> PeerAddress {
    let address = SocketAddr::new(address.ip().to_canonical(), address.port());

    format!("{SCHEME}://{address}")
        .parse()
        .expect("Socket addresses always form a valid URL")
}
