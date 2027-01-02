// [INPUT]: 依赖 std 的 OnceLock，同层 storage（生成物）的 PUBLIC_BASE 与 PUBLIC_BASE_DEV。
// [OUTPUT]: 提供 StorageEnv、install_storage_env、public_base 与 public_url。
// [POS]: foundation 的存储环境接线座。R2 的公开主机分两台：r2.heycell.im 读 prod/，staging.r2.heycell.im 读 dev/。
//        环境的判据在宿主（app 的 config::env：发布构建恒 prod，开发构建缺省 dev、CELL_ENV=prod 改 prod），cell-ui 不认宿主，故由宿主开窗前装一次。
//        covers 的 url、thumb 与 by_url 只经这里取主机。没装即 prod。主机值只取 storage 生成物，不手写。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::sync::OnceLock;

use super::storage::{PUBLIC_BASE, PUBLIC_BASE_DEV};

/// 存储环境：prod 读 links 的 r2 端点 url，dev 读它的 dev_url
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageEnv {
    Prod,
    Dev,
}

static ENV: OnceLock<StorageEnv> = OnceLock::new();

/// 装一次；再装不生效
pub fn install_storage_env(env: StorageEnv) {
    let _ = ENV.set(env);
}

/// 本环境的公开根（不带末尾 /）
pub fn public_base() -> &'static str {
    match ENV.get() {
        Some(StorageEnv::Dev) => PUBLIC_BASE_DEV,
        _ => PUBLIC_BASE,
    }
}

/// 公开对象在本环境的地址：主机/{key}，key 是不带环境段的目标路径
pub fn public_url(key: &str) -> String {
    format!("{}/{key}", public_base())
}
