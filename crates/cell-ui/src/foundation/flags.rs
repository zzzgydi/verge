// [INPUT]: 依赖 build.rs 在 OUT_DIR 生成的 flags_packed.rs（flags.deflate 单块与偏移索引表）与 miniz_oxide::inflate::decompress_to_vec。
// [OUTPUT]: 提供 path（地区码 → 资源路径，大小写不论，认不出即 None）、bytes（资源路径 → SVG 字节，首次访问按需解压一次）与 paths（全部路径）。
// [POS]: foundation 层的国旗数据面（对齐 CrommaCode 大件冷资源压着放范式）：启动不解压零堆占用，首次请求国旗时经 OnceLock 解压并缓存切片，对外契约与原 flags_gen 完全同形。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::sync::OnceLock;

include!(concat!(env!("OUT_DIR"), "/flags_packed.rs"));

fn pool() -> &'static [u8] {
    static RAW: OnceLock<Vec<u8>> = OnceLock::new();
    RAW.get_or_init(|| {
        miniz_oxide::inflate::decompress_to_vec(PACKED)
            .expect("inflate packed desktop flags")
    })
    .as_slice()
}

/// 地区码（大小写不论）→ 资源路径；认不出即 None
pub(crate) fn path(region: &str) -> Option<&'static str> {
    INDEX
        .iter()
        .find(|(code, ..)| code.eq_ignore_ascii_case(region))
        .map(|(_, path, ..)| *path)
}

/// 资源路径 → 字节（资源源按它装图；首次访问时解压单块并复用）
pub(crate) fn bytes(path: &str) -> Option<&'static [u8]> {
    let (_, _, offset, len) = INDEX.iter().find(|(_, p, ..)| *p == path)?;
    pool().get(*offset..*offset + *len)
}

/// 全部资源路径（资源源按它列目录）
pub(crate) fn paths() -> impl Iterator<Item = &'static str> {
    INDEX.iter().map(|(_, path, ..)| *path)
}
