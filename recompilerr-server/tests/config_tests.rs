//! Alone in its file, because it changes the environment of the process.

use recompilerr_server::config::ServerConfig;
use tempfile::TempDir;

#[test]
fn only_the_server_searches_on_the_internet() {
    let tmp = TempDir::new().unwrap();
    std::env::set_var("RECOMPILERR_DATA_DIR", tmp.path());

    assert!(ServerConfig::from_env().unwrap().online_lookups);
    assert!(!ServerConfig::for_temp_dir(tmp.path(), false).unwrap().online_lookups);
}
