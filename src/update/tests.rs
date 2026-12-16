use super::*;

fn release(tag: &str) -> Vec<u8> {
    serde_json::to_vec(
        &serde_json::json!({"draft":false,"prerelease":false,"tag_name":tag,"assets":[]}),
    )
    .unwrap()
}

#[test]
fn versions_and_skipping_are_checked_before_fetching_assets() {
    assert!(version("0.10.0") > version("0.9.9"));
    for invalid in [
        "",
        "1.0",
        "1.0.0-rc1",
        "1.00.0",
        "1.0.0/other",
        "1.0.0.0",
        "+1.2.3",
    ] {
        assert_eq!(version(invalid), None);
    }
    for (tag, skip) in [
        ("v0.4.4", None),
        ("v0.4.5", None),
        ("v0.4.6", Some("0.4.6")),
    ] {
        assert!(
            check(&release(tag), "0.4.5", skip, |_, _, _| panic!())
                .unwrap()
                .is_none()
        );
    }
    // 手動ではスキップした新版も対象になる。署名情報のない版は起動しない。
    assert!(matches!(
        check(&release("v0.4.6"), "0.4.5", None, |_, _, _| panic!()),
        Err(Failure::Invalid)
    ));
}

#[test]
fn update_settings_survive_portable_edits_without_enabling_network() {
    use crate::config::Preset;
    let dir = env::temp_dir().join(format!("cursorflow-options-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("config.json");
    fs::write(&path, b"{}").unwrap();
    let mut cfg = Preset::load(&path).unwrap();
    assert!(!cfg.disable_updates);
    cfg.installed = true;
    cfg.disable_updates = true;
    cfg.skipped_version = Some("0.4.6".into());
    cfg.save(&path).unwrap();
    let mut portable = Preset::load(&path).unwrap();
    assert!(!portable.installed);
    let mut updater = Updater::default();
    updater.start(HWND::default(), &portable, true);
    assert!(!updater.busy());
    portable.reset_shake();
    portable.save(&path).unwrap();
    let saved = Preset::load(&path).unwrap();
    assert!(saved.disable_updates);
    assert_eq!(saved.skipped_version.as_deref(), Some("0.4.6"));
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn invalid_signature_or_hash_cannot_stage_a_setup() {
    assert!(signature::verify("{}", &"00".repeat(64)).is_err());
    let path = env::temp_dir().join(format!("cursorflow-hash-{}", std::process::id()));
    assert!(Installer::stage(&path, b"altered", &"00".repeat(32)).is_err());
    assert!(!path.exists());
}

// 署名付きビルドの公開前検査。本体を実行せず、利用側の鍵で本物と改変版を検証する。
#[test]
fn signed_build_matches_the_pinned_public_key() {
    let Some(folder) = env::var_os("CURSORFLOW_VERIFY_RELEASE").map(PathBuf::from) else {
        return;
    };
    let setup = fs::read(folder.join(format!("CursorFlow-Setup-{CURRENT}.exe"))).unwrap();
    let manifest = fs::read(folder.join(MANIFEST)).unwrap();
    let signed: Signed = serde_json::from_slice(&manifest).unwrap();
    let info: Update = serde_json::from_str(&signed.payload).unwrap();
    let json = serde_json::json!({
        "tag_name":format!("v{CURRENT}"),"draft":false,"prerelease":false,
        "assets":[{"name":format!("CursorFlow-Setup-{CURRENT}.exe"),"size":setup.len(),"digest":format!("sha256:{}",info.sha256)},
                  {"name":MANIFEST,"size":manifest.len()}]
    });
    let query = |value: &serde_json::Value| {
        check(
            &serde_json::to_vec(value).unwrap(),
            "0.0.0",
            None,
            |_, _, _| Ok(manifest.clone()),
        )
    };
    let update = query(&json).unwrap().unwrap();
    signature::matches(&setup, &update.sha256).unwrap();
    assert!(signature::matches(&setup[1..], &update.sha256).is_err());
    assert!(signature::verify(&(signed.payload + " "), &signed.signature).is_err());
    let mut different = json;
    different["assets"][0]["digest"] = "sha256:123".into();
    assert!(query(&different).is_err());
}
