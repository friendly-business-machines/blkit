#![cfg(feature = "attachment-local")]

use blkit_core::attachment_store::AttachmentStore;
use std::{env, path::Path, process::Command};

#[tokio::test]
async fn attachment_root_env_overrides_database_sibling() {
    const TEST: &str = "attachment_root_env_overrides_database_sibling";
    const CHILD: &str = "BLKIT_TEST_ATTACHMENT_DATABASE";

    // Set the environment before starting the test process and its Tokio runtime.
    if let Some(database) = env::var_os(CHILD) {
        let result = AttachmentStore::local(Path::new(&database), None).await;
        if env::var_os("BLKIT_ATTACHMENT_ROOT").unwrap().is_empty() {
            let error = result.err().unwrap();
            assert!(error.contains("BLKIT_ATTACHMENT_ROOT"), "{error}");
        } else {
            result.unwrap();
        }
        return;
    }

    let directory = env::temp_dir().join(format!("blkit-attachment-{}", uuid::Uuid::new_v4()));
    let override_root = directory.join("configured");
    let database = directory.join("db").join("instances.db");
    std::fs::create_dir_all(database.parent().unwrap()).unwrap();
    for root in [override_root.as_path(), Path::new("")] {
        let output = Command::new(env::current_exe().unwrap())
            .args(["--exact", TEST])
            .env(CHILD, &database)
            .env("BLKIT_ATTACHMENT_ROOT", root)
            .output()
            .unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{output:?}"
        );
    }
    assert!(override_root.is_dir());
    assert!(!database.parent().unwrap().join("attachments").exists());
    std::fs::remove_dir_all(directory).unwrap();
}
