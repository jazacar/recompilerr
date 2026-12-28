use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{sleep, timeout};

pub const USERNAME: &str = "sample-user";
pub const PASSWORD: &str = "sample-webdav-password";
/// A larger file is not kept in memory: only its size is
const MAX_KEPT_BYTES: usize = 64 << 20;
const BLOCK: usize = 64 << 10;
/// Where the paths of the folders for the parts of an upload start here. In Nextcloud they are not in
/// the files of the account, and have another address. The faults and the requests of these paths have
/// their own methods, such as `parts:PUT`.
pub const UPLOADS: &str = "@uploads";

/// The servers differ in what they answer to the same request. Measured on Nextcloud 35, Apache
/// httpd 2.4 with mod_dav and `rclone serve webdav`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    Nextcloud,
    ModDav,
    Rclone,
}

impl Flavor {
    pub const ALL: [Self; 3] = [Self::Nextcloud, Self::ModDav, Self::Rclone];
}

/// Something that goes wrong in a request. Faults with a number of bytes are about its content.
#[derive(Debug, Clone, Copy)]
pub enum Fault {
    /// Answers this at once and does nothing
    Refuse(u16),
    /// Answers 207 with this text
    List(&'static str),
    /// Does the work, but answers this
    AnswerAfterWork(u16),
    /// Does the work and closes the connection without an answer
    LoseAnswer,
    /// Answers 504, as a proxy that does not wait, and does the work some time later
    WorkLater(Duration),
    /// `WorkLater`, after an upload that takes the first of these times
    SlowUploadAndWorkLater(Duration, Duration),
    /// Takes this long to do the work, also if the client leaves, and then answers. While Nextcloud
    /// moves a file to its trash, it answers 423 to another deletion of it.
    AnswerLate(Duration),
    /// Does the work and answers, and this time later another client replaces the destination with
    /// this text. Apache looks at the destination and then moves the file, so two moves at once can
    /// both work, also with `Overwrite: F`.
    ReplaceLater(Duration, &'static str),
    /// Closes the connection after these bytes
    Cut(usize),
    /// Stops after these bytes, with the connection open
    Freeze(usize),
    /// Reads nothing of an upload for this long after these bytes, as while the disk is busy
    Pause(usize, Duration),
    /// Keeps only these bytes of an upload, and says that all is right
    Truncate(usize),
}

#[derive(Debug, Clone)]
enum Content {
    Bytes(Arc<Vec<u8>>),
    /// So many zeros
    Zeros(usize),
}

impl Content {
    fn len(&self) -> usize {
        match self {
            Self::Bytes(bytes) => bytes.len(),
            Self::Zeros(len) => *len,
        }
    }

    fn block(&self, start: usize, end: usize) -> Vec<u8> {
        match self {
            Self::Bytes(bytes) => bytes[start..end].to_vec(),
            Self::Zeros(_) => vec![0; end - start],
        }
    }
}

#[derive(Debug, Clone)]
enum Node {
    Folder,
    File { content: Content, etag: String, modified: DateTime<Utc> },
}

/// Paths without the final slash, below the address of the account. The account itself is not here.
type Disk = Arc<Mutex<BTreeMap<String, Node>>>;

#[derive(Default)]
struct State {
    faults: VecDeque<(&'static str, Fault)>,
    requests: Vec<String>,
    /// Folder of the user, which can only be read
    protected: Option<&'static str>,
    /// The requests that could change it
    violations: Vec<String>,
    /// Paths that were deleted without skipping the trash. Only Nextcloud has one
    trash: Vec<String>,
    has_no_ranges: bool,
    has_no_etags: bool,
    has_no_dates: bool,
    is_rejecting_everyone: bool,
    /// The files that Nextcloud is moving to its trash
    locked: Vec<String>,
    /// Methods that never work, with their answer
    refusals: BTreeMap<&'static str, u16>,
    /// A folder that cannot be read, with the answer of the server
    refused_folder: Option<(&'static str, u16)>,
    /// Used and available bytes, as text
    quota: Option<(&'static str, &'static str)>,
    /// A larger upload gets a 413, without reading its content
    upload_limit: Option<usize>,
    /// What a server without parts answers to who asks for them. The addresses of some look like the ones
    /// of Nextcloud, as in ownCloud Infinite Scale
    refusal_of_parts: Option<u16>,
}

/// A WebDAV server in memory, which can also fail on purpose.
#[derive(Clone)]
pub struct FakeWebdavServer {
    pub url: String,
    flavor: Flavor,
    disk: Arc<Mutex<Disk>>,
    state: Arc<Mutex<State>>,
}

struct Request {
    method: String,
    /// Without the address of the account, and decoded
    path: String,
    has_final_slash: bool,
    headers: BTreeMap<String, String>,
}

impl Request {
    fn is_about_parts(&self) -> bool {
        self.path.starts_with(UPLOADS)
    }

    /// The name of the method for the tests.
    fn label(&self) -> String {
        if self.is_about_parts() { format!("parts:{}", self.method) } else { self.method.clone() }
    }
}

struct Answer {
    status: u16,
    headers: Vec<(&'static str, String)>,
    content: Content,
    /// The part of `content` to send
    range: (usize, usize),
}

impl Answer {
    fn new(status: u16) -> Self {
        Self::with_text(status, String::new())
    }

    fn with_text(status: u16, text: String) -> Self {
        let range = (0, text.len());
        Self { status, headers: vec![], content: Content::Bytes(Arc::new(text.into_bytes())), range }
    }
}

impl FakeWebdavServer {
    pub async fn start(flavor: Flavor) -> Self {
        Self::start_with_disk(flavor, Disk::default()).await
    }

    /// Another server, with another address, for the same files.
    pub async fn start_for_same_files(&self) -> Self {
        let disk = Arc::clone(&self.disk.lock().unwrap());
        Self::start_with_disk(self.flavor, disk).await
    }

    async fn start_with_disk(flavor: Flavor, disk: Disk) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let folder = match flavor {
            Flavor::Nextcloud => "/remote.php/dav/files/sample%20user/",
            Flavor::ModDav => "/dav/",
            Flavor::Rclone => "/",
        };
        let server = Self {
            url: format!("http://{}{folder}", listener.local_addr().unwrap()),
            flavor,
            disk: Arc::new(Mutex::new(disk)),
            state: Arc::default(),
        };
        let connections = server.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let server = connections.clone();
                tokio::spawn(async move { server.serve(stream).await });
            }
        });
        server
    }

    /// The next request with this method goes wrong. Several faults are used in order.
    pub fn fail_next(&self, method: &'static str, fault: Fault) {
        self.state().faults.push_back((method, fault));
    }

    /// As a server without permission for this method, or a proxy that breaks it. A web page answers
    /// 200 or 405 to `PROPFIND`.
    pub fn always_refuse(&self, method: &'static str, status: u16) {
        self.state().refusals.insert(method, status);
    }

    /// Only when it is listed, while the rest of the account works.
    pub fn refuse_folder(&self, folder: &'static str, status: u16) {
        self.state().refused_folder = Some((folder, status));
    }

    pub fn set_quota(&self, used_bytes: &'static str, available_bytes: &'static str) {
        self.state().quota = Some((used_bytes, available_bytes));
    }

    pub fn set_upload_limit(&self, bytes: Option<usize>) {
        self.state().upload_limit = bytes;
    }

    pub fn disable_parts(&self, status: u16) {
        self.state().refusal_of_parts = Some(status);
    }

    pub fn disable_ranges(&self) {
        self.state().has_no_ranges = true;
    }

    /// Only in the answers to GET, as for the dates.
    pub fn disable_etags(&self) {
        self.state().has_no_etags = true;
    }

    pub fn disable_dates(&self) {
        self.state().has_no_dates = true;
    }

    pub fn reject_everyone(&self) {
        self.state().is_rejecting_everyone = true;
    }

    /// The address stays, but with an empty folder, as when a disk is not mounted.
    pub fn unmount(&self) {
        *self.disk.lock().unwrap() = Disk::default();
    }

    /// Creates or replaces a file, with the folders above it.
    pub fn write(&self, path: &str, content: &[u8]) {
        self.write_dated(path, content, Utc::now());
    }

    pub fn write_dated(&self, path: &str, content: &[u8], modified: DateTime<Utc>) {
        self.add(path, Content::Bytes(Arc::new(content.to_vec())), modified);
    }

    pub fn write_zeros(&self, path: &str, len: usize) {
        self.add(path, Content::Zeros(len), Utc::now());
    }

    fn add(&self, path: &str, content: Content, modified: DateTime<Utc>) {
        let disk = self.disk();
        let mut disk = disk.lock().unwrap();
        for (i, _) in path.match_indices('/') {
            disk.insert(path[..i].to_string(), Node::Folder);
        }
        disk.insert(path.to_string(), Node::File { content, etag: self.new_etag(), modified });
    }

    pub fn create_folder(&self, path: &str) {
        self.disk().lock().unwrap().insert(path.to_string(), Node::Folder);
    }

    pub fn remove(&self, path: &str) {
        self.disk().lock().unwrap().remove(path);
    }

    pub fn read(&self, path: &str) -> Option<Vec<u8>> {
        match self.disk().lock().unwrap().get(path)? {
            Node::File { content, .. } => Some(content.block(0, content.len())),
            Node::Folder => None,
        }
    }

    pub fn has_folder(&self, path: &str) -> bool {
        matches!(self.disk().lock().unwrap().get(path), Some(Node::Folder))
    }

    /// The paths of the files and the folders.
    pub fn paths(&self) -> Vec<String> {
        self.disk().lock().unwrap().keys().cloned().collect()
    }

    /// The paths of the files, without the folders.
    pub fn files(&self) -> Vec<String> {
        let disk = self.disk();
        let disk = disk.lock().unwrap();
        let files = disk.iter().filter(|(_, node)| matches!(node, Node::File { .. }));
        files.map(|(path, _)| path.clone()).collect()
    }

    /// The files that the server of Recompilerr stored, without the one with the ID of the storage.
    pub fn stored_files(&self) -> Vec<String> {
        let mut files = self.files();
        files.retain(|file| file.starts_with("Recompilerr/") && !file.ends_with("/.recompilerr/storage-id"));
        files
    }

    /// From now, `violations` has every request that could change something in this folder.
    pub fn protect(&self, folder: &'static str) {
        self.state().protected = Some(folder);
    }

    pub fn violations(&self) -> Vec<String> {
        self.state().violations.clone()
    }

    /// The requests since the last call, as `METHOD path`.
    pub fn take_requests(&self) -> Vec<String> {
        std::mem::take(&mut self.state().requests)
    }

    pub fn trash(&self) -> Vec<String> {
        self.state().trash.clone()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn disk(&self) -> Disk {
        Arc::clone(&self.disk.lock().unwrap())
    }

    fn new_etag(&self) -> String {
        let etag = format!("\"{}\"", uuid::Uuid::new_v4().simple());
        // The one of Apache is weak while the file is recent
        if self.flavor == Flavor::ModDav { format!("W/{etag}") } else { etag }
    }

    /// The path of the account in the address, without the final slash.
    fn account(&self) -> &str {
        let (_, rest) = self.url.split_once("://").unwrap();
        rest[rest.find('/').unwrap()..].trim_end_matches('/')
    }

    async fn serve(&self, mut stream: TcpStream) -> io::Result<()> {
        let mut buffer = Vec::new();
        while let Some(request) = self.read_head(&mut stream, &mut buffer).await? {
            let fault = {
                let mut state = self.state();
                state.requests.push(format!("{} {}", request.label(), request.path));
                if let Some(folder) = state.protected.filter(|folder| self.can_change(&request, folder)) {
                    state.violations.push(format!("{} {} ({folder})", request.method, request.path));
                }
                let next = state.faults.iter().position(|(method, _)| *method == request.label());
                let next = next.and_then(|i| state.faults.remove(i)).map(|(_, fault)| fault);
                let refused_folder = state.refused_folder.filter(|(folder, _)| {
                    request.method == "PROPFIND" && request.path.trim_matches('/') == *folder
                });
                let refusal = refused_folder.as_ref().map(|(_, status)| status);
                let refusal = refusal.or_else(|| state.refusals.get(request.label().as_str()));
                next.or(refusal.map(|status| Fault::Refuse(*status)))
            };
            let refusal = match fault {
                Some(Fault::Refuse(status)) => Some(status),
                _ if !self.is_authorized(&request) => Some(401),
                _ => self.is_too_large(&request).then_some(413),
            };
            if let Some(status) = refusal {
                // Without reading the content of the request, as the real ones do
                let answer = Answer {
                    headers: vec![("Connection", "close".into()), ("Location", self.url.clone())],
                    ..Answer::with_text(status, format!("<html>refused for {USERNAME}:{PASSWORD}</html>"))
                };
                self.send(&mut stream, &request, answer, None).await?;
                let _ = timeout(Duration::from_millis(300), async {
                    while stream.read(&mut [0; BLOCK]).await.is_ok_and(|len| len > 0) {}
                })
                .await;
                return Ok(());
            }
            if self.flavor == Flavor::Rclone && request.method == "PUT" {
                // It stays if the content never comes
                self.put(&request, Content::Bytes(Arc::default()));
            }
            let Some(content) = self.read_content(&mut stream, &mut buffer, &request, fault).await? else {
                return Ok(());
            };
            if let Some(Fault::WorkLater(delay) | Fault::SlowUploadAndWorkLater(_, delay)) = fault {
                self.send(&mut stream, &request, Answer::new(504), None).await?;
                let server = self.clone();
                tokio::spawn(async move {
                    sleep(delay).await;
                    server.work(&request, content);
                });
                continue;
            }
            let is_deletion = self.flavor == Flavor::Nextcloud && request.method == "DELETE";
            if is_deletion && self.state().locked.contains(&request.path) {
                self.send(&mut stream, &request, Answer::new(423), None).await?;
                continue;
            }
            if let Some(Fault::AnswerLate(delay)) = fault {
                if is_deletion {
                    self.state().locked.push(request.path.clone());
                }
                sleep(delay).await;
                self.state().locked.retain(|path| *path != request.path);
            }
            let mut answer = self.work(&request, content);
            match fault {
                Some(Fault::List(text)) => answer = Answer::with_text(207, text.to_string()),
                Some(Fault::AnswerAfterWork(status)) => answer = Answer::new(status),
                Some(Fault::LoseAnswer) => return Ok(()),
                Some(Fault::ReplaceLater(delay, text)) => {
                    let (server, target) = (self.clone(), self.destination_of(&request).unwrap());
                    tokio::spawn(async move {
                        sleep(delay).await;
                        server.write(&target, text.as_bytes());
                    });
                }
                _ => {}
            }
            if !self.send(&mut stream, &request, answer, fault).await? {
                return Ok(());
            }
        }
        Ok(())
    }

    fn can_change(&self, request: &Request, folder: &str) -> bool {
        let is_about = |path: &str| {
            let is_inside = |path: &str, folder: &str| {
                path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            };
            path.is_empty() || is_inside(path, folder) || is_inside(folder, path)
        };
        let only_reads = matches!(request.method.as_str(), "PROPFIND" | "GET" | "HEAD" | "COPY");
        let destination = request.headers.contains_key("destination").then(|| self.destination_of(request));
        (!only_reads && is_about(&request.path)) || destination.flatten().is_some_and(|path| is_about(&path))
    }

    async fn read_head(&self, stream: &mut TcpStream, buffer: &mut Vec<u8>) -> io::Result<Option<Request>> {
        let end = loop {
            if let Some(end) = buffer.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                break end;
            }
            if stream.read_buf(buffer).await? == 0 {
                return Ok(None);
            }
        };
        let head = String::from_utf8(buffer.drain(..end + 4).collect()).unwrap();
        let mut lines = head.trim_end().split("\r\n");
        let mut first = lines.next().unwrap().split(' ');
        let (method, target) = (first.next().unwrap(), first.next().unwrap());
        let headers = lines.map(|line| {
            let (name, value) = line.split_once(':').unwrap();
            (name.to_ascii_lowercase(), value.trim().to_string())
        });
        Ok(Some(Request {
            method: method.to_string(),
            path: self.path_of(target),
            has_final_slash: target.ends_with('/'),
            headers: headers.collect(),
        }))
    }

    /// The address of the folders for the parts of the uploads, in Nextcloud.
    fn uploads(&self) -> String {
        self.account().replace("/dav/files/", "/dav/uploads/")
    }

    fn path_of(&self, target: &str) -> String {
        if self.flavor == Flavor::Nextcloud {
            if let Some(path) = target.strip_prefix(&self.uploads()) {
                return format!("{UPLOADS}{path}").trim_end_matches('/').to_string();
            }
        }
        let path = target.strip_prefix(self.account()).expect("a path outside the account");
        let path = percent_decode_str(path).decode_utf8().unwrap();
        path.trim_matches('/').to_string()
    }

    fn is_authorized(&self, request: &Request) -> bool {
        // USERNAME:PASSWORD in Base64
        let expected = "Basic c2FtcGxlLXVzZXI6c2FtcGxlLXdlYmRhdi1wYXNzd29yZA==";
        let is_known = request.headers.get("authorization").is_some_and(|value| value == expected);
        is_known && !self.state().is_rejecting_everyone
    }

    fn is_too_large(&self, request: &Request) -> bool {
        let size = request.headers.get("content-length").and_then(|size| size.parse::<usize>().ok());
        let limit = self.state().upload_limit;
        request.method == "PUT" && limit.is_some_and(|limit| size.is_some_and(|size| size > limit))
    }

    /// `None` if the connection has to end.
    async fn read_content(
        &self,
        stream: &mut TcpStream,
        buffer: &mut Vec<u8>,
        request: &Request,
        fault: Option<Fault>,
    ) -> io::Result<Option<Content>> {
        assert!(!request.headers.contains_key("transfer-encoding"), "a content without its size");
        let size: usize = request.headers.get("content-length").map_or(0, |size| size.parse().unwrap());
        if let Some(Fault::SlowUploadAndWorkLater(duration, _)) = fault {
            // The client stops when the sockets are full, and goes on after this
            sleep(duration).await;
        }
        let mut kept: Vec<u8> = Vec::new();
        let mut received = buffer.len().min(size);
        kept.extend(buffer.drain(..received));
        let mut block = vec![0; BLOCK];
        let mut has_paused = false;
        while received < size {
            match fault {
                Some(Fault::Pause(limit, duration)) if received >= limit && !has_paused => {
                    has_paused = true;
                    sleep(duration).await;
                }
                Some(Fault::Cut(limit)) if received >= limit => return Ok(None),
                Some(Fault::Freeze(limit)) if received >= limit => {
                    sleep(Duration::from_secs(3600)).await;
                }
                _ => {}
            }
            let max = BLOCK.min(size - received);
            let len = stream.read(&mut block[..max]).await?;
            if len == 0 {
                if self.flavor == Flavor::Rclone && request.method == "PUT" {
                    // It only closes its file now, which appears again if it was deleted meanwhile
                    sleep(Duration::from_millis(20)).await;
                    self.put(request, Content::Bytes(Arc::default()));
                }
                return Ok(None);
            }
            received += len;
            if size <= MAX_KEPT_BYTES {
                kept.extend_from_slice(&block[..len]);
            }
        }
        if let Some(Fault::Truncate(len)) = fault {
            kept.truncate(len);
        }
        let is_kept = size <= MAX_KEPT_BYTES;
        Ok(Some(if is_kept { Content::Bytes(Arc::new(kept)) } else { Content::Zeros(size) }))
    }

    /// Whether the connection can go on.
    async fn send(
        &self,
        stream: &mut TcpStream,
        request: &Request,
        answer: Answer,
        fault: Option<Fault>,
    ) -> io::Result<bool> {
        let (start, end) = answer.range;
        let mut head = format!("HTTP/1.1 {} Status\r\nContent-Length: {}\r\n", answer.status, end - start);
        head += &format!("Date: {}\r\n", http_date(Utc::now()));
        for (name, value) in &answer.headers {
            head += &format!("{name}: {value}\r\n");
        }
        stream.write_all(format!("{head}\r\n").as_bytes()).await?;
        let mut position = start;
        while position < end && request.method != "HEAD" {
            let mut next = end.min(position + BLOCK);
            if let Some(Fault::Cut(limit) | Fault::Freeze(limit)) = fault {
                next = next.min(start + limit);
                if position == next {
                    if matches!(fault, Some(Fault::Freeze(_))) {
                        sleep(Duration::from_secs(3600)).await;
                    }
                    return Ok(false);
                }
            }
            stream.write_all(&answer.content.block(position, next)).await?;
            position = next;
        }
        Ok(true)
    }

    fn work(&self, request: &Request, content: Content) -> Answer {
        if request.is_about_parts() {
            return self.work_with_parts(request, content);
        }
        match request.method.as_str() {
            "GET" => self.get(request),
            "PUT" => self.put(request, content),
            "MKCOL" => self.mkcol(request),
            "MOVE" | "COPY" => self.transfer(request),
            "DELETE" => self.delete(request),
            "PROPFIND" => self.propfind(request),
            _ => Answer::new(405),
        }
    }

    /// Measured on Nextcloud 35, without a distributed cache.
    fn work_with_parts(&self, request: &Request, content: Content) -> Answer {
        let method = request.method.as_str();
        if let Some(status) = self.state().refusal_of_parts {
            return Answer::new(if method == "MKCOL" { status } else { 404 });
        }
        let name = request.path.strip_prefix("@uploads/").expect("the folder of all the uploads");
        if matches!(method, "MKCOL" | "PUT" | "MOVE") {
            assert!(request.headers.contains_key("oc-total-length"), "{method} without the total size");
            assert!(self.destination_of(request).is_some(), "{method} without a destination");
        }
        match (method, name.split_once('/')) {
            ("MKCOL", None) => {
                let disk = self.disk();
                let mut disk = disk.lock().unwrap();
                if disk.contains_key(&request.path) {
                    return Answer::new(405);
                }
                disk.insert(request.path.clone(), Node::Folder);
                Answer::new(201)
            }
            ("PUT", Some((_, part))) => {
                assert!(part.len() == 5 && (1..=10_000).contains(&part.parse::<u32>().unwrap()), "{part}");
                let target = self.destination_of(request).unwrap();
                if !has_parent(&self.disk().lock().unwrap(), &target) {
                    return Answer::new(404);
                }
                self.put(request, content)
            }
            ("MOVE", Some((_, ".file"))) => self.join_parts(request),
            ("DELETE", None) => self.delete(request),
            ("PROPFIND", Some(_)) => self.propfind(request),
            _ => Answer::new(405),
        }
    }

    fn join_parts(&self, request: &Request) -> Answer {
        let target = self.destination_of(request).unwrap();
        let folder = request.path.strip_suffix("/.file").unwrap();
        let disk = self.disk();
        let mut disk = disk.lock().unwrap();
        if !disk.contains_key(folder) {
            return Answer::new(404);
        }
        if !has_parent(&disk, &target) {
            return Answer::new(409);
        }
        if disk.contains_key(&target) {
            assert_eq!(request.headers["overwrite"], "F");
            return Answer::new(412);
        }
        let below = format!("{folder}/");
        let parts = disk.iter().filter(|(path, _)| path.starts_with(&below));
        let parts: Vec<_> = parts
            .filter_map(|(_, node)| match node {
                Node::File { content, .. } => Some(content.clone()),
                Node::Folder => None,
            })
            .collect();
        let size: usize = parts.iter().map(Content::len).sum();
        if request.headers["oc-total-length"] != size.to_string() {
            return Answer::new(400);
        }
        let content = if size <= MAX_KEPT_BYTES {
            Content::Bytes(Arc::new(parts.iter().flat_map(|part| part.block(0, part.len())).collect()))
        } else {
            Content::Zeros(size)
        };
        disk.retain(|path, _| path != folder && !path.starts_with(&below));
        disk.insert(target, Node::File { content, etag: self.new_etag(), modified: Utc::now() });
        Answer::new(201)
    }

    fn get(&self, request: &Request) -> Answer {
        let disk = self.disk();
        let disk = disk.lock().unwrap();
        let (content, etag, modified) = match disk.get(&request.path) {
            Some(Node::File { content, etag, modified }) => (content.clone(), etag, *modified),
            Some(Node::Folder) => return Answer::with_text(200, "<html>a page</html>".to_string()),
            None => return Answer::new(404),
        };
        let size = content.len();
        let mut headers = vec![];
        if !self.state().has_no_etags {
            // Apache removes the mark of a weak one when the file is no longer recent
            headers.push(("ETag", etag.trim_start_matches("W/").to_string()));
        }
        if !self.state().has_no_dates {
            headers.push(("Last-Modified", http_date(modified)));
        }
        let range = request.headers.get("range").filter(|_| !self.state().has_no_ranges);
        let Some(range) = range else {
            return Answer { status: 200, headers, content, range: (0, size) };
        };
        let (start, last) = range.strip_prefix("bytes=").unwrap().split_once('-').unwrap();
        let (start, last): (usize, usize) = (start.parse().unwrap(), last.parse().unwrap());
        if start >= size {
            return Answer::new(416);
        }
        let end = size.min(last + 1);
        let mut answer = Answer { status: 206, headers, content, range: (start, end) };
        answer.headers.push(("Content-Range", format!("bytes {start}-{}/{size}", end - 1)));
        answer
    }

    fn put(&self, request: &Request, content: Content) -> Answer {
        let disk = self.disk();
        let mut disk = disk.lock().unwrap();
        let is_reserved = request.path.ends_with(".part") || request.path.ends_with(".filepart");
        if is_reserved && self.flavor == Flavor::Nextcloud {
            return Answer::new(400);
        }
        if !has_parent(&disk, &request.path) {
            return Answer::new(if self.flavor == Flavor::Nextcloud { 404 } else { 409 });
        }
        let file = Node::File { content, etag: self.new_etag(), modified: Utc::now() };
        disk.insert(request.path.clone(), file);
        Answer::new(201)
    }

    fn mkcol(&self, request: &Request) -> Answer {
        let disk = self.disk();
        let mut disk = disk.lock().unwrap();
        if disk.contains_key(&request.path) {
            return Answer::new(if self.flavor == Flavor::Rclone { 201 } else { 405 });
        }
        if !has_parent(&disk, &request.path) {
            return Answer::new(409);
        }
        disk.insert(request.path.clone(), Node::Folder);
        Answer::new(201)
    }

    /// `None` if it is not a complete address of this server.
    fn destination_of(&self, request: &Request) -> Option<String> {
        let target = request.headers["destination"].strip_prefix(self.url.as_str())?;
        Some(self.path_of(&format!("{}/{target}", self.account())))
    }

    fn transfer(&self, request: &Request) -> Answer {
        let Some(target) = self.destination_of(request) else {
            return Answer::new(502);
        };
        let is_move = request.method == "MOVE";
        let disk = self.disk();
        let mut disk = disk.lock().unwrap();
        let Some(source) = disk.get(&request.path).cloned() else {
            return Answer::new(if is_move && self.flavor == Flavor::Rclone { 403 } else { 404 });
        };
        if !has_parent(&disk, &target) {
            return Answer::new(match self.flavor {
                Flavor::ModDav if is_move => 500,
                Flavor::Rclone if is_move => 403,
                _ => 409,
            });
        }
        if disk.contains_key(&target) {
            if request.headers.get("overwrite").is_some_and(|value| value == "F") {
                return Answer::new(412);
            }
            // As the standard says, with all that it contains
            let below = format!("{target}/");
            disk.retain(|path, _| *path != target && !path.starts_with(&below));
        }
        if is_move {
            disk.remove(&request.path);
        }
        disk.insert(target, source);
        Answer::new(201)
    }

    fn delete(&self, request: &Request) -> Answer {
        let disk = self.disk();
        let mut disk = disk.lock().unwrap();
        let is_folder = matches!(disk.get(&request.path), Some(Node::Folder));
        if is_folder && !request.has_final_slash && self.flavor == Flavor::ModDav {
            return Answer::new(301);
        }
        let skips_trash = request.headers.contains_key("x-nc-skip-trashbin");
        assert!(self.flavor == Flavor::Nextcloud || !skips_trash, "a header that is only of Nextcloud");
        let below = format!("{}/", request.path);
        let count = disk.len();
        disk.retain(|path, _| *path != request.path && !path.starts_with(&below));
        if disk.len() == count {
            return Answer::new(404);
        }
        if self.flavor == Flavor::Nextcloud && !skips_trash && !request.is_about_parts() {
            self.state().trash.push(request.path.clone());
        }
        Answer::new(204)
    }

    fn propfind(&self, request: &Request) -> Answer {
        let disk = self.disk();
        let disk = disk.lock().unwrap();
        let node = if request.path.is_empty() { Some(&Node::Folder) } else { disk.get(&request.path) };
        let Some(node) = node else { return Answer::new(404) };
        if matches!(node, Node::Folder) && !request.has_final_slash && self.flavor == Flavor::ModDav {
            return Answer::new(301);
        }
        let mut entries = self.describe(&request.path, node);
        if request.headers["depth"] == "1" {
            let children = disk.iter().filter(|(path, _)| match path.rsplit_once('/') {
                Some((parent, _)) => parent == request.path,
                None => request.path.is_empty(),
            });
            entries.extend(children.map(|(path, node)| self.describe(path, node)));
        }
        // Each server has its own prefix for the names of the protocol
        let answer = match self.flavor {
            Flavor::Nextcloud => format!(
                r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns">{entries}</d:multistatus>"#
            ),
            Flavor::ModDav => format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<D:multistatus xmlns:D=\"DAV:\" xmlns:ns0=\"DAV:\">\n{entries}</D:multistatus>\n"
            ),
            Flavor::Rclone => {
                format!(r#"<?xml version="1.0" encoding="UTF-8"?><D:multistatus xmlns:D="DAV:">{entries}</D:multistatus>"#)
            }
        };
        let mut answer = Answer::with_text(207, answer);
        answer.headers.push(("Content-Type", "application/xml; charset=utf-8".to_string()));
        answer
    }

    fn describe(&self, path: &str, node: &Node) -> String {
        let account = self.account();
        let mut names = vec![account.to_string()];
        for name in path.split('/').filter(|name| !name.is_empty()) {
            let name = utf8_percent_encode(name, NON_ALPHANUMERIC).to_string();
            // Apache writes the escapes in lowercase
            let is_apache = self.flavor == Flavor::ModDav;
            names.push(if is_apache { with_lowercase_escapes(&name) } else { name });
        }
        let href = names.join("/");
        let p = if self.flavor == Flavor::Nextcloud { "d" } else { "D" };
        let quota = self.state().quota.map_or(String::new(), |(used, available)| {
            // The one of a folder is its size, as in Nextcloud
            let used = if path.is_empty() { used } else { "36" };
            format!(
                "<{p}:quota-used-bytes>{used}</{p}:quota-used-bytes>\
                 <{p}:quota-available-bytes>{available}</{p}:quota-available-bytes>"
            )
        });
        match node {
            Node::Folder => format!(
                "<{p}:response><{p}:href>{href}/</{p}:href>\
                 <{p}:propstat><{p}:prop><{p}:resourcetype><{p}:collection/></{p}:resourcetype>{quota}</{p}:prop>\
                 <{p}:status>HTTP/1.1 200 OK</{p}:status></{p}:propstat>\
                 <{p}:propstat><{p}:prop><{p}:getcontentlength/></{p}:prop>\
                 <{p}:status>HTTP/1.1 404 Not Found</{p}:status></{p}:propstat></{p}:response>"
            ),
            Node::File { content, etag, modified } => format!(
                "<{p}:response>\n<{p}:href>{href}</{p}:href>\n\
                 <{p}:propstat><{p}:prop><{p}:resourcetype/>\
                 <{p}:getcontentlength>{}</{p}:getcontentlength>\
                 <{p}:getetag>{}</{p}:getetag>\
                 <{p}:getlastmodified>{}</{p}:getlastmodified></{p}:prop>\
                 <{p}:status>HTTP/1.1 200 OK</{p}:status></{p}:propstat></{p}:response>\n",
                content.len(),
                etag.replace('"', "&quot;"),
                http_date(*modified),
            ),
        }
    }
}

fn with_lowercase_escapes(name: &str) -> String {
    let mut parts = name.split('%');
    let mut text = parts.next().unwrap_or_default().to_string();
    for part in parts {
        text += &format!("%{}{}", part[..2].to_ascii_lowercase(), &part[2..]);
    }
    text
}

fn has_parent(disk: &BTreeMap<String, Node>, path: &str) -> bool {
    match path.rsplit_once('/') {
        Some((parent, _)) => matches!(disk.get(parent), Some(Node::Folder)),
        None => true,
    }
}

fn http_date(date: DateTime<Utc>) -> String {
    date.format("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

pub fn hours_ago(hours: i64) -> DateTime<Utc> {
    Utc::now() - TimeDelta::hours(hours)
}
