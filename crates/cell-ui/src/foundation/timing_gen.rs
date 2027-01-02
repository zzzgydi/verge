//! 生成物：cell-architecture/truth/timing/gen.ts 由 cell-architecture/truth/timing/timing.yaml 推出，不手改；改时序参数改 timing.yaml 后跑 bun cell-architecture/truth/timing/gen.ts
//! 全产品的时序参数：值只在 cell-architecture/truth/timing/timing.yaml。
#![allow(dead_code)]

/// 意图输入框停笔这么久后发起实时改写；三端小端同值（ms）
pub const INPUT_INTENT_REWRITE_IDLE_MS: u64 = 2000;

/// 搜索词停手这么久才查（聊天记录要上云，四端同一拍）。桌面读本塔产物，web、iOS、Android 经 cell-ui 读（ms）
pub const INPUT_SEARCH_DEBOUNCE_MS: u64 = 250;

/// 搜索分类出现后这么久内不接点按：点搜索栏的那一下不落到分类上。三端同值（ms）
pub const INPUT_SEARCH_TAP_GUARD_MS: u64 = 500;

/// 带动画的进出搜索态，离上一次不到这么久即拒：连点不叠两段动画。Web 与 iOS 同值（ms）
pub const INPUT_SEARCH_TOGGLE_GUARD_MS: u64 = 600;

/// 内置浏览器页内查找停手这么久才查。两端同值（ms）
pub const INPUT_FIND_DEBOUNCE_MS: u64 = 600;

/// 发现页地图的镜头停下这么久才按视野取活动图钉（activities/map）：拖动与缩放途中不打接口。四端同值（ms）
pub const MAP_PINS_DEBOUNCE_MS: u64 = 400;

/// 鸿蒙地图上屏后等第一次加载完成的上限，到点即按没能加载报。Map Kit 缺权限、断网时不发错误事件，只有等不来能认出（ms）
pub const MAP_LOAD_WAIT_MS: u64 = 10_000;

/// 附件面板同一张图的选择角标连点，这么久内的第二下不算：双击不选了又撤。两端同值（ms）
pub const INPUT_BADGE_TAP_DEBOUNCE_MS: u64 = 500;

/// 按住这么久算长按：消息、动态与会话行出菜单，看图出操作。四端同值（web 是触屏长按开消息菜单）（ms）
pub const GESTURE_LONG_PRESS_MS: u64 = 350;

/// 发送钮按住这么久出发送选项（只在可长按时）。两端同值（ms）
pub const GESTURE_SEND_HOLD_MS: u64 = 320;

/// 悬停这么久才出提示：cell-ui TooltipProvider 的缺省，web 壳同读（ms）
pub const TIP_DELAY_MS: u64 = 600;

/// 提示收起后这么久内换到别的触发器即出，不再等 delay（ms）
pub const TIP_SKIP_MS: u64 = 300;

/// 导航轨墨色名字签的冷启等待：轨上只有图标，名字要来得比一般提示快。web 与桌面同值（ms）
pub const TIP_RAIL_DELAY_MS: u64 = 300;

/// 导航轨名字签收起后这么久内换到邻钮即出。web 与桌面同值（ms）
pub const TIP_RAIL_SKIP_MS: u64 = 500;

/// 视频播放中静止这么久，控件自动隐去；键盘改音量与倍速的小签也停这么久。手机看图与大端查看器同值（ms）
pub const MEDIA_CHROME_HIDE_MS: u64 = 2500;

/// 缓冲这么久还没好才出转圈：短卡顿不闪一下。web 与桌面同值（ms）
pub const MEDIA_BUFFERING_DELAY_MS: u64 = 300;

/// 朋友圈视频停稳这么久才自动播放：快速滑过不起播。两端同值（ms）
pub const MEDIA_AUTOPLAY_DELAY_MS: u64 = 300;

/// 按下麦克风这么久才开录，之内松开算轻点（ms）
pub const VOICE_PRESS_DELAY_MS: u64 = 190;

/// 两次按住说话至少隔这么久：连按去抖（ms）
pub const VOICE_PRESS_DEBOUNCE_MS: u64 = 400;

/// 录不满这么久即作废，不发（ms）
pub const VOICE_MIN_MS: u64 = 500;

/// 一条语音最长录这么久（5 分钟），到了自动发出（ms）
pub const VOICE_MAX_MS: u64 = 300_000;

/// 离最长还剩这么久起显示倒计时（ms）
pub const VOICE_COUNTDOWN_MS: u64 = 10_000;

/// 安卓的一次转写至多等识别器这么久（6 分钟，比最长的一条语音多一分钟），到点按识别不了算：系统识别器偶尔既不答也不报错（ms）
pub const VOICE_TRANSCRIBE_WAIT_MS: u64 = 360_000;

/// 拖动定位松手后，进度保持拖到的值这么久再交回播放器：不回跳（ms）
pub const VOICE_SEEK_HOLD_MS: u64 = 200;

/// 同一作者相邻两条间隔在这么久之内归为一组（15 分钟，照 Telegram 桌面 kAttachMessageToPreviousSecondsDelta = 900 秒，与时间分隔同值：分隔之内同一作者恒为一组）：四端排版同一条规则（ms）
pub const CHAT_GROUP_WINDOW_MS: u64 = 900_000;

/// 相邻两条间隔超过这么久插一行时间（15 分钟）（ms）
pub const CHAT_DIVIDER_GAP_MS: u64 = 900_000;

/// 首页列表停稳这么久，才预排置顶与可见对话的最后一屏：滚动中不抢主线程（ms）
pub const CHAT_PREWARM_IDLE_MS: u64 = 400;

/// 会话列表重排的节拍：一批变化的第一刻立刻应用，其后至多每这么久一次（ms）
pub const CHAT_REORDER_BEAT_MS: u64 = 1000;

/// 帖子进入视口超过这么久记一次浏览（ms）
pub const MOMENTS_VIEW_DWELL_MS: u64 = 1000;

/// 浏览记录攒这么久批量上报一次（ms）
pub const MOMENTS_VIEW_FLUSH_MS: u64 = 3000;

/// 进入发现页或回到前台时，离上次取首页超过这么久就静默重取：对方把我移除后，他的旧帖在这时离开画面（ms）
pub const MOMENTS_REVALIDATE_MS: u64 = 30_000;

/// 数据在这么久内到就不出骨架：快的加载不闪一下（ms）
pub const LOAD_SKELETON_GATE_MS: u64 = 300;

/// 应用网页首帧提交后再等这么久才撤占位：首帧常是半成品（ms）
pub const APPS_REVEAL_DELAY_MS: u64 = 600;

/// 网页调 window.close() 后这么久关掉这一页：让页面的收尾请求发完（ms）
pub const BROWSER_WINDOW_CLOSE_MS: u64 = 500;

/// 收进潴留层的卡这么久后换成快照，之前算未就绪、不接滑动（ms）
pub const MINIMIZED_READY_MS: u64 = 450;

/// 从潴留层恢复落定后，快照再停这么久才淡出：真页面的首帧来得及（ms）
pub const MINIMIZED_REVEAL_DELAY_MS: u64 = 350;

/// 带内容的自定义 toast 没有状态可分档时停这么久再收起。大端的状态卡按状态分档（toast.success_ms 等）（ms）
pub const TOAST_STAY_MS: u64 = 5000;

/// 大端成功卡的停留（照 CellCode motion.toast.success）。悬停整叠即停表（ms）
pub const TOAST_SUCCESS_MS: u64 = 3000;

/// 大端提示卡的停留（照 CellCode motion.toast.info）（ms）
pub const TOAST_INFO_MS: u64 = 3000;

/// 大端出错卡多停，让人读完原因（照 CellCode motion.toast.error）（ms）
pub const TOAST_ERROR_MS: u64 = 8000;

/// 关闭钮的叉在倒计时开始后这么久里由前景色转成状态色（照 CellCode motion.toast.tint）（ms）
pub const TOAST_TINT_MS: u64 = 3330;

/// 小端一张 toast 停这么久再收起，关闭钮的进度环同步走满。iOS 定值，Android 与鸿蒙同读（ms）
pub const TOAST_MOBILE_STAY_MS: u64 = 2800;

/// 小端的出错 toast 多停一拍，让人读完原因（ms）
pub const TOAST_MOBILE_ERROR_MS: u64 = 3600;

/// 载入中 toast 常驻等结果顶换；这么久还没顶换即自收，防悬挂（ms）
pub const TOAST_LOADING_CAP_MS: u64 = 15_000;

/// 安全三角取指针轨迹的时间窗：轨迹里最早的一点是三角的顶点（ms）
pub const MENU_AIM_TRAIL_MS: u64 = 240;

/// 斜向奔赴子菜单途中停在兄弟行上，这么久后才放行切换：不卡死（ms）
pub const MENU_AIM_GRACE_MS: u64 = 260;

/// 认到码后稳住这么久才走：框吸附过去，免得晃过的码被误收（ms）
pub const QR_SCAN_ACCEPT_MS: u64 = 500;

/// 丢码这么久后松开吸附（ms）
pub const QR_SCAN_LOST_MS: u64 = 1000;
