// [INPUT]: 依赖 std 的原子量、线程与单调钟，dispatch2 的主队列
// [OUTPUT]: 对外提供 Pulse（每窗一份的呈现脉搏）、register、verdict 与 Verdict、Probe，及监督的具名常量
// [POS]: [bees] gpui-pre-macos 的页面死活监督者。一条常驻后台线程巡视各窗的脉搏，判定卡死即把自救排到主线程；
//        自救本身（与改窗口大小等效的那几步）在 window.rs 的 rescue_frames，本文件不碰 AppKit 与窗口状态
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

// ─────────────────────────────────────────────────────────────────────
// [bees] 为何另起一条线程
// ─────────────────────────────────────────────────────────────────────
// 帧看门狗（window.rs 的 check_frame_pacing）只看「step 到没到」，且要靠新的帧需求或输入才排得上。
// 回前台卡死的几种形态它看不见：step 在到、却一帧也没呈现出来（nextDrawable 拿不到、呈现丢了）；
// 回前台那一刻什么都不脏，GPUI 一帧不画，窗口停在被遮挡前的那一帧；看门狗自己的定时器排在
// 前台执行器上，主线程一卡它也跟着停。监督者只认结果：可见、有帧欠着、迟迟没真呈现，即救。
//
// 分层：后台线程只读写原子量，不碰 AppKit（AppKit 只许主线程）。判定救，就把一个无参函数
// 排进主队列；主线程上再按真实状态（遮挡、最小化、应用是否在前台）复判一次，才动手。
// 主线程被堵住时排进去的自救跑不了，后台线程只记一行「主线程卡住多久」，不越权去救。

use dispatch2::DispatchQueue;
use std::{
    ffi::c_void,
    ptr,
    sync::{
        Arc, Mutex, OnceLock, PoisonError, Weak,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

// ─────────────────────────────────────────────────────────────────────
// 具名常量
// ─────────────────────────────────────────────────────────────────────

/// 后台线程巡视一遍的间隔
pub(crate) const SUPERVISE_EVERY: Duration = Duration::from_millis(250);
/// 窗口可见、有帧欠着而没有一次真呈现，超过这么久即判卡死。
/// 宽限从「欠帧起」与「重新可见起」两者较晚的那个算：刚回前台不算旧账。
pub(crate) const PRESENT_STALL: Duration = Duration::from_millis(500);
/// 同一窗两次自救至少隔这么久：救不活也不刷屏、不空转主线程
pub(crate) const RESCUE_COOLDOWN: Duration = Duration::from_millis(1000);
/// 连着救这么多次仍没呈现，自救升级：drawableSize 先改一像素再改回，逼 CAMetalLayer 换掉整池 drawable
pub(crate) const RESCUE_ESCALATE_AFTER: u32 = 2;
/// 排进主队列的自救过了这么久还没跑，即判主线程被堵住（dev 构建记一行）
pub(crate) const MAIN_HANG: Duration = Duration::from_secs(2);

// ─────────────────────────────────────────────────────────────────────
// 单调钟：纳秒，自进程内第一次取用起算，+1 让 0 专指「没有」
// ─────────────────────────────────────────────────────────────────────

static EPOCH: OnceLock<Instant> = OnceLock::new();

pub(crate) fn now_ns() -> u64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as u64 + 1
}

fn ns(duration: Duration) -> u64 {
    duration.as_nanos() as u64
}

// ─────────────────────────────────────────────────────────────────────
// Pulse：一窗一份，主线程写、后台线程读
// ─────────────────────────────────────────────────────────────────────

#[derive(Default)]
pub(crate) struct Pulse {
    /// 最早一笔没还上的帧需求的时刻；0 = 不欠
    owed_since: AtomicU64,
    /// 这笔欠账只认真呈现（回前台、自救欠下的）；软账在 step 里 GPUI 无事可画时也可销
    owed_hard: AtomicBool,
    /// 这一次可见起的时刻；0 = 被遮挡、最小化或隐藏
    shown_since: AtomicU64,
    /// 最近一次真呈现（drawable 交出去了）的时刻
    last_present: AtomicU64,
    /// 最近一次自救的时刻
    last_rescue: AtomicU64,
    /// 自救排进主队列的时刻；0 = 没有在路上的
    queued_at: AtomicU64,
    /// 主线程卡住的那一行已记过：同一次排队只记一次
    hang_logged: AtomicBool,
    /// 累计自救次数（日志用）
    pub(crate) rescues: AtomicU32,
    /// 上次真呈现以来连着救了几次（升级用）
    pub(crate) rescues_since_present: AtomicU32,
}

impl Pulse {
    /// 欠下一帧（GPUI 由净转脏、要下一帧）：已欠着即不改起点
    pub(crate) fn owe(&self) {
        let _ = self.owed_since.compare_exchange(0, now_ns(), Ordering::AcqRel, Ordering::Acquire);
    }

    /// 欠下一帧且只认真呈现：回前台、重新可见时用
    pub(crate) fn owe_present(&self) {
        self.owed_hard.store(true, Ordering::Release);
        self.owe();
    }

    /// step 跑完、GPUI 没去画：软账即销（链活着、GPUI 自认无事可画）
    pub(crate) fn settle_if_soft(&self) {
        if !self.owed_hard.load(Ordering::Acquire) {
            self.owed_since.store(0, Ordering::Release);
        }
    }

    /// 真呈现了一帧：账全清，升级计数归零
    pub(crate) fn presented(&self) {
        self.last_present.store(now_ns(), Ordering::Release);
        self.owed_hard.store(false, Ordering::Release);
        self.owed_since.store(0, Ordering::Release);
        self.rescues_since_present.store(0, Ordering::Release);
    }

    /// 可见性随遮挡变化同步；已可见即不改起点
    pub(crate) fn set_shown(&self, shown: bool) {
        if shown {
            let _ = self.shown_since.compare_exchange(0, now_ns(), Ordering::AcqRel, Ordering::Acquire);
        } else {
            self.shown_since.store(0, Ordering::Release);
        }
    }

    /// 重新起算可见宽限（窗口成为 key、应用回前台）
    pub(crate) fn reshown(&self) {
        if self.shown_since.load(Ordering::Acquire) != 0 {
            self.shown_since.store(now_ns(), Ordering::Release);
        }
    }

    pub(crate) fn mark_rescued(&self) {
        self.last_rescue.store(now_ns(), Ordering::Release);
        self.rescues.fetch_add(1, Ordering::AcqRel);
        self.rescues_since_present.fetch_add(1, Ordering::AcqRel);
    }

    /// 主线程取走排队标记；返回是否真有一次在路上
    pub(crate) fn take_queued(&self) -> bool {
        self.hang_logged.store(false, Ordering::Release);
        self.queued_at.swap(0, Ordering::AcqRel) != 0
    }

    pub(crate) fn last_present_ago(&self) -> Option<Duration> {
        match self.last_present.load(Ordering::Acquire) {
            0 => None,
            at => Some(Duration::from_nanos(now_ns().saturating_sub(at))),
        }
    }

    /// 以此刻的原子量拍一张判定用的快照
    pub(crate) fn probe(&self, foreground: bool) -> Probe {
        Probe {
            now: now_ns(),
            owed_since: self.owed_since.load(Ordering::Acquire),
            shown_since: self.shown_since.load(Ordering::Acquire),
            last_rescue: self.last_rescue.load(Ordering::Acquire),
            foreground,
        }
    }
}

// ─────────────────────────────────────────────────────────────────────
// 判定：纯函数，单测覆盖
// ─────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Probe {
    pub now: u64,
    pub owed_since: u64,
    pub shown_since: u64,
    pub last_rescue: u64,
    /// 应用在前台。后台线程读不了 NSApp，恒传 true；主线程复判时传真值
    pub foreground: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// 被遮挡、最小化或隐藏：不画是对的
    Unseen,
    /// 应用在后台：不救
    Background,
    /// 不欠帧：空闲的窗口本就不呈现
    Idle,
    /// 欠着帧，但还在宽限里
    Grace,
    /// 该救，但离上次自救太近
    Cooldown,
    /// 救
    Rescue,
}

pub(crate) fn verdict(probe: Probe) -> Verdict {
    if probe.shown_since == 0 {
        return Verdict::Unseen;
    }
    if !probe.foreground {
        return Verdict::Background;
    }
    if probe.owed_since == 0 {
        return Verdict::Idle;
    }
    let waited = probe.now.saturating_sub(probe.owed_since.max(probe.shown_since));
    if waited < ns(PRESENT_STALL) {
        return Verdict::Grace;
    }
    if probe.last_rescue != 0 && probe.now.saturating_sub(probe.last_rescue) < ns(RESCUE_COOLDOWN) {
        return Verdict::Cooldown;
    }
    Verdict::Rescue
}

// ─────────────────────────────────────────────────────────────────────
// 常驻后台线程
// ─────────────────────────────────────────────────────────────────────

static PULSES: Mutex<Vec<Weak<Pulse>>> = Mutex::new(Vec::new());
static ON_MAIN: OnceLock<extern "C" fn(*mut c_void)> = OnceLock::new();

/// 登记一窗的脉搏；第一次登记时起监督线程。`on_main` 是主队列上的自救入口（window.rs 给），
/// 它自己按各窗的排队标记找要救的窗。窗口关掉、Pulse 落下即自动出名单。
pub(crate) fn register(pulse: &Arc<Pulse>, on_main: extern "C" fn(*mut c_void)) {
    PULSES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(Arc::downgrade(pulse));
    if ON_MAIN.set(on_main).is_ok() {
        let spawned = thread::Builder::new()
            .name("gpui-frame-supervisor".into())
            .spawn(supervise);
        if let Err(error) = spawned {
            log::error!("[bees] gpui: frame supervisor failed to start: {error}");
        }
    }
}

fn supervise() {
    loop {
        thread::sleep(SUPERVISE_EVERY);
        let pulses: Vec<Arc<Pulse>> = {
            let mut list = PULSES.lock().unwrap_or_else(PoisonError::into_inner);
            list.retain(|pulse| pulse.strong_count() > 0);
            list.iter().filter_map(Weak::upgrade).collect()
        };
        let mut wake_main = false;
        for pulse in &pulses {
            let queued_at = pulse.queued_at.load(Ordering::Acquire);
            if queued_at != 0 {
                // 上一次排的自救还没跑：主线程被堵住了（多半卡在 nextDrawable 或一帧长活里）
                let waited = now_ns().saturating_sub(queued_at);
                if waited >= ns(MAIN_HANG) && !pulse.hang_logged.swap(true, Ordering::AcqRel) {
                    #[cfg(debug_assertions)]
                    eprintln!(
                        "[bees] gpui: frame supervisor: main thread blocked {:?}; rescue still queued",
                        Duration::from_nanos(waited),
                    );
                }
                continue;
            }
            if verdict(pulse.probe(true)) == Verdict::Rescue
                && pulse
                    .queued_at
                    .compare_exchange(0, now_ns(), Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            {
                wake_main = true;
            }
        }
        if wake_main && let Some(on_main) = ON_MAIN.get() {
            unsafe { DispatchQueue::main().exec_async_f(ptr::null_mut(), *on_main) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    fn probe() -> Probe {
        Probe {
            now: 10_000 * MS,
            owed_since: 9_000 * MS,
            shown_since: 1_000 * MS,
            last_rescue: 0,
            foreground: true,
        }
    }

    #[test]
    fn rescues_a_visible_foreground_window_owing_a_frame_past_the_stall() {
        assert_eq!(verdict(probe()), Verdict::Rescue);
    }

    #[test]
    fn leaves_hidden_minimized_or_occluded_windows_alone() {
        assert_eq!(verdict(Probe { shown_since: 0, ..probe() }), Verdict::Unseen);
    }

    #[test]
    fn leaves_background_apps_alone() {
        assert_eq!(verdict(Probe { foreground: false, ..probe() }), Verdict::Background);
    }

    #[test]
    fn idle_windows_owe_nothing() {
        assert_eq!(verdict(Probe { owed_since: 0, ..probe() }), Verdict::Idle);
    }

    #[test]
    fn waits_out_the_stall_from_the_debt() {
        let p = probe();
        let owed_since = p.now - ns(PRESENT_STALL) + 1;
        assert_eq!(verdict(Probe { owed_since, ..p }), Verdict::Grace);
        let owed_since = p.now - ns(PRESENT_STALL);
        assert_eq!(verdict(Probe { owed_since, ..p }), Verdict::Rescue);
    }

    #[test]
    fn old_debt_gets_fresh_grace_when_the_window_reappears() {
        // 藏着时欠下的旧账：刚回前台 100ms，不救
        let p = probe();
        let shown_since = p.now - 100 * MS;
        assert_eq!(verdict(Probe { owed_since: MS, shown_since, ..p }), Verdict::Grace);
    }

    #[test]
    fn cools_down_between_rescues() {
        let p = probe();
        let last_rescue = p.now - ns(RESCUE_COOLDOWN) + 1;
        assert_eq!(verdict(Probe { last_rescue, ..p }), Verdict::Cooldown);
        let last_rescue = p.now - ns(RESCUE_COOLDOWN);
        assert_eq!(verdict(Probe { last_rescue, ..p }), Verdict::Rescue);
    }

    #[test]
    fn pulse_settles_soft_debt_but_keeps_hard_debt() {
        let pulse = Pulse::default();
        pulse.owe();
        pulse.settle_if_soft();
        assert_eq!(pulse.owed_since.load(Ordering::Acquire), 0);
        pulse.owe_present();
        pulse.settle_if_soft();
        assert_ne!(pulse.owed_since.load(Ordering::Acquire), 0);
        pulse.presented();
        assert_eq!(pulse.owed_since.load(Ordering::Acquire), 0);
    }

    #[test]
    fn pulse_keeps_the_earliest_debt() {
        let pulse = Pulse::default();
        pulse.owe();
        let first = pulse.owed_since.load(Ordering::Acquire);
        pulse.owe();
        assert_eq!(pulse.owed_since.load(Ordering::Acquire), first);
    }
}
