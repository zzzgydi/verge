// [INPUT]: 依赖 cell-ui/desktop/flags/*.svg（由 ../scripts/gen-flags.ts --desktop 拷贝的 3:2 彩色国旗 SVG）与 miniz_oxide 0.8.9（deflate 第 9 档）。
// [OUTPUT]: 在 OUT_DIR 输出 flags.deflate（全部 200+ 国旗 SVG 合并压缩单块）与 flags_packed.rs（地区码 → 资源路径 → (偏移, 长度) 静态索引表）。
// [POS]: cell-ui 桌面端的大件冷资源压缩通道（对齐 CrommaCode app/build.rs pack() 范式）：把 1.0 MB 明文国旗 SVG 压到约 200 KB 进二进制，运行时仅首次打开国旗选择器按需 inflate，启动零堆占用。随包字体不压（保持 mmap 干净页、零堆占用，交 ULMO DMG 压缩）。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let flags_dir = manifest.join("flags");
    println!("cargo:rerun-if-changed={}", flags_dir.display());

    let mut entries: Vec<(String, PathBuf)> = std::fs::read_dir(&flags_dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", flags_dir.display()))
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            name.ends_with(".svg").then(|| (name, e.path()))
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut raw = Vec::new();
    let mut rows = Vec::with_capacity(entries.len());
    for (name, path) in entries {
        println!("cargo:rerun-if-changed={}", path.display());
        let stem = name.trim_end_matches(".svg").to_ascii_uppercase();
        let bytes = std::fs::read(&path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let offset = raw.len();
        let len = bytes.len();
        raw.extend_from_slice(&bytes);
        rows.push(format!("    ({stem:?}, \"flags/{name}\", {offset}, {len}),"));
    }

    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let deflate_path = out.join("flags.deflate");
    let compressed = miniz_oxide::deflate::compress_to_vec(&raw, 9);
    std::fs::write(&deflate_path, compressed).expect("write flags.deflate");

    let code = format!(
        "const PACKED: &[u8] = include_bytes!({:?});\nconst INDEX: &[(&str, &str, usize, usize)] = &[\n{}\n];\n",
        deflate_path.display().to_string(),
        rows.join("\n"),
    );
    std::fs::write(out.join("flags_packed.rs"), code).expect("write flags_packed.rs");
}
