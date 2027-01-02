//! 生成物：cell-architecture/truth/storage/gen.ts 由 cell-architecture/truth/storage/storage.yaml 推出，不手改；改桶、键或缓存改 storage.yaml 后跑 bun cell-architecture/truth/storage/gen.ts
//! 对象存储的公开根：封面库与 CCi18N 的地址由它拼。
#![allow(dead_code)]

/// prod 的公开根，展开成字面量：covers_gen 以 concat! 在编译期拼出 &'static str
#[macro_export]
macro_rules! r2_public_base {
    () => { "https://r2.heycell.im" };
}

/// prod 的公开根（links 的 r2 端点）
pub const PUBLIC_BASE: &str = r2_public_base!();
/// dev 的公开根（r2 端点的 dev_url）
pub const PUBLIC_BASE_DEV: &str = "https://staging.r2.heycell.im";
/// CCi18N 清单的规范路径
pub const I18N_MANIFEST_KEY: &str = "static/i18n/v1/manifest.json";

/// 公开对象的地址（prod）
pub fn url(key: &str) -> String {
    format!("{PUBLIC_BASE}/{key}")
}
