//! Libraries of a Linux package that the system loads too: where they go, and which copy the game
//! gets when it starts.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use recompilerr_server::data::model::target_os::TargetOs;
use recompilerr_server::engine::builder::portable_packager::{
    package_portable_zip, PackagedArtifact,
};
use tempfile::TempDir;

const LAUNCHER: &str = "#!/usr/bin/env bash\nset -euo pipefail\n\
SCRIPT_DIR=\"$(cd \"$(dirname \"$0\")\" && pwd)\"\n\
export LD_LIBRARY_PATH=\"$SCRIPT_DIR/lib:${LD_LIBRARY_PATH:-}\"\nexec \"$SCRIPT_DIR/bin/game\" \"$@\"\n";

struct Package {
    tmp: TempDir,
}

fn elf(content: &str) -> Vec<u8> {
    let mut bytes = vec![0u8; 4096];
    bytes[..5].copy_from_slice(b"\x7fELF\x02");
    bytes[18] = 0x3e;
    bytes.extend_from_slice(content.as_bytes());
    bytes
}

impl Package {
    fn new() -> Self {
        Self { tmp: TempDir::new().unwrap() }
    }

    fn staged(&self) -> PathBuf {
        self.tmp.path().join("staged")
    }

    fn put(&self, name: &str, content: impl AsRef<[u8]>) -> &Self {
        let path = self.staged().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
        self
    }

    fn package(&self, target_os: TargetOs) -> PackagedArtifact {
        package_portable_zip(
            "game",
            "Game",
            "0100152000022000",
            "v1.0.0",
            "abc1234",
            target_os,
            Some(&self.staged()),
            &self.tmp.path().join("builds"),
            false,
            None,
            &Default::default(),
        )
        .unwrap()
    }

    fn unpacked(&self, target_os: TargetOs) -> (PackagedArtifact, BTreeMap<String, Vec<u8>>) {
        let package = self.package(target_os);
        let mut zip =
            zip::ZipArchive::new(std::fs::File::open(&package.file_path).unwrap()).unwrap();
        let files = (0..zip.len())
            .map(|i| {
                let mut entry = zip.by_index(i).unwrap();
                let mut content = Vec::new();
                entry.read_to_end(&mut content).unwrap();
                (entry.name().unwrap().to_string(), content)
            })
            .collect();
        (package, files)
    }
}

fn warnings(package: &PackagedArtifact) -> Vec<&str> {
    let warnings = package.library_notes.iter().filter(|(level, _)| *level == "warn");
    warnings.map(|(_, note)| note.as_str()).collect()
}

#[test]
fn test_libraries_of_the_system_move_to_the_fallback_folder() {
    for target_os in [TargetOs::Linux, TargetOs::Steamdeck] {
        let p = Package::new();
        p.put("game.sh", LAUNCHER)
            .put("bin/game", elf("game"))
            .put("bin/libgcc_s.so.1", elf("gcc"))
            .put("lib/libstdc++.so.6.0.30", elf("stdc++"))
            .put("lib/libxcb-dri3.so.0", elf("xcb"))
            .put("lib/libSDL2-2.0.so.0", elf("sdl"));
        symlink("libstdc++.so.6.0.30", p.staged().join("lib/libstdc++.so.6")).unwrap();
        symlink("lib", p.staged().join("lib64")).unwrap();

        let (package, files) = p.unpacked(target_os);
        let fallback = |name: &str| &files[&format!("recompilerr-fallback/{name}/{name}")];
        assert_eq!(fallback("libstdc++.so.6"), &elf("stdc++"));
        assert_eq!(fallback("libgcc_s.so.1"), &elf("gcc"));
        assert_eq!(fallback("libxcb-dri3.so.0"), &elf("xcb"));
        for name in files.keys().filter(|name| !name.starts_with("recompilerr-fallback/")) {
            assert!(!name.ends_with("libstdc++.so.6"), "{name}");
            assert!(!name.ends_with("libgcc_s.so.1"), "{name}");
            assert!(!name.ends_with("libxcb-dri3.so.0"), "{name}");
        }
        assert_eq!(files["lib/libSDL2-2.0.so.0"], elf("sdl"));

        let programs =
            String::from_utf8(files["recompilerr-fallback/programs.txt"].clone()).unwrap();
        assert!(programs.lines().any(|line| line == "bin/game"));
        assert!(programs.lines().any(|line| line == "lib/libSDL2-2.0.so.0"));
        assert!(!programs.contains("game.sh"));
        // The rest of the start script stays the same
        let script = String::from_utf8(files["game.sh"].clone()).unwrap();
        let (first, rest) = script.split_once('\n').unwrap();
        let (added, rest) = rest.split_once('\n').unwrap();
        assert!(added.contains("use-libraries.sh"), "{added}");
        assert_eq!(format!("{first}\n{rest}"), LAUNCHER);
        assert_eq!(warnings(&package), Vec::<&str>::new());
        assert!(package.library_notes[0].1.contains("libstdc++.so.6"));
        // The output folder of the build does not change
        assert!(p.staged().join("bin/libgcc_s.so.1").exists());
    }
}

#[test]
fn test_packages_without_these_libraries_do_not_change() {
    let p = Package::new();
    p.put("game.sh", LAUNCHER)
        .put("bin/game", elf("game"))
        .put("lib/libSDL2-2.0.so.0", elf("sdl"))
        .put("lib/libzip.so.5", elf("zip"))
        // Neither of them is a library for x86-64 Linux
        .put("assets/libz.so.1", b"DATA")
        .put("assets/libdrm.so.notes", b"DATA");
    let (package, files) = p.unpacked(TargetOs::Linux);
    assert_eq!(files.len(), 6);
    assert_eq!(files["game.sh"], LAUNCHER.as_bytes());
    assert!(package.library_notes.is_empty());

    p.put("lib/libstdc++.so.6", elf("stdc++"));
    let (package, files) = p.unpacked(TargetOs::Windows);
    assert_eq!(files.len(), 7);
    assert!(files.contains_key("lib/libstdc++.so.6"));
    assert!(package.library_notes.is_empty());
}

#[test]
fn test_the_c_library_is_left_out_unless_the_game_starts_with_it() {
    let p = Package::new();
    p.put("game.sh", LAUNCHER)
        .put("bin/game", elf("game"))
        .put("lib/libc.so.6", elf("c"))
        .put("lib/libm.so.6", elf("m"))
        .put("lib/ld-linux-x86-64.so.2", elf("ld"));
    let (package, files) = p.unpacked(TargetOs::Linux);
    assert_eq!(files.keys().collect::<Vec<_>>(), ["bin/game", "game.sh"]);
    assert_eq!(files["game.sh"], LAUNCHER.as_bytes());
    assert!(package.library_notes[0].1.contains("lib/libc.so.6"));

    let own = "#!/bin/sh\nexec lib/ld-linux-x86-64.so.2 --library-path lib bin/game\n";
    p.put("game.sh", own).put("lib/libstdc++.so.6", elf("stdc++"));
    let (package, files) = p.unpacked(TargetOs::Linux);
    assert_eq!(files.len(), 6);
    assert_eq!(files["game.sh"], own.as_bytes());
    assert_eq!(warnings(&package).len(), 1);
}

#[test]
fn test_a_package_whose_start_script_cannot_use_the_fallback_has_a_warning() {
    let replaces = LAUNCHER.replace(":${LD_LIBRARY_PATH:-}", "");
    for (name, script) in [
        ("game.sh", replaces.as_str()),
        ("game.py", "#!/usr/bin/env python3\n"),
        ("tools/other.sh", LAUNCHER),
    ] {
        let p = Package::new();
        p.put(name, script).put("game", elf("game")).put("lib/libz.so.1", elf("z"));
        let (package, files) = p.unpacked(TargetOs::Linux);
        assert_eq!(files[name], script.as_bytes());
        assert_eq!(warnings(&package).len(), 1, "{name}");
    }
}

/// Real programs, with a made-up library in the place of one of the system.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod start {
    use std::path::Path;
    use std::process::Command;

    use super::*;

    const LIBRARY: &str = "libjack.so.0";
    const GAME: &str = "#include <dlfcn.h>\n#include <stdio.h>\n\
        int copy(void); int since_2(void);\n\
        int main(int argc, char **argv) {\n\
        if (argc > 1 && !dlopen(argv[1], RTLD_NOW)) { puts(dlerror()); return 1; }\n\
        printf(\"%d\", copy() + since_2()); return 0; }\n";

    /// Does not say that it needs the library: it opens it while it runs.
    const LATE_GAME: &str = "#include <dlfcn.h>\n#include <stdio.h>\n\
        int main(void) {\n\
        void *library = dlopen(\"libjack.so.0\", RTLD_NOW);\n\
        if (!library) { puts(dlerror()); return 1; }\n\
        printf(\"%d\", ((int (*)(void)) dlsym(library, \"copy\"))()); return 0; }\n";

    fn compile(dir: &Path, name: &str, source: &str, args: &[&str]) {
        std::fs::create_dir_all(dir).unwrap();
        let file = dir.join(format!("{name}.c"));
        std::fs::write(&file, source).unwrap();
        let mut cc = Command::new("cc");
        let output = cc.arg(&file).arg("-o").arg(dir.join(name)).args(args).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        std::fs::remove_file(file).unwrap();
    }

    /// A copy of the library. Each version has the functions of the previous ones and a new one.
    fn library(dir: &Path, version: u32) {
        let mut source = format!("int copy(void) {{ return {version}; }}\n");
        let mut map = "V_0 { global: copy; local: *; };\n".to_string();
        for v in 1..=version {
            source += &format!("int since_{v}(void) {{ return 0; }}\n");
            map += &format!("V_{v} {{ global: since_{v}; }} V_{};\n", v - 1);
        }
        std::fs::create_dir_all(dir).unwrap();
        let map_file = dir.join("version.map");
        std::fs::write(&map_file, map).unwrap();
        let map_arg = format!("-Wl,--version-script={}", map_file.display());
        let soname = format!("-Wl,-soname,{LIBRARY}");
        compile(dir, LIBRARY, &source, &["-shared", "-fPIC", &map_arg, &soname]);
        std::fs::remove_file(map_file).unwrap();
    }

    /// Starts a game that needs version 2 of the library, has a copy of that version, and loads a
    /// driver built for the version of the system. Returns the version that it uses.
    fn start(shell: &str, game: &str, system: Option<u32>) -> String {
        let p = Package::new();
        let staged = p.staged();
        library(&staged.join("lib"), 2);
        let copy = staged.join("lib").join(LIBRARY);
        compile(&staged.join("bin"), "game", game, &["-Wl,--as-needed", copy.to_str().unwrap(), "-ldl"]);
        let launcher = LAUNCHER.replace("/usr/bin/env bash", shell).replace("euo pipefail", "eu");
        p.put("game.sh", launcher);

        // Stands for the folders of the system. With a space, like the folder of the game
        let system_dir = p.tmp.path().join("the system");
        std::fs::create_dir_all(&system_dir).unwrap();
        if let Some(version) = system {
            library(&system_dir, version);
            let source = format!(
                "int since_{version}(void); int driver(void) {{ return since_{version}(); }}"
            );
            let library = system_dir.join(LIBRARY);
            let args = ["-shared", "-fPIC", library.to_str().unwrap()];
            compile(&system_dir, "driver.so", &source, &args);
        }

        let out = p.tmp.path().join("my games");
        let package = p.package(TargetOs::Linux);
        zip::ZipArchive::new(std::fs::File::open(&package.file_path).unwrap())
            .unwrap()
            .extract(&out)
            .unwrap();
        let output = Command::new(out.join("game.sh"))
            .args(system.map(|_| system_dir.join("driver.so")))
            .current_dir("/")
            .env("LD_LIBRARY_PATH", &system_dir)
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).to_string()
            + &String::from_utf8_lossy(&output.stderr)
    }

    #[test]
    fn test_the_game_uses_its_copy_only_if_the_one_of_the_system_is_missing_or_older() {
        for shell in ["/bin/sh", "/bin/bash"] {
            assert_eq!(start(shell, GAME, Some(3)), "3", "newer, {shell}");
            assert_eq!(start(shell, GAME, Some(2)), "2", "same, {shell}");
            assert_eq!(start(shell, GAME, Some(1)), "2", "older, {shell}");
            assert_eq!(start(shell, GAME, None), "2", "missing, {shell}");
        }
    }

    #[test]
    fn test_the_game_finds_a_missing_library_that_it_opens_while_it_runs() {
        assert_eq!(start("/bin/sh", LATE_GAME, Some(3)), "3");
        assert_eq!(start("/bin/sh", LATE_GAME, None), "2");
    }
}
