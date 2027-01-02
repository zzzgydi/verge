// [INPUT]: 依赖 gpui-kit 的 App、Global、Task 与前台 spawn，foundation::motion 的 follow_system；macOS 上依赖 objc2-app-kit 的 NSWorkspace（辅助功能显示的读数与它的通知中心、NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification），objc2-foundation 的 NSNotificationCenter 与 NSOperationQueue，objc2 的 Retained 与 ProtocolObject，block2 的 RcBlock，futures 的 unbounded 通道；Windows 上依赖 windows-sys 的 RegGetValueW（注册表 Themes\Personalize 的 EnableTransparency，照 CellCode ui/glass.rs）。
// [OUTPUT]: 提供 install_access；对 crate 内提供 Access（reduce_transparency、increase_contrast，Access::of 取此刻读数）。
// [POS]: foundation 层的系统无障碍接线座。宿主开窗前调一次 install_access：读「减少透明度」「增强对比度」，订阅 NSWorkspace 通知中心的辅助功能显示选项通知。通知一到即重读两项、经 motion::follow_system 重读「减弱动态效果」、刷新全部窗口；不轮询。Windows 没有这条通知：Access::of 按秒缓存读注册表的「透明效果」，关着即 reduce_transparency；系统改了开关，下一次重画（至迟一秒）跟上。玻璃件（primitives::backdrop、skin::media_glass、chat::edge）在渲染时读 Access::of 走退路。没装恒是默认值；Linux 恒是默认值，长相不变。思路同 gpui-cupertino 的 platform 观察者，独立重写。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 系统无障碍：减少透明度、增强对比度，与减弱动态效果的实时跟随。

use gpui_kit::{App, Global};

use crate::foundation::motion;

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 读数：系统「辅助功能 › 显示」里玻璃认的两项；减弱动效归 foundation::motion 的 shifts / still
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 系统无障碍里玻璃要认的两项。默认全关，玻璃照常。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Access {
    /// 减少透明度：玻璃不模糊，色层退成实底
    pub reduce_transparency: bool,
    /// 增强对比度：玻璃沿轮廓加一圈实线（glass.outlineWidth × outlineOpacity）
    pub increase_contrast: bool,
}

impl Access {
    /// 此刻的读数。没调 install_access 恒是默认；Windows 的减少透明度按秒缓存现读
    pub(crate) fn of(cx: &App) -> Self {
        cx.try_global::<Watch>()
            .map_or_else(Self::default, |w| platform::live(w.access))
    }
}

/// 全局态：最近一次读数，与活到进程结束的系统订阅
struct Watch {
    access: Access,
    _observer: platform::Observer,
}

impl Global for Watch {}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 安装与跟随：只认系统通知，不轮询
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 读一次系统设置并订阅变化。宿主在 gpui_kit::init 之后、开窗前调一次；再调无效
pub fn install_access(cx: &mut App) {
    if cx.has_global::<Watch>() {
        return;
    }
    let observer = platform::observe(cx);
    cx.set_global(Watch {
        access: platform::read(),
        _observer: observer,
    });
}

/// 系统改了辅助功能显示的任一项：两项重读，减弱动效跟上，全部窗口重画（玻璃件渲染时取新读数）
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn changed(cx: &mut App) {
    if !cx.has_global::<Watch>() {
        return;
    }
    cx.global_mut::<Watch>().access = platform::read();
    motion::follow_system(cx);
    cx.refresh_windows();
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// macOS：NSWorkspace 的读数与通知中心
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

#[cfg(target_os = "macos")]
mod platform {
    use std::ptr::NonNull;

    use block2::RcBlock;
    use futures::{StreamExt, channel::mpsc};
    use gpui_kit::{App, Task};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
    use objc2_app_kit::{NSWorkspace, NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification};
    use objc2_foundation::{NSNotification, NSNotificationCenter, NSOperationQueue};

    use super::Access;

    /// 通知已把读数推进 Watch，原样交回
    pub(super) fn live(access: Access) -> Access {
        access
    }

    /// NSWorkspace 此刻的两项
    pub(super) fn read() -> Access {
        let workspace = NSWorkspace::sharedWorkspace();
        Access {
            reduce_transparency: workspace.accessibilityDisplayShouldReduceTransparency(),
            increase_contrast: workspace.accessibilityDisplayShouldIncreaseContrast(),
        }
    }

    /// 通知中心上的一条订阅。drop 时先摘订阅，再丢收件任务
    pub(super) struct Observer {
        center: Retained<NSNotificationCenter>,
        token: Retained<ProtocolObject<dyn NSObjectProtocol>>,
        _pump: Task<()>,
    }

    impl Drop for Observer {
        fn drop(&mut self) {
            let token: &AnyObject = (*self.token).as_ref();
            // SAFETY: token 是这个通知中心的 addObserverForName 交回的那一个
            unsafe { self.center.removeObserver(token) };
        }
    }

    /// 订阅辅助功能显示选项的变化。回调里没有 App：它落在主队列，只往通道投一声，GPUI 的前台任务收到再进 App
    pub(super) fn observe(cx: &mut App) -> Observer {
        let (ping, mut pings) = mpsc::unbounded::<()>();
        let block = RcBlock::new(move |_: NonNull<NSNotification>| {
            let _ = ping.unbounded_send(());
        });
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        // SAFETY: 通知名是 AppKit 导出的常量；block 只捕获可跨线程的发送端，不读、不留通知本身
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
                None,
                Some(&NSOperationQueue::mainQueue()),
                &block,
            )
        };
        let pump = cx.spawn(async move |cx| {
            while pings.next().await.is_some() {
                cx.update(super::changed);
            }
        });
        Observer {
            center,
            token,
            _pump: pump,
        }
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// Windows：注册表的「透明效果」，按秒缓存现读（照 CellCode ui/glass.rs）
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

#[cfg(target_os = "windows")]
mod platform {
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    use gpui_kit::App;

    use super::Access;

    pub(super) struct Observer;

    /// 设置 → 个性化 → 颜色 的「透明效果」关着即减少透明度。增强对比度今天不接，恒关
    pub(super) fn read() -> Access {
        Access {
            reduce_transparency: reduced(),
            increase_contrast: false,
        }
    }

    /// 没有系统通知：每次取读数都按秒缓存重读注册表
    pub(super) fn live(access: Access) -> Access {
        Access {
            reduce_transparency: reduced(),
            ..access
        }
    }

    pub(super) fn observe(_: &mut App) -> Observer {
        Observer
    }

    /// 读注册表一次是一回系统调用，比 NSWorkspace 的缓存属性贵，所以按秒缓存，逐帧调也不贵
    fn reduced() -> bool {
        thread_local! { static CACHE: Cell<Option<(Instant, bool)>> = const { Cell::new(None) }; }
        CACHE.with(|cache| match cache.get() {
            Some((at, reduced)) if at.elapsed() < Duration::from_secs(1) => reduced,
            _ => {
                let reduced = transparency_off();
                cache.set(Some((Instant::now(), reduced)));
                reduced
            }
        })
    }

    /// HKCU\…\Themes\Personalize 的 EnableTransparency 为 0 即关着；读不到（旧系统没有这个值）当开着
    fn transparency_off() -> bool {
        use windows_sys::Win32::System::Registry::{
            HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW,
        };
        let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
            .encode_utf16()
            .collect();
        let name: Vec<u16> = "EnableTransparency\0".encode_utf16().collect();
        let mut value: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: key 与 name 是以 0 结尾的 UTF-16 串，调用期间有效；RRF_RT_REG_DWORD 只往 value 写 4 字节，size 给的正是 4
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut value as *mut u32).cast(),
                &mut size,
            )
        };
        status == 0 && value == 0
    }
}

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// 其它平台（Linux）：读数恒是默认，不订阅
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod platform {
    use gpui_kit::App;

    use super::Access;

    pub(super) struct Observer;

    pub(super) fn live(access: Access) -> Access {
        access
    }

    pub(super) fn read() -> Access {
        Access::default()
    }

    pub(super) fn observe(_: &mut App) -> Observer {
        Observer
    }
}
