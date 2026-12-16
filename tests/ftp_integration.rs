//! Requires Docker. Run with: cargo test --test ftp_integration -- --ignored
mod common;
use common::start_ftp;

use ferry::ftp::Ftp;

#[test]
#[ignore]
fn connect_list_upload_download() {
    let (host, port, _c) = start_ftp();
    let mut ftp = Ftp::connect(&host, port, "test", "testpw", true).unwrap();
    ftp.upload_bytes("/hello.txt", b"hello\n").unwrap();
    let listed = ftp.list("/").unwrap();
    assert!(listed.iter().any(|e| e.name == "hello.txt"));
    let bytes = ftp.download("/hello.txt").unwrap();
    assert_eq!(bytes, b"hello\n");
}
