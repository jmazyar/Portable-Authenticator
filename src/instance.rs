//! Keeps a single copy of the app running for each data folder.
//!
//! The first copy listens on a loopback port derived from the user's name and the app's
//! data folder. Starting the same copy again connects, asks the first to show its window,
//! and exits. Copies of the app in other folders use other ports, so they run on their
//! own with their own vaults. Nothing is written to disk, and the port is only reachable
//! from this computer.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

const SHOW: &[u8] = b"portable-authenticator show\n";
const SHOWN: &[u8] = b"portable-authenticator shown\n";

pub enum Start {
    /// This is the only copy. Pass the listener to `listen`, if there is one.
    First(Option<TcpListener>),
    /// Another copy is running and has been asked to show its window.
    AlreadyRunning,
}

/// `after_update` waits up to ten seconds for the version being replaced to exit, then
/// starts anyway: the new version must never hand over to the old one.
pub fn start(after_update: bool) -> Start {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port()));
    let mut bound = TcpListener::bind(address);
    for _ in 0..if after_update { 100 } else { 0 } {
        if bound.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        bound = TcpListener::bind(address);
    }
    match bound {
        Ok(listener) => Start::First(Some(listener)),
        Err(_) if after_update => Start::First(None),
        // If something else holds the port, run anyway rather than refuse to start.
        Err(_) if ask_to_show(address) => Start::AlreadyRunning,
        Err(_) => Start::First(None),
    }
}

/// Answers later copies on a background thread, calling `show` for each.
pub fn listen(listener: TcpListener, show: fn()) {
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            if answer(stream) {
                show();
            }
        }
    });
}

fn ask_to_show(address: SocketAddr) -> bool {
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_secs(1)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    let mut reply = [0; SHOWN.len()];
    stream.write_all(SHOW).is_ok() && stream.read_exact(&mut reply).is_ok() && reply == SHOWN
}

fn answer(mut stream: TcpStream) -> bool {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    let mut request = [0; SHOW.len()];
    stream.read_exact(&mut request).is_ok() && request == SHOW && stream.write_all(SHOWN).is_ok()
}

/// A port outside the ranges systems hand out for outgoing connections, different for
/// each user so that several people can use the app on one computer, and for each data
/// folder so that copies of the app in different folders don't stand in for each other.
fn port() -> u16 {
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default();
    let folder = crate::location::data_dir().to_string_lossy().into_owned();
    // Windows paths ignore case.
    let folder = if cfg!(windows) {
        folder.to_lowercase()
    } else {
        folder
    };
    port_for(&user, &folder)
}

fn port_for(user: &str, folder: &str) -> u16 {
    // FNV-1a: stable across builds, unlike the standard library's hasher.
    let hash = format!("portable-authenticator:{user}:{folder}")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    20_000 + (hash % 10_000) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_copy_reaches_the_first() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let first = std::thread::spawn(move || answer(listener.accept().unwrap().0));
        assert!(ask_to_show(address));
        assert!(first.join().unwrap());
    }

    #[test]
    fn ignores_other_programs_on_the_port() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let other = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
        });
        assert!(!ask_to_show(address));
        other.join().unwrap();
    }

    #[test]
    fn port_stays_in_range() {
        assert!((20_000..30_000).contains(&port()));
        assert!((20_000..30_000).contains(&port_for("", "")));
    }

    #[test]
    fn each_data_folder_has_its_own_port() {
        let here = port_for("me", "/apps/one/Data");
        assert_eq!(here, port_for("me", "/apps/one/Data"));
        assert_ne!(here, port_for("me", "/apps/two/Data"));
        assert_ne!(here, port_for("you", "/apps/one/Data"));
    }
}
