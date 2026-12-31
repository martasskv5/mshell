//! Lets a new device take its packages from another one in the same network, instead of the internet.
//!
//! `serve` offers the cache of pacman, and a repository with what was built here from the AUR. The new device
//! asks it first for each package, and then the mirrors as always. Packages of the repositories are signed. Those
//! from the AUR are not, but their repository has their checksums, and the code in the address is its own.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};

use crate::packages::{sudo, write_as_root};

const PORT: u16 = 8000;
const CODE_LENGTH: usize = 16;
const PACMAN_CACHE: &str = "/var/cache/pacman/pkg";
const CONFIG: &str = "/etc/pacman.conf";
/// Of the repository, and the end of each address that this adds to the configuration of pacman.
const NAME: &str = "mshell";
/// Beside the cache of pacman, so that its own user gets there.
const PLACE: &str = "/var/cache/pacman/mshell-source";
const MARK: &str = "# Only during `mshell bootstrap --from`";

pub const USAGE: &str = "\
  serve [<address>[:<port>]]  Offer the packages of this device, also those built from the AUR, to a new one in
                              the same network, until Ctrl+C. It says how to start bootstrap there";

pub fn serve(args: &[&str]) -> Result<()> {
    let address = match args {
        [] => SocketAddr::new(own_address()?, PORT),
        ["-h" | "--help"] => {
            println!("{USAGE}");
            return Ok(());
        }
        [address] => address
            .parse()
            .or_else(|_| address.parse().map(|ip| SocketAddr::new(ip, PORT)))
            .with_context(|| format!("`{address}` is no address of this device"))?,
        _ => bail!("too many arguments\n{USAGE}"),
    };
    // Before the slow part, because it can be taken.
    let listener = TcpListener::bind(address).with_context(|| address.to_string())?;
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(".cache")))
        .context("no home folder")?;
    let (built, not_built) = built_packages(&cache.join("yay"))?;
    if !not_built.is_empty() {
        println!("Not in the cache of yay: {}", not_built.join(" "));
    }
    println!("Collecting {} packages of the AUR...", built.len());
    let folder = cache.join("mshell/serve");
    let database = make_repository(&folder, &built)?;
    let code = checksum(&database)?;
    let code = &code[..CODE_LENGTH];
    let mut files: HashMap<_, _> = built
        .into_iter()
        .filter_map(|path| Some((path.file_name()?.to_str()?.to_owned(), path)))
        .collect();
    files.insert(format!("{NAME}.db"), database);
    let files = Arc::new(files);

    println!("\nOn the new device:\n\n  ~/.cargo/bin/mshell bootstrap --from {address}/{code}\n");
    println!(
        "The firewall here must let it in at port {}. Ctrl+C ends this.",
        address.port()
    );
    for stream in listener.incoming().flatten() {
        let files = Arc::clone(&files);
        thread::spawn(move || {
            // The other side can go away at any time.
            drop(answer(&stream, |name| find(&files, name)));
        });
    }
    Ok(())
}

/// The one that others in the network see. Nothing is sent.
fn own_address() -> Result<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket
        .connect("1.1.1.1:53")
        .context("no network; name the address to use")?;
    Ok(socket.local_addr()?.ip())
}

/// As they are installed, and the names of those whose file is gone.
fn built_packages(yay: &Path) -> Result<(Vec<PathBuf>, Vec<String>)> {
    // It fails if there are none.
    let output = Command::new("pacman").arg("-Qm").output()?;
    let folders = fs::read_dir(yay).into_iter().flatten().flatten();
    let files: Vec<_> = folders
        .filter_map(|folder| fs::read_dir(folder.path()).ok())
        .flatten()
        .flatten()
        .map(|file| file.path())
        .collect();
    let (mut built, mut not_built) = (vec![], vec![]);
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let Some((name, version)) = line.split_once(' ') else {
            continue;
        };
        let start = format!("{name}-{version}-");
        let is_it = |path: &&PathBuf| {
            path.file_name()
                .and_then(|file| file.to_str())
                .is_some_and(|file| file.starts_with(&start) && is_package(file))
        };
        match files.iter().find(is_it) {
            Some(path) => built.push(path.clone()),
            None => not_built.push(name.to_owned()),
        }
    }
    Ok((built, not_built))
}

fn is_package(file: &str) -> bool {
    file.contains(".pkg.tar.") && !file.ends_with(".sig") && !file.ends_with(".part")
}

fn make_repository(folder: &Path, packages: &[PathBuf]) -> Result<PathBuf> {
    if folder.exists() {
        fs::remove_dir_all(folder)?;
    }
    fs::create_dir_all(folder)?;
    let archive = folder.join(format!("{NAME}.db.tar.gz"));
    let output = Command::new("repo-add")
        .arg("-q")
        .arg(&archive)
        .args(packages)
        .output()
        .context("cannot start repo-add")?;
    ensure!(
        output.status.success() && archive.exists(),
        "repo-add failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(archive)
}

fn checksum(file: &Path) -> Result<String> {
    let output = Command::new("sha256sum").arg("--").arg(file).output()?;
    let text = String::from_utf8(output.stdout)?;
    let sum = text.split_whitespace().next().unwrap_or_default();
    ensure!(
        output.status.success() && sum.len() == 64,
        "sha256sum failed"
    );
    Ok(sum.to_owned())
}

/// Only packages, by their bare name.
fn find(files: &HashMap<String, PathBuf>, name: &str) -> Option<PathBuf> {
    if let Some(path) = files.get(name) {
        return Some(path.clone());
    }
    let package = name.strip_suffix(".sig").unwrap_or(name);
    let path = Path::new(PACMAN_CACHE).join(name);
    (!name.contains('/') && is_package(package) && path.is_file()).then_some(path)
}

/// As much of HTTP as pacman and curl need.
fn answer(stream: &TcpStream, find: impl Fn(&str) -> Option<PathBuf>) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut lines = BufReader::new(io::Read::take(stream, 16 * 1024)).lines();
    let request = lines.next().transpose()?.unwrap_or_default();
    // All of it, or the other side may see its connection reset.
    for line in lines {
        if line?.is_empty() {
            break;
        }
    }
    let mut stream = stream;
    let name = request
        .strip_prefix(&format!("GET /{NAME}/"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(decode);
    let file = name.as_deref().and_then(&find).map(File::open);
    let Some(Ok(mut file)) = file else {
        if let Some(name) = name.filter(|name| is_package(name)) {
            println!("not here: {name}");
        }
        return stream.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    };
    let length = file.metadata()?.len();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
    )?;
    io::copy(&mut file, &mut stream)?;
    if let Some(name) = name.filter(|name| is_package(name)) {
        println!("sent: {name}");
    }
    Ok(())
}

/// Some versions have a colon, which can come as `%3A`.
fn decode(text: &str) -> Option<String> {
    let mut parts = text.split('%');
    let mut bytes = parts.next()?.as_bytes().to_vec();
    for part in parts {
        bytes.push(u8::from_str_radix(part.get(..2)?, 16).ok()?);
        bytes.extend(&part.as_bytes()[2..]);
    }
    String::from_utf8(bytes).ok()
}

/// Another device, as `serve` there names it.
#[derive(Debug, PartialEq)]
pub struct Source {
    url: String,
    code: String,
}

impl Source {
    pub fn parse(text: &str) -> Result<Self> {
        let parts = text.split_once('/').filter(|(address, code)| {
            address.parse::<SocketAddr>().is_ok()
                && code.len() >= CODE_LENGTH
                && code.bytes().all(|byte| byte.is_ascii_hexdigit())
        });
        let (address, code) = parts.with_context(|| {
            format!("`{text}` is not what `mshell serve` says: <address>:<port>/<code>")
        })?;
        Ok(Self {
            url: format!("http://{address}/{NAME}"),
            code: code.to_ascii_lowercase(),
        })
    }

    /// Gets its repository.
    pub fn fetch(&self) -> Result<()> {
        let output = Command::new("mktemp").output()?;
        let file = String::from_utf8(output.stdout)?;
        let file = file.trim();
        ensure!(!file.is_empty(), "no temporary file");
        let result = self.fetch_to(file);
        fs::remove_file(file)?;
        result
    }

    fn fetch_to(&self, file: &str) -> Result<()> {
        let url = format!("{}/{NAME}.db", self.url);
        println!("=== curl {url}");
        let status = Command::new("curl")
            .args(["-fsS", "--connect-timeout", "10", "-o", file, &url])
            .status()?;
        ensure!(
            status.success(),
            "cannot reach the other device; does `mshell serve` run there, and does its firewall allow it?"
        );
        ensure!(
            checksum(Path::new(file))?.starts_with(&self.code),
            "the code is wrong, or this is not the device it belongs to"
        );
        let to = format!("{PLACE}/{NAME}.db");
        sudo(&["install", "-Dm644", "--", file, &to])
    }

    /// Again after each change of the repositories, which would lack it.
    pub fn use_it(&self) -> Result<()> {
        let now = fs::read_to_string(CONFIG)?;
        let new = with(&without(&now), &self.url);
        if new != now {
            write_as_root(CONFIG, &new, false)?;
        }
        sudo(&["pacman", "-Sy"])
    }
}

/// Also what a run that was interrupted has left.
pub fn stop_using() -> Result<()> {
    let now = fs::read_to_string(CONFIG)?;
    let new = without(&now);
    if new != now {
        write_as_root(CONFIG, &new, false)?;
    }
    if Path::new(PLACE).exists() {
        let database = format!("/var/lib/pacman/sync/{NAME}.db");
        sudo(&["rm", "-rf", "--", PLACE, &database])?;
    }
    Ok(())
}

fn with(config: &str, url: &str) -> String {
    let mut new = String::new();
    for line in config.split_inclusive('\n') {
        new += line;
        if is_header(line) && line.trim() != "[options]" {
            new += &format!("CacheServer = {url}\n");
        }
    }
    // Never: its packages have no signatures, but pacman still compares the checksums.
    new + &format!(
        "{MARK}\n[{NAME}]\nSigLevel = Never\nCacheServer = {url}\nServer = file://{PLACE}\n"
    )
}

fn without(config: &str) -> String {
    let (mut new, mut is_own) = (String::new(), false);
    for line in config.split_inclusive('\n') {
        if line.trim() == MARK {
            is_own = true;
        } else if is_header(line) && line.trim() != format!("[{NAME}]") {
            is_own = false;
        }
        let is_added = line.starts_with("CacheServer = ") && line.ends_with(&format!("/{NAME}\n"));
        // An empty line belongs to what was added after it.
        if line.trim().is_empty() || !is_own && !is_added {
            new += line;
        }
    }
    new
}

fn is_header(line: &str) -> bool {
    line.trim().starts_with('[')
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    #[test]
    fn the_configuration_comes_back() {
        let config = "[options]\nSigLevel = Required\n\n[core] \nInclude = /mirrors\n#[testing]\n\
            [mine]\nCacheServer = http://nas/arch\nServer = http://nas\n";
        let url = "http://10.0.0.1:8000/mshell";
        let new = with(config, url);
        assert!(new.starts_with("[options]\nSigLevel = Required\n\n[core] \nCacheServer = http://10.0.0.1:8000/mshell\nInclude"));
        // Two repositories and its own.
        assert_eq!(new.matches(url).count(), 3);
        assert_eq!(without(&new), config);
        // Something else is added while it is in use.
        let more = "\n[multilib]\nInclude = /mirrors\n";
        assert_eq!(without(&(new + more)), format!("{config}{more}"));
        assert_eq!(without(config), config);
    }

    #[test]
    fn a_source_needs_its_code() {
        let source = Source::parse("10.0.0.1:8000/0123456789ABCDEF").unwrap();
        assert_eq!(source.url, "http://10.0.0.1:8000/mshell");
        assert_eq!(source.code, "0123456789abcdef");
        for wrong in [
            "10.0.0.1:8000",
            "10.0.0.1:8000/0123",
            "10.0.0.1/0123456789abcdef",
            "10.0.0.1:8000/0123456789abcdeg",
        ] {
            assert!(Source::parse(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn only_packages_are_served() {
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("a-1:2-1-any.pkg.tar.zst");
        fs::write(&package, "content").unwrap();
        let files = HashMap::from([("a-1:2-1-any.pkg.tar.zst".to_owned(), package)]);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let requests = [
            ("GET /mshell/a-1%3A2-1-any.pkg.tar.zst", "200", "content"),
            ("GET /mshell/a-1:2-1-any.pkg.tar.zst", "200", "content"),
            ("GET /mshell/b-1-1-any.pkg.tar.zst", "404", ""),
            ("GET /mshell/../../../../etc/passwd", "404", ""),
            ("GET /mshell/%2Fetc%2Fpasswd", "404", ""),
            ("GET /mshell/%", "404", ""),
            ("GET /", "404", ""),
        ];
        let count = requests.len();
        let server = thread::spawn(move || {
            for stream in listener.incoming().take(count) {
                answer(&stream.unwrap(), |name| find(&files, name)).unwrap();
            }
        });
        for (request, code, content) in requests {
            let mut stream = TcpStream::connect(address).unwrap();
            write!(stream, "{request} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
            let mut text = String::new();
            stream.read_to_string(&mut text).unwrap();
            assert!(text.starts_with(&format!("HTTP/1.1 {code}")), "{request}");
            assert!(text.ends_with(&format!("\r\n\r\n{content}")), "{request}");
        }
        server.join().unwrap();
    }
}
