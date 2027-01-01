//! Shared Windows resources (VERSIONINFO and optional application icon) for Verge-owned binaries.
use std::{env, fs, path::PathBuf};

pub fn embed(binary: &str, description: &str, icon: Option<&str>) {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    // The helper has an independent protocol and package version. Windows
    // ProductVersion identifies the Verge release that ships both executables.
    let manifest = "../verge/Cargo.toml";
    println!("cargo:rerun-if-changed={manifest}");
    let cargo = fs::read_to_string(manifest).expect("read Verge manifest");
    let version = cargo
        .split_once("[package]")
        .and_then(|(_, section)| section.split('[').next())
        .and_then(|section| {
            section.lines().find_map(|line| {
                let (key, value) = line.split_once('=')?;
                (key.trim() == "version").then(|| value.trim().trim_matches('"'))
            })
        })
        .expect("missing Verge version");
    let (base, channel) = version.split_once('-').unwrap_or((version, ""));
    let parts: Vec<u16> = base
        .split('.')
        .map(|n| n.parse().expect("invalid Windows version"))
        .collect();
    let [major, minor, patch] = parts.as_slice() else {
        panic!("expected major.minor.patch")
    };
    // Match the ordering used by set-bundle-version.py.
    let build = match channel.split_once('.') {
        None if channel.is_empty() => 3000,
        Some((kind @ ("beta" | "rc"), sequence)) => {
            let n: u16 = sequence.parse().expect("invalid prerelease sequence");
            assert!(n < 1000, "prerelease sequence must fit three digits");
            (if kind == "beta" { 1000 } else { 2000 }) + n
        }
        _ => panic!("unsupported release channel"),
    };
    let numeric = format!("{major},{minor},{patch},{build}");
    let file_version = numeric.replace(',', ".");
    let flags = if channel.is_empty() { 0 } else { 2 };

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let icon_line = if let Some(icon) = icon {
        println!("cargo:rerun-if-changed={icon}");
        // Copy into OUT_DIR so rc.exe (/I OUT_DIR), llvm-rc, and windres resolve
        // a plain filename without Windows path-escaping or relative-cwd issues.
        let staged = out_dir.join("verge.ico");
        fs::copy(icon, &staged)
            .unwrap_or_else(|err| panic!("copy Windows icon resource {icon}: {err}"));
        "1 ICON \"verge.ico\"\n"
    } else {
        ""
    };

    let rc = format!(
        r#"
{icon_line}1 VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
FILEFLAGSMASK 0x3fL
FILEFLAGS {flags}
FILEOS 0x40004L
FILETYPE 1
FILESUBTYPE 0
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "Verge contributors"
            VALUE "FileDescription", "{description}"
            VALUE "FileVersion", "{file_version}"
            VALUE "InternalName", "{binary}"
            VALUE "OriginalFilename", "{binary}.exe"
            VALUE "ProductName", "Verge"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );
    let path = out_dir.join("verge-version.rc");
    fs::write(&path, rc).expect("write Windows resource script");
    embed_resource::compile_for(path, [binary], embed_resource::NONE)
        .manifest_required()
        .expect("embed Windows resources");
}
