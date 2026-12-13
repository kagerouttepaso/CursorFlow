use std::{env, path::PathBuf, process::Command};

include!("src/limits.rs");

fn main() {
    println!("cargo:rerun-if-changed=CursorFlow.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:CursorFlow.manifest");
    println!("cargo:rerun-if-changed=src/light.hlsl");
    println!("cargo:rerun-if-changed=src/materials.hlsl");
    println!("cargo:rerun-if-env-changed=FXC");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let fxc = env::var_os("FXC")
        .map(PathBuf::from)
        .or_else(|| {
            let kits = PathBuf::from(env::var_os("ProgramFiles(x86)")?).join("Windows Kits/10/bin");
            kits.read_dir()
                .ok()?
                .flatten()
                .map(|e| e.path().join("x64/fxc.exe"))
                .filter(|p| p.is_file())
                .max()
        })
        .unwrap_or_else(|| "fxc.exe".into());
    println!("cargo:rerun-if-changed=assets/CursorFlow.ico");
    println!("cargo:rerun-if-env-changed=RC");
    let rc = env::var_os("RC")
        .map(PathBuf::from)
        .unwrap_or_else(|| fxc.with_file_name("rc.exe"));
    let version = env!("CARGO_PKG_VERSION");
    let numbers = version.replace('.', ",");
    let source = out.join("CursorFlow.rc");
    let resource = out.join("CursorFlow.res");
    std::fs::write(
        &source,
        format!(
            r#"
1 ICON "assets/CursorFlow.ico"
1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
FILEOS 0x40004
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "CursorFlow"
      VALUE "FileVersion", "{version}"
      VALUE "ProductName", "CursorFlow"
      VALUE "ProductVersion", "{version}"
      VALUE "OriginalFilename", "CursorFlow.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
        ),
    )
    .unwrap();
    let result = Command::new(rc)
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .arg(&source)
        .status()
        .expect("Windows SDK の rc.exe が必要です");
    assert!(
        result.success(),
        "アイコンとバージョン情報のコンパイルに失敗しました"
    );
    println!("cargo:rustc-link-arg={}", resource.display());
    println!("cargo:rerun-if-changed=src/limits.rs");
    let compile = |entry: &str, profile: &str, output: &str, kind: usize| {
        let result = Command::new(&fxc)
            .args(["/nologo", "/O3", "/WX", "/E", entry, "/T", profile, "/Fo"])
            .arg(out.join(output))
            .arg(format!("/DMAX_SEGMENTS={MAX_SEGMENTS}"))
            .arg(format!("/DMAX_SPARKS={MAX_SPARKS}"))
            .arg(format!("/DGROUP_SIZE={GROUP_SIZE}"))
            .arg(format!("/DCURTAIN_ROWS={CURTAIN_ROWS}"))
            .arg(format!("/DRIBBON_KIND={kind}"))
            .arg("src/light.hlsl")
            .status()
            .expect("Windows SDK の fxc.exe が必要です。別の場所にある場合は FXC にフルパスを指定してください");
        assert!(result.success(), "{output} のコンパイルに失敗しました");
    };
    for (entry, profile) in [
        ("ribbonVS", "vs_5_0"),
        ("curtainVS", "vs_5_0"),
        ("curtainPS", "ps_5_0"),
        ("silkVS", "vs_5_0"),
        ("silkPS", "ps_5_0"),
        ("sparkVS", "vs_5_0"),
        ("sparkPS", "ps_5_0"),
        ("screenVS", "vs_5_0"),
        ("screenPS", "ps_5_0"),
    ] {
        compile(entry, profile, entry, 0);
    }
    for kind in 0..8 {
        compile("ribbonPS", "ps_5_0", &format!("ribbonPS{kind}"), kind);
    }
}
