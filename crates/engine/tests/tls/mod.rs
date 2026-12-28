use std::fs;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::Duration;

const OPENSSL: &str = "/usr/bin/openssl";
const CONFIG: &str = "[req]\ndistinguished_name = dn\nprompt = no\n[dn]\nCN = Tern test\n[ca]\nbasicConstraints = critical,CA:TRUE\nkeyUsage = critical,keyCertSign\nsubjectKeyIdentifier = hash\n[server]\nsubjectAltName = DNS:localhost,IP:127.0.0.1\nextendedKeyUsage = serverAuth\n[client]\nextendedKeyUsage = clientAuth\n";

pub struct Server {
    child: Child,
    pub port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    pub fn url(&self) -> String {
        format!("https://localhost:{}/ok", self.port)
    }
}

pub fn openssl(dir: &Path, args: &str) {
    let output = Command::new(OPENSSL)
        .current_dir(dir)
        .args(args.split(' '))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

pub fn certificates(dir: &Path) -> PathBuf {
    fs::write(dir.join("c.cnf"), CONFIG).unwrap();
    openssl(
        dir,
        "req -x509 -newkey rsa:2048 -nodes -days 30 -config c.cnf -extensions ca -keyout ca.key -out ca.pem",
    );
    for name in ["server", "client"] {
        openssl(
            dir,
            &format!(
                "req -newkey rsa:2048 -nodes -config c.cnf -subj /CN={name} -keyout {name}.key -out {name}.csr"
            ),
        );
        openssl(
            dir,
            &format!(
                "x509 -req -days 30 -in {name}.csr -CA ca.pem -CAkey ca.key -CAcreateserial -extfile c.cnf -extensions {name} -out {name}.pem"
            ),
        );
    }
    dir.join("ca.pem")
}

pub fn serve(dir: &Path, needs_certificate: bool) -> Server {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    fs::write(
        dir.join("ok"),
        "HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n",
    )
    .unwrap();
    let mut command = Command::new(OPENSSL);
    command
        .current_dir(dir)
        .args(["s_server", "-quiet", "-HTTP", "-cert", "server.pem"])
        .args(["-key", "server.key", "-accept", &port.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if needs_certificate {
        command.args(["-CAfile", "ca.pem", "-Verify", "1"]);
    }
    let server = Server {
        child: command.spawn().unwrap(),
        port,
    };
    for _ in 0..200 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return server;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("the TLS server did not start");
}
