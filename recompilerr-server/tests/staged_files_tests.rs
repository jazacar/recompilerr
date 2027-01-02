//! The package only contains files of the output folder of the build.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use recompilerr_server::data::model::console_id::ConsoleId;
use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::engine::builder::build_runner::{
    verify_staged_portable_output, BuildRequest, BuildRunner, LocalSubprocessRunner,
};
use recompilerr_server::engine::builder::portable_packager::{
    package_portable_zip, PackagedArtifact,
};
use recompilerr_server::engine::builder::staged_files::{create_staged_dir, list_staged_files};
use tempfile::TempDir;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

struct Fixture {
    tmp: TempDir,
    staged: PathBuf,
}

fn elf() -> Vec<u8> {
    let mut bytes = vec![0u8; 4096];
    bytes[..5].copy_from_slice(b"\x7fELF\x02");
    bytes[18] = 0x3e;
    bytes
}

fn put(path: PathBuf, content: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

/// An output folder with a game, next to a file and a folder that are not part of it.
fn fixture() -> Fixture {
    let tmp = TempDir::new().unwrap();
    let staged = tmp.path().join("staged-linux");
    put(staged.join("game"), &elf());
    put(tmp.path().join("outside/other.txt"), b"OUTSIDE");
    Fixture { tmp, staged }
}

impl Fixture {
    fn verify(&self) -> Result<usize, String> {
        verify_staged_portable_output(&self.staged, TargetOs::Linux)
    }

    fn package(&self) -> Result<PackagedArtifact, String> {
        package_portable_zip(
            "game",
            "Game",
            "0100152000022000",
            "v1.0.0",
            "abc1234",
            TargetOs::Linux,
            Some(&self.staged),
            &self.tmp.path().join("builds"),
            false,
            None,
            &Default::default(),
        )
    }

    fn fails_with(&self, text: &str) {
        for err in [self.verify().unwrap_err(), self.package().unwrap_err()] {
            assert!(err.contains(text), "{err}");
        }
        assert_eq!(
            std::fs::read_dir(self.tmp.path().join("builds/game")).unwrap().count(),
            0
        );
    }
}

fn contents(pkg: &PackagedArtifact) -> BTreeMap<String, Vec<u8>> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&pkg.file_path).unwrap()).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut entry = zip.by_index(i).unwrap();
            assert!(!entry.is_symlink());
            let mut content = Vec::new();
            entry.read_to_end(&mut content).unwrap();
            (entry.name().unwrap().to_string(), content)
        })
        .collect()
}

#[test]
fn test_links_between_files_of_the_build_work_after_unpacking() {
    let f = fixture();
    let s = &f.staged;
    put(s.join("lib/libfoo.so.1.2"), b"LIB");
    std::fs::set_permissions(
        s.join("lib/libfoo.so.1.2"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    symlink("libfoo.so.1.2", s.join("lib/libfoo.so.1")).unwrap();
    symlink("libfoo.so.1", s.join("lib/libfoo.so")).unwrap();
    symlink("../lib/libfoo.so", s.join("lib/again.so")).unwrap();
    symlink("lib", s.join("lib64")).unwrap();
    // Absolute, but inside
    symlink(s.join("game"), s.join("launcher")).unwrap();

    assert_eq!(f.verify().unwrap(), 10);
    let pkg = f.package().unwrap();
    assert!(pkg.skipped.is_empty(), "{:?}", pkg.skipped);
    let files = contents(&pkg);
    for dir in ["lib", "lib64"] {
        for name in ["libfoo.so", "libfoo.so.1", "libfoo.so.1.2", "again.so"] {
            assert_eq!(files[&format!("{dir}/{name}")], b"LIB");
        }
    }
    assert_eq!(files["launcher"], elf());
    assert_eq!(files.len(), 10);

    let out = f.tmp.path().join("unpacked");
    zip::ZipArchive::new(std::fs::File::open(&pkg.file_path).unwrap())
        .unwrap()
        .extract(&out)
        .unwrap();
    let mode = std::fs::metadata(out.join("lib64/libfoo.so")).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o755);
}

#[test]
fn test_links_that_lead_outside_fail_the_build() {
    type Setup = fn(&Path, &Path);
    let cases: [(&str, Setup); 7] = [
        ("relative", |s, _| symlink("../outside/other.txt", s.join("a")).unwrap()),
        ("absolute", |s, out| symlink(out.join("other.txt"), s.join("a")).unwrap()),
        ("folder", |s, out| symlink(out, s.join("a")).unwrap()),
        ("chain", |s, _| {
            symlink("../outside", s.join("c")).unwrap();
            symlink("c/other.txt", s.join("b")).unwrap();
            symlink("b", s.join("a")).unwrap();
        }),
        ("parent", |s, _| symlink("..", s.join("a")).unwrap()),
        // Shares the start of its name with the output folder
        ("sibling", |s, _| {
            put(s.with_file_name("staged-linux-2").join("x"), b"OUTSIDE");
            symlink("../staged-linux-2/x", s.join("a")).unwrap();
        }),
        // A path of the container of the build, which does not exist here
        ("missing", |s, _| symlink("/work-missing/lib.so", s.join("a")).unwrap()),
    ];
    for (name, setup) in cases {
        println!("{name}");
        let f = fixture();
        setup(&f.staged, &f.tmp.path().join("outside"));
        f.fails_with("leads outside of it");
    }
}

#[test]
fn test_output_folder_must_be_a_real_folder() {
    let f = fixture();
    let real = f.tmp.path().join("moved");
    std::fs::rename(&f.staged, &real).unwrap();
    symlink(&real, &f.staged).unwrap();
    f.fails_with("is not a folder");

    // The next target starts with an empty folder and does not touch the linked one
    create_staged_dir(&f.staged).unwrap();
    assert!(std::fs::symlink_metadata(&f.staged).unwrap().is_dir());
    assert!(list_staged_files(&f.staged).unwrap().files.is_empty());
    assert!(real.join("game").exists());
}

#[test]
fn test_entries_without_content_are_left_out_and_reported() {
    let f = fixture();
    let s = &f.staged;
    let fifo = Command::new("mkfifo").arg(s.join("pipe")).status().unwrap();
    assert!(fifo.success());
    let _socket = std::os::unix::net::UnixListener::bind(s.join("socket")).unwrap();
    symlink("pipe", s.join("to-pipe")).unwrap();
    symlink("gone.txt", s.join("dangling")).unwrap();
    symlink("self", s.join("self")).unwrap();
    symlink(".", s.join("here")).unwrap();
    put(s.join("a/data"), b"A");
    put(s.join("b/data"), b"B");
    symlink("../b", s.join("a/to-b")).unwrap();
    symlink("../a", s.join("b/to-a")).unwrap();
    put(s.join("recompilerr-saves/slot"), b"SAVE");
    symlink("recompilerr-saves", s.join("saves")).unwrap();

    f.verify().unwrap();
    let pkg = f.package().unwrap();
    let names: Vec<String> = contents(&pkg).into_keys().collect();
    assert_eq!(names, ["a/data", "a/to-b/data", "b/data", "b/to-a/data", "game"]);
    let skipped = pkg.skipped.join("\n");
    for name in ["pipe", "socket", "to-pipe", "dangling", "self", "here", "saves"] {
        assert!(skipped.contains(&format!("{name:?}:")), "{name} in {skipped}");
    }
}

#[test]
fn test_errors_name_the_entries_left_out() {
    let f = fixture();
    std::fs::remove_file(f.staged.join("game")).unwrap();
    symlink("../staged-linux/gone", f.staged.join("game")).unwrap();
    f.fails_with("Left out of the package: \"game\": link to a file that does not exist.");

    put(f.staged.join("readme.txt"), b"text");
    let err = f.verify().unwrap_err();
    assert!(err.starts_with("No valid x86_64 ELF"), "{err}");
    assert!(err.contains("\"game\": link to a file"), "{err}");
}

#[test]
fn test_repeated_folder_links_have_a_limit() {
    let f = fixture();
    for i in 0..30 {
        let dir = f.staged.join(format!("d{i}"));
        std::fs::create_dir(&dir).unwrap();
        if i < 29 {
            symlink(format!("../d{}", i + 1), dir.join("x")).unwrap();
            symlink(format!("../d{}", i + 1), dir.join("y")).unwrap();
        }
    }
    f.fails_with("repeated through links");
}

#[test]
fn test_files_replaced_after_the_listing_are_refused() {
    let f = fixture();
    let s = &f.staged;
    put(s.join("dir/other.txt"), b"ok");
    let staged = list_staged_files(s).unwrap();
    let open = |name: &str| staged.files.iter().find(|x| x.name == name).unwrap().open();
    assert!(open("game").is_ok() && open("dir/other.txt").is_ok());

    std::fs::remove_file(s.join("game")).unwrap();
    symlink("../outside/other.txt", s.join("game")).unwrap();
    assert!(open("game").is_err());
    std::fs::remove_file(s.join("game")).unwrap();
    assert!(Command::new("mkfifo").arg(s.join("game")).status().unwrap().success());
    assert!(open("game").is_err());

    std::fs::remove_dir_all(s.join("dir")).unwrap();
    symlink("../outside", s.join("dir")).unwrap();
    assert!(open("dir/other.txt").is_err());
}

#[test]
fn test_names_cannot_leave_the_folder_when_unpacked() {
    let f = fixture();
    put(f.staged.join("..\\..\\file"), b"x");
    f.fails_with("not a valid name");
}

/// A hard link is one more name of the same file, and build tools create them often.
#[test]
fn test_hard_links_are_packaged_as_files() {
    let f = fixture();
    std::fs::hard_link(f.staged.join("game"), f.staged.join("copy")).unwrap();
    assert_eq!(contents(&f.package().unwrap())["copy"], elf());
}

#[tokio::test]
async fn test_real_builds_check_their_links() {
    for (link, works) in [("libfoo.so.1", true), ("../repo/Makefile", false)] {
        let tmp = TempDir::new().unwrap();
        let repo = tmp.path().join("work/game/repo");
        put(tmp.path().join("work/game/repo/prebuilt"), &elf());
        put(
            repo.join("Makefile"),
            format!(
                "all:\n\tcp prebuilt $(RECOMPILERR_OUT_DIR)/game\n\techo LIB > $(RECOMPILERR_OUT_DIR)/libfoo.so.1\n\tln -s {link} $(RECOMPILERR_OUT_DIR)/libfoo.so\n"
            )
            .as_bytes(),
        );
        let (progress, mut lines) = mpsc::channel(64);
        tokio::spawn(async move { while lines.recv().await.is_some() {} });
        let result = LocalSubprocessRunner.run_build(request(tmp.path()), progress).await;
        if works {
            let staged = list_staged_files(&result.unwrap().staged_dir.unwrap()).unwrap();
            assert_eq!(staged.files.len(), 3);
        } else {
            let err = result.unwrap_err();
            assert!(err.contains("leads outside of it"), "{err}");
        }
    }
}

fn request(dir: &Path) -> BuildRequest {
    BuildRequest {
        game_id: "game".to_string(),
        console_id: ConsoleId::Switch,
        game_title: "Game".to_string(),
        title_id: "0100152000022000".to_string(),
        repo_url: None,
        commit_hash: "abc1234".to_string(),
        version: "v1.0.0".to_string(),
        strategy: None,
        rom_path: None,
        keys_dir: None,
        firmware_path: None,
        firmware_keys: Default::default(),
        work_dir: dir.join("work"),
        opencode_home: dir.join("opencode"),
        opencode_token: None,
        opencode_model: "opencode/big-pickle".to_string(),
        opencode_fallback_model: "auto".to_string(),
        ai_provider: Default::default(),
        ai_transport: Default::default(),
        target_os: TargetOs::Linux,
        gpu_vendor: None,
        cpu_cores: 1,
        memory_limit_mb: None,
        simulate: false,
        cancel: CancellationToken::new(),
        full_log: Default::default(),
        metrics_tx: None,
    }
}
