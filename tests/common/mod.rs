//! The FTP server the integration tests run against: vsftpd in Docker.
//!
//! The image's own start-up no longer suits the tests. Its vsftpd runs in the
//! background (so the old "vsftpd" stderr wait never fires), users are not
//! chrooted (so an upload to "/" lands in the container's read-only root and
//! fails with 553), and its passive ports are not published (so data
//! connections fail behind Docker's port mapping). The image's start script
//! still creates the users first and then runs any command it is given, so
//! vsftpd is started here with the options the tests need.
#![allow(dead_code)] // each test binary uses only part of this module

use ferry::ftp::Ftp;
use std::net::TcpListener;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};
use testcontainers::{
    Container, ContainerRequest, GenericImage, ImageExt,
    core::{IntoContainerPort, WaitFor},
    runners::SyncRunner,
};

pub const USER: &str = "test";
pub const PASSWORD: &str = "testpw";

/// Passive data ports per server, published 1:1 so the address vsftpd
/// advertises in its PASV reply is reachable from the host.
const PASV_PORTS: u16 = 10;

/// Where to look for the next free passive range. Each test in a binary takes
/// its own range, so tests running in parallel threads never collide.
static NEXT_PASV: AtomicU16 = AtomicU16::new(0);

/// Start a server with user `test` / `testpw`, whose home is the FTP root.
/// Returns the host, the control port and the container (kept alive by the
/// caller for as long as the server is needed).
pub fn start_ftp() -> (String, u16, Container<GenericImage>) {
    // A port found free can still be taken before Docker binds it, so a
    // clash just picks a new range.
    let mut attempt = 0;
    loop {
        let control = free_port_range(PASV_PORTS + 1);
        match ftp_request(control).start() {
            Ok(container) => {
                let host = "127.0.0.1".to_string();
                wait_for_login(&host, control);
                return (host, control, container);
            }
            Err(e) if attempt < 5 && is_port_clash(&format!("{e:?}")) => {
                attempt += 1;
            }
            Err(e) => panic!("starting the FTP container: {e:?}"),
        }
    }
}

/// Docker's two wordings for a host port that is already taken.
fn is_port_clash(error: &str) -> bool {
    error.contains("address already in use") || error.contains("port is already allocated")
}

/// The container for a server on host port `control`, with its passive ports
/// right after it. The control port is mapped to a known host port as well; a
/// randomly assigned one is not reported until Docker finishes publishing,
/// which can be after `start` returns, since nothing here waits on a log line.
fn ftp_request(control: u16) -> ContainerRequest<GenericImage> {
    let pasv = control + 1;
    let mut request = GenericImage::new("delfer/alpine-ftp-server", "latest")
        .with_wait_for(WaitFor::Nothing)
        .with_mapped_port(control, 21.tcp())
        .with_env_var("USERS", format!("{USER}|{PASSWORD}|/home/{USER}"))
        // The config file must come first: vsftpd applies its arguments in
        // order, so a later file would undo `background=NO` and the rest.
        .with_cmd([
            "vsftpd".to_string(),
            "/etc/vsftpd/vsftpd.conf".to_string(),
            "-obackground=NO".to_string(),
            "-ochroot_local_user=YES".to_string(),
            "-oallow_writeable_chroot=YES".to_string(),
            "-opasv_address=127.0.0.1".to_string(),
            format!("-opasv_min_port={pasv}"),
            format!("-opasv_max_port={}", pasv + PASV_PORTS - 1),
        ]);
    for port in pasv..pasv + PASV_PORTS {
        request = request.with_mapped_port(port, port.tcp());
    }
    request
}

/// Wait until the server accepts a login: the port opens before vsftpd is
/// ready to authenticate.
fn wait_for_login(host: &str, port: u16) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match Ftp::connect(host, port, USER, PASSWORD, true) {
            Ok(_) => return,
            Err(e) if Instant::now() >= deadline => {
                panic!("FTP server never accepted a login: {e:#}")
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// The first port of `count` consecutive ports that are free on the host,
/// searched from a base that differs per process and advances per call.
fn free_port_range(count: u16) -> u16 {
    const LOW: u16 = 30000;
    const SPAN: u16 = 20000;
    let start = (std::process::id() % 1000) as u16 * count;
    loop {
        let offset = NEXT_PASV.fetch_add(count, Ordering::Relaxed);
        let base = LOW + (start.wrapping_add(offset) % (SPAN - count));
        // Docker binds all interfaces, so check those, not only loopback.
        let free = (base..base + count).all(|p| TcpListener::bind(("0.0.0.0", p)).is_ok());
        if free {
            return base;
        }
    }
}
