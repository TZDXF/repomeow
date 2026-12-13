//! One authenticated loopback endpoint per generation. Only the random capability and
//! port go to disk; the PTY byte stream never does. Offsets count evicted bytes.
use super::{registry, ServiceEntry};
use std::{
    collections::VecDeque,
    fs,
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
const CAP: usize = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(1);
#[derive(Default)]
pub(super) struct Ring {
    bytes: VecDeque<u8>,
    end: u64,
}
impl Ring {
    pub fn push(&mut self, data: &[u8]) {
        self.end += data.len() as u64;
        let data = &data[data.len().saturating_sub(CAP)..];
        self.bytes
            .drain(..(self.bytes.len() + data.len()).saturating_sub(CAP));
        self.bytes.extend(data);
    }
    fn read(&self, offset: u64, limit: usize) -> (u64, Vec<u8>) {
        let base = self.end - self.bytes.len() as u64;
        let start = if offset == u64::MAX {
            self.end.saturating_sub(limit as u64)
        } else {
            offset
        }
        .clamp(base, self.end);
        let data = self
            .bytes
            .range((start - base) as usize..)
            .take(limit)
            .copied()
            .collect();
        (start, data)
    }
}
fn path(root: &Path, id: u64, generation: u64) -> PathBuf {
    registry::runs_dir(root).join(format!("{id}-{generation}.endpoint"))
}
pub(super) fn cleanup(root: &Path, id: u64, generation: u64) {
    let _ = fs::remove_file(path(root, id, generation));
}
pub(super) enum Control {
    Input(Vec<u8>),
    Resize(u16, u16),
}
// Fixed header: random 32-byte capability, operation, offset, payload length/read limit.
const READ: u8 = 0;
const INPUT: u8 = 1;
const RESIZE: u8 = 2;
pub(super) fn serve(
    root: &Path,
    id: u64,
    generation: u64,
    tx: std::sync::mpsc::SyncSender<Control>,
) -> io::Result<Arc<Mutex<Ring>>> {
    let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let mut key = [0; 34];
    getrandom::fill(&mut key[..32]).map_err(|_| io::Error::other("random source unavailable"))?;
    key[32..].copy_from_slice(&socket.local_addr()?.port().to_le_bytes());
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path(root, id, generation))?.write_all(&key)?;
    let ring = Arc::new(Mutex::new(Ring::default()));
    let shared = ring.clone();
    std::thread::spawn(move || {
        for mut client in socket.incoming().flatten() {
            let mut request = [0; 45];
            if client.set_read_timeout(Some(TIMEOUT)).is_err()
                || client.set_write_timeout(Some(TIMEOUT)).is_err()
                || client.read_exact(&mut request).is_err()
                || request[..32] != key[..32]
            {
                continue;
            }
            let offset = u64::from_le_bytes(request[33..41].try_into().unwrap());
            let limit = u32::from_le_bytes(request[41..].try_into().unwrap()) as usize;
            if request[32] != READ {
                if limit > CAP {
                    continue;
                }
                let mut data = vec![0; limit];
                if client.read_exact(&mut data).is_err() {
                    continue;
                }
                let control = match request[32] {
                    INPUT => Control::Input(data),
                    RESIZE if limit == 4 => Control::Resize(
                        u16::from_le_bytes([data[0], data[1]]),
                        u16::from_le_bytes([data[2], data[3]]),
                    ),
                    _ => continue,
                };
                if tx.try_send(control).is_ok() {
                    let _ = client.write_all(&[1]);
                }
                continue;
            }
            let (end, start, bytes) = {
                let ring = shared.lock().unwrap();
                let (start, bytes) = ring.read(offset, limit.min(CAP));
                (ring.end, start, bytes)
            };
            let _ = client
                .write_all(&end.to_le_bytes())
                .and_then(|_| client.write_all(&start.to_le_bytes()))
                .and_then(|_| client.write_all(&bytes));
        }
    });
    Ok(ring)
}
pub(super) fn read(
    root: &Path,
    entry: &ServiceEntry,
    offset: Option<u64>,
    limit: usize,
) -> io::Result<(u64, u64, Vec<u8>)> {
    let mut client = match connect(root, entry, READ, offset.unwrap_or(u64::MAX), limit) {
        Ok(c) => c,
        Err(e) if e.kind() == io::ErrorKind::NotFound || !super::is_active(entry) => {
            return Ok((0, 0, vec![]))
        }
        Err(e) => return Err(e),
    };
    let mut header = [0; 16];
    client.read_exact(&mut header)?;
    let mut bytes = vec![];
    client.take(limit as u64).read_to_end(&mut bytes)?;
    Ok((
        u64::from_le_bytes(header[..8].try_into().unwrap()),
        u64::from_le_bytes(header[8..].try_into().unwrap()),
        bytes,
    ))
}
#[test]
fn bounded_offsets() {
    let mut ring = Ring::default();
    ring.push(&vec![1; CAP]);
    ring.push(b"abc");
    assert_eq!(ring.read(0, 2), (3, vec![1, 1]));
    assert_eq!(ring.read(u64::MAX, 3), (CAP as u64, b"abc".to_vec()));
    assert!(ring.read(ring.end, 100).1.is_empty());
}

fn connect(
    root: &Path,
    entry: &ServiceEntry,
    operation: u8,
    offset: u64,
    limit: usize,
) -> io::Result<TcpStream> {
    let mut key = [0; 34];
    fs::File::open(path(root, entry.id, entry.generation))?.read_exact(&mut key)?;
    let port = u16::from_le_bytes(key[32..].try_into().unwrap());
    let mut client = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), TIMEOUT)?;
    client.set_read_timeout(Some(TIMEOUT))?;
    client.set_write_timeout(Some(TIMEOUT))?;
    let mut request = key[..32].to_vec();
    request.push(operation);
    request.extend(offset.to_le_bytes());
    request.extend((limit as u32).to_le_bytes());
    client.write_all(&request)?;
    Ok(client)
}
pub(super) fn control(root: &Path, entry: &ServiceEntry, control: Control) -> io::Result<()> {
    let (op, data) = match control {
        Control::Input(data) => (INPUT, data),
        Control::Resize(cols, rows) => (RESIZE, [cols.to_le_bytes(), rows.to_le_bytes()].concat()),
    };
    for chunk in data.chunks(CAP) {
        let mut client = connect(root, entry, op, 0, chunk.len())?;
        client.write_all(chunk)?;
        client.read_exact(&mut [0])?;
    }
    Ok(())
}
