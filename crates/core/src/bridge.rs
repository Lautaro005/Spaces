//! The bridge between Spaces and a sandboxed space, over a single stdin/stdout pipe.
//!
//! A sandboxed space may live in its own network namespace (bubblewrap on Linux, AppContainer on
//! Windows), where nothing outside can reach its port and it can't reach anything outside. So the
//! sandbox's first process is `spaces __bridge`, which starts the space's command as its child and
//! multiplexes everything over its own stdio:
//!
//! - the child's stdout and stderr (logs) and stdin (tool calls);
//! - connections from Spaces to the space's port (Spaces listens on the same port outside and
//!   forwards each connection: `OPEN` / `DATA` / `CLOSE`);
//! - connections from the space to the models API (the bridge listens on the API port inside and
//!   Spaces connects each one to its real models API: `API_OPEN`).
//!
//! Frame: `kind u8 | id u32 BE | len u32 BE | payload`. Ids opened by Spaces are odd, by the
//! bridge even. When Spaces closes the pipe the bridge kills the child and exits.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{bail, Result};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

pub const OPEN: u8 = 1;
pub const DATA: u8 = 2;
pub const CLOSE: u8 = 3;
pub const STDOUT: u8 = 4;
pub const STDERR: u8 = 5;
pub const STDIN: u8 = 6;
pub const EXIT: u8 = 7;
pub const API_OPEN: u8 = 8;
pub const STDIN_EOF: u8 = 9;

const MAX_FRAME: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub kind: u8,
    pub id: u32,
    pub data: Vec<u8>,
}

impl Frame {
    pub fn new(kind: u8, id: u32, data: impl Into<Vec<u8>>) -> Frame {
        Frame {
            kind,
            id,
            data: data.into(),
        }
    }
}

pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, f: &Frame) -> std::io::Result<()> {
    let mut head = [0u8; 9];
    head[0] = f.kind;
    head[1..5].copy_from_slice(&f.id.to_be_bytes());
    head[5..9].copy_from_slice(&(f.data.len() as u32).to_be_bytes());
    w.write_all(&head).await?;
    w.write_all(&f.data).await?;
    w.flush().await
}

/// Reads one frame; `None` at a clean end of stream.
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> std::io::Result<Option<Frame>> {
    let mut head = [0u8; 9];
    match r.read_exact(&mut head).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let id = u32::from_be_bytes(head[1..5].try_into().unwrap());
    let len = u32::from_be_bytes(head[5..9].try_into().unwrap()) as usize;
    if len > MAX_FRAME {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "frame too large",
        ));
    }
    let mut data = vec![0u8; len];
    r.read_exact(&mut data).await?;
    Ok(Some(Frame {
        kind: head[0],
        id,
        data,
    }))
}

type Chunks = mpsc::UnboundedSender<Option<Vec<u8>>>;

/// Open connections on one side of the bridge: id -> where their incoming bytes go.
#[derive(Clone, Default)]
pub struct Conns(Arc<Mutex<HashMap<u32, Chunks>>>);

impl Conns {
    pub fn insert(&self, id: u32, tx: mpsc::UnboundedSender<Option<Vec<u8>>>) {
        self.0.lock().unwrap().insert(id, tx);
    }
    pub fn deliver(&self, id: u32, data: Option<Vec<u8>>) {
        let tx = self.0.lock().unwrap().get(&id).cloned();
        if let Some(tx) = tx {
            let end = data.is_none();
            let _ = tx.send(data);
            if end {
                self.0.lock().unwrap().remove(&id);
            }
        }
    }
    pub fn remove(&self, id: u32) {
        self.0.lock().unwrap().remove(&id);
    }
    pub fn close_all(&self) {
        let all: Vec<_> = self.0.lock().unwrap().drain().collect();
        for (_, tx) in all {
            let _ = tx.send(None);
        }
    }
}

/// Pumps a TCP stream through the bridge: bytes read go out as `DATA` frames, frames that arrive
/// for `id` are written to the stream. Ends with a `CLOSE` either way.
pub fn pump(stream: TcpStream, id: u32, out: mpsc::UnboundedSender<Frame>, conns: Conns) {
    let (tx, mut rx) = mpsc::unbounded_channel::<Option<Vec<u8>>>();
    conns.insert(id, tx);
    let (mut rd, mut wr) = stream.into_split();
    let out2 = out.clone();
    let conns2 = conns.clone();
    tokio::spawn(async move {
        let mut buf = vec![0u8; 32 * 1024];
        loop {
            match rd.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if out2.send(Frame::new(DATA, id, &buf[..n])).is_err() {
                        break;
                    }
                }
            }
        }
        let _ = out2.send(Frame::new(CLOSE, id, Vec::new()));
        conns2.remove(id);
    });
    tokio::spawn(async move {
        while let Some(Some(chunk)) = rx.recv().await {
            if wr.write_all(&chunk).await.is_err() {
                break;
            }
        }
        let _ = wr.shutdown().await;
    });
}

/// Arguments of `spaces __bridge`.
#[derive(Debug, Default, PartialEq)]
pub struct Args {
    /// Port of the space inside the sandbox (Spaces forwards its connections here); 0 = none.
    pub app_port: u16,
    /// Port of the models API inside the sandbox (the bridge listens here); 0 = none.
    pub api_port: u16,
    pub command: Vec<String>,
}

pub fn parse_args(args: &[String]) -> Result<Args> {
    let mut a = Args::default();
    let mut it = args.iter();
    while let Some(x) = it.next() {
        match x.as_str() {
            "--app-port" => a.app_port = it.next().and_then(|p| p.parse().ok()).unwrap_or(0),
            "--api-port" => a.api_port = it.next().and_then(|p| p.parse().ok()).unwrap_or(0),
            "--" => {
                a.command = it.cloned().collect();
                break;
            }
            other => bail!("bridge: argumento desconocido {other}"),
        }
    }
    if a.command.is_empty() {
        bail!("bridge: falta el comando");
    }
    Ok(a)
}

/// `spaces __bridge`: runs inside the sandbox.
pub fn main(args: &[String]) -> i32 {
    let a = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("bridge: {e}");
            return 2;
        }
    };
    rt.block_on(run_bridge(a))
}

async fn run_bridge(a: Args) -> i32 {
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Frame>();
    // Writer: everything to our stdout, in order.
    let writer = tokio::spawn(async move {
        let mut so = tokio::io::stdout();
        while let Some(f) = out_rx.recv().await {
            if write_frame(&mut so, &f).await.is_err() {
                break;
            }
        }
    });

    let mut cmd = tokio::process::Command::new(&a.command[0]);
    cmd.args(&a.command[1..])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = out_tx.send(Frame::new(
                STDERR,
                0,
                format!("no pude ejecutar «{}»: {e}\n", a.command[0]),
            ));
            let _ = out_tx.send(Frame::new(EXIT, 0, 127i32.to_be_bytes().to_vec()));
            drop(out_tx);
            let _ = writer.await;
            return 127;
        }
    };
    let mut child_in = child.stdin.take();
    for (stream, kind) in [
        (
            child
                .stdout
                .take()
                .map(|s| Box::new(s) as Box<dyn AsyncRead + Unpin + Send>),
            STDOUT,
        ),
        (
            child
                .stderr
                .take()
                .map(|s| Box::new(s) as Box<dyn AsyncRead + Unpin + Send>),
            STDERR,
        ),
    ] {
        if let Some(mut s) = stream {
            let tx = out_tx.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16 * 1024];
                loop {
                    match s.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let _ = tx.send(Frame::new(kind, 0, &buf[..n]));
                        }
                    }
                }
            });
        }
    }

    let conns = Conns::default();
    // The models API inside: each connection goes out to Spaces.
    if a.api_port != 0 {
        if let Ok(l) = TcpListener::bind(("127.0.0.1", a.api_port)).await {
            let tx = out_tx.clone();
            let conns = conns.clone();
            tokio::spawn(async move {
                let next = AtomicU32::new(2);
                while let Ok((s, _)) = l.accept().await {
                    let id = next.fetch_add(2, Ordering::Relaxed);
                    let _ = tx.send(Frame::new(API_OPEN, id, Vec::new()));
                    pump(s, id, tx.clone(), conns.clone());
                }
            });
        }
    }

    // Frames from Spaces.
    let (eof_tx, mut eof_rx) = mpsc::channel::<()>(1);
    {
        let tx = out_tx.clone();
        let conns = conns.clone();
        let app_port = a.app_port;
        let (stdin_tx, mut stdin_rx) = mpsc::unbounded_channel::<Option<Vec<u8>>>();
        tokio::spawn(async move {
            while let Some(m) = stdin_rx.recv().await {
                match (m, child_in.as_mut()) {
                    (Some(d), Some(w)) => {
                        if w.write_all(&d).await.is_err() {
                            child_in = None;
                        } else {
                            let _ = w.flush().await;
                        }
                    }
                    (None, _) => child_in = None,
                    _ => {}
                }
            }
        });
        tokio::spawn(async move {
            let mut si = tokio::io::stdin();
            loop {
                match read_frame(&mut si).await {
                    Ok(Some(f)) => match f.kind {
                        OPEN if app_port != 0 => {
                            let id = f.id;
                            let tx = tx.clone();
                            let conns = conns.clone();
                            // Register first so DATA that arrives while connecting is kept.
                            let (btx, brx) = mpsc::unbounded_channel::<Option<Vec<u8>>>();
                            conns.insert(id, btx);
                            tokio::spawn(async move {
                                let Ok(s) = TcpStream::connect(("127.0.0.1", app_port)).await
                                else {
                                    conns.remove(id);
                                    let _ = tx.send(Frame::new(CLOSE, id, Vec::new()));
                                    return;
                                };
                                pump_with_backlog(s, id, tx, conns, brx, Vec::new());
                            });
                        }
                        OPEN => {
                            let _ = tx.send(Frame::new(CLOSE, f.id, Vec::new()));
                        }
                        DATA => conns.deliver(f.id, Some(f.data)),
                        CLOSE => conns.deliver(f.id, None),
                        STDIN => {
                            let _ = stdin_tx.send(Some(f.data));
                        }
                        STDIN_EOF => {
                            let _ = stdin_tx.send(None);
                        }
                        _ => {}
                    },
                    // Spaces went away: stop everything.
                    _ => {
                        let _ = eof_tx.send(()).await;
                        return;
                    }
                }
            }
        });
    }

    let code = tokio::select! {
        st = child.wait() => st.ok().and_then(|s| s.code()).unwrap_or(1),
        _ = eof_rx.recv() => {
            let _ = child.kill().await;
            conns.close_all();
            return 0;
        }
    };
    // Let the last output through before saying goodbye.
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    let _ = out_tx.send(Frame::new(EXIT, 0, code.to_be_bytes().to_vec()));
    drop(out_tx);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), writer).await;
    code
}

/// Like `pump`, for a connection whose receiving channel already exists (and may hold data).
pub fn pump_with_backlog(
    stream: TcpStream,
    id: u32,
    out: mpsc::UnboundedSender<Frame>,
    conns: Conns,
    mut rx: mpsc::UnboundedReceiver<Option<Vec<u8>>>,
    backlog: Vec<Option<Vec<u8>>>,
) {
    let (mut rd, mut wr) = stream.into_split();
    let out2 = out.clone();
    let conns2 = conns.clone();
    tokio::spawn(async move {
        let mut buf = vec![0u8; 32 * 1024];
        loop {
            match rd.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if out2.send(Frame::new(DATA, id, &buf[..n])).is_err() {
                        break;
                    }
                }
            }
        }
        let _ = out2.send(Frame::new(CLOSE, id, Vec::new()));
        conns2.remove(id);
    });
    tokio::spawn(async move {
        for m in backlog {
            match m {
                Some(d) => {
                    if wr.write_all(&d).await.is_err() {
                        return;
                    }
                }
                None => {
                    let _ = wr.shutdown().await;
                    return;
                }
            }
        }
        while let Some(Some(chunk)) = rx.recv().await {
            if wr.write_all(&chunk).await.is_err() {
                break;
            }
        }
        let _ = wr.shutdown().await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_round_trip() {
        let (mut a, mut b) = tokio::io::duplex(1024);
        let f = Frame::new(DATA, 7, b"hola".to_vec());
        write_frame(&mut a, &f).await.unwrap();
        drop(a);
        assert_eq!(read_frame(&mut b).await.unwrap(), Some(f));
        assert_eq!(read_frame(&mut b).await.unwrap(), None);
    }

    #[test]
    fn args() {
        let a = parse_args(&[
            "--app-port".into(),
            "48100".into(),
            "--api-port".into(),
            "47992".into(),
            "--".into(),
            "python".into(),
            "app.py".into(),
        ])
        .unwrap();
        assert_eq!(a.app_port, 48100);
        assert_eq!(a.api_port, 47992);
        assert_eq!(a.command, vec!["python", "app.py"]);
        assert!(parse_args(&["--app-port".into(), "1".into()]).is_err());
    }
}
