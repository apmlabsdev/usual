//! "It never connects to the internet" stays true only if nothing in the program can connect.
use std::process::Command;

const BANNED_CRATES: &[&str] = &[
    "reqwest", "hyper", "ureq", "curl", "tokio", "async-std", "socket2", "mio", "rustls", "native-tls",
    "openssl", "tungstenite", "quinn", "h2", "isahc", "attohttpc", "minreq",
];
const BANNED_DLLS: &[&str] = &["ws2_32.dll", "wsock32.dll", "winhttp.dll", "wininet.dll", "urlmon.dll", "mswsock.dll", "webio.dll"];

#[test]
fn no_networking_crates() {
    let out = Command::new(env!("CARGO")).args(["tree", "--edges", "normal", "--prefix", "none", "--format", "{p}", "--locked"])
        .current_dir(env!("CARGO_MANIFEST_DIR")).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8_lossy(&out.stdout);
    let names: Vec<&str> = text.lines().filter_map(|l| l.split(' ').next()).collect();
    assert!(names.contains(&"eframe"));
    for b in BANNED_CRATES {
        assert!(!names.contains(b), "{b} can connect to the internet");
    }
}

#[test]
fn no_networking_libraries_in_the_programs() {
    for exe in [env!("CARGO_BIN_EXE_usual"), env!("CARGO_BIN_EXE_usual-ctl")] {
        let mut bytes = std::fs::read(exe).unwrap();
        bytes.make_ascii_lowercase();
        // One char per byte would be slow to search; anything not ASCII cannot be part of a DLL name.
        bytes.iter_mut().filter(|b| !b.is_ascii()).for_each(|b| *b = 0);
        let text = String::from_utf8(bytes).unwrap();
        let has = |s: &str| text.contains(s);
        assert!(has("kernel32.dll"));
        for b in BANNED_DLLS {
            assert!(!has(b), "{exe} loads {b}");
        }
    }
}

#[test]
fn no_connecting_code_in_the_sources() {
    fn walk(d: &std::path::Path, f: &mut dyn FnMut(&std::path::Path, &str)) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() { walk(&e.path(), f) } else { f(&e.path(), &std::fs::read_to_string(e.path()).unwrap()) }
        }
    }
    let mut files = 0;
    walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut |p, text| {
        files += 1;
        for b in ["TcpStream", "TcpListener", "UdpSocket", "ToSocketAddrs", "WinHttp", "InternetOpen", "URLDownload", "WSAStartup"] {
            assert!(!text.contains(b), "{} mentions {b}", p.display());
        }
    });
    assert!(files > 10);
}
