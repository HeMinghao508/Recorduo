//! The application transport is HTTPS-only. Exercise the production receiver
//! over a real, isolated socket without changing WinHTTP, trust or model pins.
use super::*;
use std::{
    io,
    net::{Ipv4Addr, TcpListener, TcpStream},
    thread,
};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Transfer {
    Disconnect,
    Cancel,
    BadHash,
    Complete,
}

fn transfer(home: &Path, fixture: &Path, mode: Transfer) -> Result<()> {
    let token = Cancel::default();
    let timeout = Some(Duration::from_secs(10));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let mut client =
        TcpStream::connect_timeout(&listener.local_addr().unwrap(), timeout.unwrap()).unwrap();
    let (mut peer, addr) = listener.accept().unwrap();
    drop(listener);
    // Never serve a third party, even one running on the same machine.
    assert_eq!(addr, client.local_addr().unwrap());
    assert_eq!(peer.local_addr().unwrap(), client.peer_addr().unwrap());
    for stream in [&client, &peer] {
        stream.set_read_timeout(timeout).unwrap();
        stream.set_write_timeout(timeout).unwrap();
    }
    const GET: &[u8] = b"GET /fixture HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        TINY.bytes()
    );
    let bytes = match mode {
        Transfer::Disconnect => TINY.bytes() / 4,
        Transfer::Cancel => TINY.bytes().div_ceil(3),
        _ => TINY.bytes(),
    };
    thread::scope(|scope| {
        let header = reply.as_bytes();
        let server = scope.spawn(move || {
            let mut request = [0; GET.len()];
            peer.read_exact(&mut request).unwrap();
            assert_eq!(request, GET);
            peer.write_all(header).unwrap();
            let mut file = File::open(fixture).unwrap();
            let mut remaining = bytes;
            if mode == Transfer::BadHash {
                let mut byte = [0u8];
                file.read_exact(&mut byte).unwrap();
                peer.write_all(&[byte[0] ^ 1]).unwrap();
                remaining -= 1;
            }
            assert_eq!(
                io::copy(&mut file.take(remaining), &mut peer).unwrap(),
                remaining
            );
            // Dropping this socket after a short body produces a real early EOF.
        });
        let mut events = Vec::new();
        let result = TINY.receive(
            home,
            &token,
            |p| {
                assert!((0.0..=1.0).contains(&p));
                assert!(events.last().is_none_or(|&previous| previous < p));
                events.push(p);
                if mode == Transfer::Cancel && p >= 0.33 {
                    token.cancel();
                }
            },
            IDLE,
            || {
                client.write_all(GET).unwrap();
                let mut response = vec![0; header.len()];
                client.read_exact(&mut response).unwrap();
                assert_eq!(response, header);
                Ok(client)
            },
        );
        server.join().unwrap();
        let last = match mode {
            Transfer::Disconnect => 0.24,
            Transfer::Cancel => 0.33,
            Transfer::BadHash => 0.99,
            Transfer::Complete => 1.0,
        };
        assert_eq!(events.last(), Some(&last));
        assert_eq!(events.len(), (last * 100.).round() as usize);
        println!(
            "{mode:?}: {bytes} bytes, {} progress events, final {last}, {result:?}",
            events.len()
        );
        result
    })
}

#[test]
#[ignore = "Loopback only. Requires the pinned Tiny fixture in a new isolated TEMP directory"]
fn interrupted_http_body_cancel_bad_hash_and_verified_retry() {
    let home = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap());
    assert_eq!(
        home.canonicalize().unwrap(),
        std::env::temp_dir().canonicalize().unwrap()
    );
    let fixture = home.join("local-whisper.bin");
    assert_eq!(fixture.metadata().unwrap().len(), TINY.bytes());
    let path = TINY.path(&home);
    let folder = path.parent().unwrap();
    fs::create_dir(folder).unwrap();
    let prior = b"existing incomplete cache";
    fs::write(&path, prior).unwrap();
    for (mode, message) in [
        (Transfer::Disconnect, "Tiny 模型校验失败"),
        (Transfer::Cancel, "语音任务已取消"),
        (Transfer::BadHash, "Tiny 模型校验失败"),
    ] {
        assert_eq!(transfer(&home, &fixture, mode).unwrap_err(), message);
        assert_eq!(fs::read(&path).unwrap(), prior);
        assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
    }
    transfer(&home, &fixture, Transfer::Complete).unwrap();
    assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
    let token = Cancel::default();
    assert!(TINY.installed(&home, &token).unwrap());
    TINY.receive::<io::Empty>(
        &home,
        &token,
        |_| panic!("cached install reported a download"),
        IDLE,
        || panic!("cached install opened a connection"),
    )
    .unwrap();
}
