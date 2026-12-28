//! The connection that steers a speaker: requests as in RTSP, encrypted after
//! the pairing.
use crate::pair::{self, Exchange, Line};
use anyhow::{Context, Result, bail, ensure};
use plist::{Dictionary, Value};
use std::{
    fmt::{self, Write},
    net::SocketAddr,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

const WAIT: Duration = Duration::from_secs(8);
const LONGEST: usize = 1 << 20;
pub const PLIST: &str = "application/x-apple-binary-plist";

/// The speaker said no.
#[derive(Debug)]
pub struct Refused {
    pub what: String,
    pub status: u16,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the speaker refused {} with {}", self.what, self.status)
    }
}

impl std::error::Error for Refused {}

/// The speaker ended the connection, mostly because somebody else plays on it.
#[derive(Debug)]
pub struct Closed;

impl fmt::Display for Closed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the speaker closed the connection")
    }
}

impl std::error::Error for Closed {}

fn ended(error: std::io::Error) -> anyhow::Error {
    use std::io::ErrorKind::{BrokenPipe, ConnectionReset, UnexpectedEof};
    match error.kind() {
        BrokenPipe | ConnectionReset | UnexpectedEof => Closed.into(),
        _ => error.into(),
    }
}

pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

pub struct Control {
    stream: TcpStream,
    lines: Option<(Line, Line)>,
    /// What came and is not read yet: encrypted, and open.
    wire: Vec<u8>,
    ready: Vec<u8>,
    count: u32,
    /// Says who we are in each request, the same for one session.
    who: String,
    uri: String,
}

impl Control {
    pub async fn open(address: SocketAddr, session: u32, device: &str) -> Result<Self> {
        let stream = timeout(WAIT, TcpStream::connect(address))
            .await
            .context("the speaker does not answer")??;
        stream.set_nodelay(true)?;
        let own = stream.local_addr()?.ip().to_canonical();
        let id = device.replace(':', "");
        Ok(Self {
            stream,
            lines: None,
            wire: Vec::new(),
            ready: Vec::new(),
            count: 0,
            who: format!(
                "DACP-ID: {id}\r\nActive-Remote: {session}\r\nClient-Instance: {id}\r\nUser-Agent: AirPlay/550.10\r\n"
            ),
            uri: format!("rtsp://{own}/{session}"),
        })
    }

    pub fn own(&self) -> Result<SocketAddr> {
        Ok(self.stream.local_addr()?)
    }

    /// Send a request and give the answer, whatever its status is.
    pub async fn ask(
        &mut self,
        method: &str,
        path: Option<&str>,
        extra: &str,
        body: Option<(&str, &[u8])>,
    ) -> Result<Reply> {
        self.count += 1;
        let uri = path.unwrap_or(&self.uri);
        let mut head = format!(
            "{method} {uri} RTSP/1.0\r\nCSeq: {}\r\n{}{extra}",
            self.count, self.who
        );
        if let Some((kind, body)) = body {
            write!(
                head,
                "Content-Type: {kind}\r\nContent-Length: {}\r\n",
                body.len()
            )?;
        }
        head.push_str("\r\n");
        let mut data = head.into_bytes();
        data.extend(body.map_or(&[][..], |(_, body)| body));
        if let Some((write, _)) = &mut self.lines {
            data = write.close(&data)?;
        }
        let answer = async {
            self.stream.write_all(&data).await.map_err(ended)?;
            self.read().await
        };
        timeout(WAIT, answer)
            .await
            .context("the speaker does not answer")?
    }

    /// The same, for a request that must succeed.
    pub async fn must(
        &mut self,
        method: &str,
        path: Option<&str>,
        extra: &str,
        body: Option<(&str, &[u8])>,
    ) -> Result<Vec<u8>> {
        let reply = self.ask(method, path, extra, body).await?;
        if reply.status != 200 {
            let what = format!("{method} {}", path.unwrap_or_default());
            let (what, status) = (what.trim().to_owned(), reply.status);
            return Err(Refused { what, status }.into());
        }
        Ok(reply.body)
    }

    pub async fn plist(&mut self, method: &str, body: Dictionary) -> Result<Dictionary> {
        let mut data = Vec::new();
        Value::Dictionary(body).to_writer_binary(&mut data)?;
        let answer = self.must(method, None, "", Some((PLIST, &data))).await?;
        if answer.is_empty() {
            return Ok(Dictionary::new());
        }
        Value::from_reader(std::io::Cursor::new(answer))?
            .into_dictionary()
            .context("the speaker answered with something else")
    }

    async fn read(&mut self) -> Result<Reply> {
        loop {
            if let Some((reply, used)) = parse(&self.ready)? {
                self.ready.drain(..used);
                return Ok(reply);
            }
            let mut buffer = [0; 8192];
            let length = self.stream.read(&mut buffer).await.map_err(ended)?;
            ensure!(length > 0, Closed);
            match &mut self.lines {
                Some((_, read)) => {
                    self.wire.extend(&buffer[..length]);
                    self.ready.extend(read.open(&mut self.wire)?);
                }
                None => self.ready.extend(&buffer[..length]),
            }
            ensure!(
                self.ready.len() < LONGEST,
                "the speaker's answer is too long"
            );
        }
    }

    /// Agree on a key without a PIN. All later requests are encrypted.
    pub async fn pair(&mut self) -> Result<[u8; 64]> {
        let ours = Exchange::new(rand::random());
        let first = pair::pack(&[
            (pair::METHOD, &[0]),
            (pair::STATE, &[1]),
            // Only for now: the speaker need not know us again.
            (pair::FLAGS, &[0x10]),
        ]);
        let answer = self.exchange(&first).await?;
        let salt = pair::piece(&answer, pair::SALT).context("the speaker sent no salt")?;
        let theirs = pair::piece(&answer, pair::KEY).context("the speaker sent no key")?;
        let agreed = ours.agree(salt, theirs)?;
        let second = pair::pack(&[
            (pair::STATE, &[3]),
            (pair::KEY, &ours.public()),
            (pair::PROOF, &agreed.proof),
        ]);
        let answer = self.exchange(&second).await?;
        agreed.check(pair::piece(&answer, pair::PROOF).unwrap_or_default())?;
        let line = |way| Line::new(&agreed.key, "Control-Salt", way);
        self.lines = Some((
            line("Control-Write-Encryption-Key"),
            line("Control-Read-Encryption-Key"),
        ));
        Ok(agreed.key)
    }

    async fn exchange(&mut self, body: &[u8]) -> Result<Vec<(u8, Vec<u8>)>> {
        let body = Some(("application/octet-stream", body));
        let extra = "X-Apple-HKP: 4\r\n";
        let answer = self.must("POST", Some("/pair-setup"), extra, body).await?;
        let items = pair::unpack(&answer)?;
        if let Some(code) = pair::piece(&items, pair::ERROR) {
            // The Apple TV and others can be set to ask for a PIN.
            bail!("the speaker does not pair without a PIN ({code:?})");
        }
        Ok(items)
    }
}

/// One whole answer from the front of `data`, and how long it is.
fn parse(data: &[u8]) -> Result<Option<(Reply, usize)>> {
    let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Ok(None);
    };
    let head = std::str::from_utf8(&data[..end]).context("the speaker's answer is no text")?;
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1)?.parse().ok())
        .context("the speaker's answer has no status")?;
    let length: usize = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .map_or(Ok(0), |(_, value)| value.trim().parse())?;
    ensure!(length < LONGEST, "the speaker's answer is too long");
    let end = end + 4;
    if data.len() < end + length {
        return Ok(None);
    }
    let body = data[end..end + length].to_vec();
    Ok(Some((Reply { status, body }, end + length)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_waits_for_its_body() {
        let data = b"RTSP/1.0 200 OK\r\nCSeq: 1\r\ncontent-length: 3\r\n\r\nabcRTSP";
        assert!(parse(&data[..20]).unwrap().is_none());
        assert!(parse(&data[..data.len() - 5]).unwrap().is_none());
        let (reply, used) = parse(data).unwrap().unwrap();
        assert_eq!(
            (reply.status, &reply.body[..], used),
            (200, &b"abc"[..], data.len() - 4)
        );
        assert!(parse(b"what\r\n\r\n").is_err());
    }
}
