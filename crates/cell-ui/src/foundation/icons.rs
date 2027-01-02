// [INPUT]: 依赖 cell-ui/desktop/icons 的大端字形（gen-icons 按 icons! 表生成并编进二进制，播放器的填充字形取自 icons/media，单色品牌标取自 icons/brand），cell-ui/icons/brand/social 的 16 枚原生社媒品牌矢量 SVG（Simple Icons / RemixIcon），cell-ui/desktop/flags 的国旗 SVG 拷件（gen-flags 出，经 foundation::flags 取），gpui-kit 的 AssetSource 与默认资源 assets::Assets、svg 元素。
// [OUTPUT]: 提供 Icon、Icon::el、Icon::bytes、app_mark、Assets。Assets 同时注册 16 枚社媒品牌 SVG（brand/social/<id>.svg）、11 枚官方与即将推出细胞位图（cells/<id>.png）、Cell Icons 与国旗，gpui-kit 的默认图标兜底，宿主交给 application().with_assets。
// [POS]: foundation 层的图标语义层：与 web 壳 icons/index.tsx 同一组字形。图标轨的字形与 web MODULE_ICON 同一组，按轨序（「+」plus、消息 chat、Apps apps、活动 party、发现 search、资源 box、设置 settings），组件只认语义名。单色品牌标 BrandMark 取 icons/brand/cell.svg 原样，与 Cell Icons 同表、同样随色。大端导航选中沿用线框字形，细胞键帽同；Skill 取 bolt-fill 对齐 web BUILD_GLYPH。页头行右排照 CellCode：隐私眼 Eye · EyeOff，背景音 Music（与 Voice 同取 waveform），内容 board 开关沿用 SidebarOpen（CellCode Icon::Sidebar 即 sidebar-open），额外标签的 Terminal · Globe。Lucy 资料与任务页签取 Fingerprint（fingerprint）、Checklist（checklist，保留 ToolPlan）与 Archive（archive）。侧栏通行证卡与 Maker GUI 套件另收 Bee（Lucide Lab ISC，16 网格归一化）、Fork（Lucide git-fork ISC）、Stop（square-fill）、ArrowDown、Paperclip、Compass、Map、MagicWand、Command、Bolt、Alert、CircleDashed 与 FileText。细胞页的字形与 web icons/build.tsx 的 BUILD_GLYPH 同名同字形（Prompt、Skill 是它的语义名）。新增一枚 = 表里一行，再跑 `bazel run //:sync`：gen-icons 按表出字形，没出之前编不过。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use std::borrow::Cow;

use gpui_kit::{AssetSource, Hsla, Img, Result, SharedString, Styled, Svg, img, px, svg};

/// 一枚图标只写一行：语义名与字形名。枚举、资源路径与内嵌的字节都由这一行展开。
/// 每一组先写资源路径的前缀，再写字形在 desktop/icons 下的目录；gen-icons 读下面的 icons! 决定出哪些字形
macro_rules! icons {
    ($($path:literal in $folder:literal { $($(#[$doc:meta])* $icon:ident $glyph:literal,)* })*) => {
        /// 桌面用到的图标（语义名，与 web 壳 icons/index.tsx 的语义层同名同字形）
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon {
            $($($(#[$doc])* $icon,)*)*
        }

        const TABLE: &[(Icon, &str, &[u8])] = &[
            $($((Icon::$icon, concat!($path, $glyph, ".svg"), include_bytes!(concat!("../../icons/", $folder, $glyph, ".svg"))),)*)*
        ];
    };
}

icons! {
    "icons/" in "cell-icons/" {
        /// 主页（iOS 消息 tab 同一枚）；用户菜单的「官网首页」
        Home "home",
        /// 定位：地图回到本人（record；Design 夹具同取）
        Target "record",
        /// Apps（iOS 资源页「新建 App」同一枚）
        Apps "apps",
        /// 漏斗：地图的落点筛选（iOS 全屏地图右上的筛选钮同一枚）
        Filter "filter",
        /// 发现（iOS 发现 tab 同一枚）
        Discover "search",
        /// 朋友圈（iOS 发现页「朋友圈」行同一枚）
        Moments "camera",
        /// 升级方案
        Upgrade "arrow-up-circle",
        /// 新建 / 附件
        Plus "plus",
        /// 搜索
        Search "search",
        /// 更多
        More "more",
        /// 关闭
        Close "close",
        /// 发送
        ArrowUp "arrow-up",
        /// 返回
        ArrowLeft "arrow-left",
        /// 回到最新
        ChevronDown "chevron-down",
        /// 收起（CellCode 的 Fold：一道横杠）
        Minus "minus",
        /// 分组行尾
        ChevronRight "chevron-right",
        /// 群的占位脸
        Group "users",
        /// 最近搜索；活动行与详情的时刻
        Clock "clock",
        /// Party 的日期块
        Calendar "calendar",
        /// 频道：创建菜单的「新建频道」与频道介绍页
        Megaphone "megaphone",
        /// 图标轨的 Party 键与创建菜单的「举办 Party」（鸡尾酒杯；大端选中不换实心）
        Party "party",
        /// 问 Lucy；AI 主体一律 bot
        Bot "bot",
        /// 听写
        Mic "mic",
        /// 发语音（web WaveformGlyph）
        Voice "waveform",
        /// @ / 用户名
        Mention "at",
        /// 添加朋友
        PersonAdd "user-plus",
        /// 发起群聊
        Community "users",
        /// 制作工作台
        Dashboard "grid",
        /// 删除
        Trash "trash",
        /// 添加到文件夹
        FolderPlus "folder-plus",
        /// 文件夹
        Folder "folder",
        /// 已在其中
        Check "check",
        /// 置顶
        Pin "pin",
        /// 标为已读
        MarkRead "check-circle",
        /// 标为未读
        Comment "chat",
        /// 免打扰
        VolumeMute "volume-off",
        /// 取消免打扰
        VolumeOn "volume",
        /// 点赞
        ThumbUp "thumbs-up",
        /// 复制
        Copy "copy",
        /// 回复
        Reply "reply",
        /// 转发消息
        ForwardMessage "forward",
        /// 编辑
        Pen "edit-line",
        /// 撤回
        Undo "rotate-ccw",
        /// 显示列表；主窗页头行的侧栏开关（收起与展开同一枚）
        SidebarOpen "sidebar-open",
        /// 主窗页头行的后退（导航历史）
        Back "chevron-left",
        /// 主窗页头行的前进（导航历史）
        Forward "chevron-right",
        /// 发消息
        Message "chat",
        /// 简介
        Info "info",
        /// 链接
        Link "link",
        /// 分享
        Share "upload",
        /// 退出群
        Leave "log-out",
        /// 退出登录
        SignOut "log-out",
        /// 设置
        Settings "settings",
        /// 资料
        User "user",
        /// 更换头像
        ChangePhoto "camera",
        /// 收件箱
        Inbox "inbox",
        /// 外观：跟随系统
        Monitor "monitor",
        /// 外观：浅色
        Sun "sun",
        /// 外观：深色
        Moon "moon",
        /// 语言
        Globe "globe",
        /// 地图落点（发现的地图一段）
        MapPin "map-pin",
        /// 地图设置 · 幽灵模式（web DISCOVER_GLYPH.ghost）；主窗页头行的隐私眼开着（CellCode EyeOff）
        EyeOff "eye-off",
        /// 主窗页头行的隐私眼关着（CellCode Eye）
        Eye "eye",
        /// 主窗页头行的背景音开关（CellCode Music，同取 waveform 字形）
        Music "waveform",
        /// 支持
        Help "help-circle",
        /// 文档
        Docs "bookmark",
        /// 下载
        Download "download",
        /// 设置组：数据与外观
        Database "database",
        /// 设置：设备
        Devices "monitor",
        /// 设置：通知 / 取消免打扰（细线铃铛）
        Bell "bell",
        /// 免打扰（细线斜杠铃铛）
        BellOff "bell-off",
        /// 设置：隐私与安全
        Lock "lock",
        /// 设置：存储与数据
        Storage "database",
        /// 设置：语言
        Translate "translate",
        /// 交换
        Swap "refresh-alt",
        /// 我与他（关系回忆）
        Relation "heart",
        /// 话题
        List "list",
        /// 权限 / API 密钥
        Key "key",
        /// 管理员 / 纪律
        Shield "shield-check",
        /// 角色
        Badge "id-card",
        /// 描述
        Note "note",
        /// 定时任务
        Alarm "clock",
        /// 活动
        Activity "activity",
        /// 辅导
        Tutoring "book",
        /// 场景
        Bulb "bulb",
        /// 细胞页：系统提示词（web BUILD_GLYPH.prompt，pencil）
        Prompt "pencil",
        /// 细胞页：技能（web BUILD_GLYPH.skills，bolt-fill：字形本身是实心件，不是选中态）
        Skill "bolt-fill",
        /// 文件
        File "file",
        /// 输入卡工具条的表情（笑口大开的脸，与细胞的 smile 不共用）
        Emoji "emoji",
        /// 输入卡工具条的收藏
        Bookmark "bookmark",
        /// 输入卡工具条的截图
        Scissors "scissors",
        /// Windows 窗口钮的最大化（app 的 caption）
        Square "square",
        /// 存储页的照片一类（web SETTINGS_GLYPH.photo，image）
        Photo "image",
        /// 存储页的视频一类（web SETTINGS_GLYPH.video，video）
        Video "video",
        /// 语音
        Play "play",
        /// 全屏
        Fullscreen "maximize",
        /// 重播
        Replay "refresh",
        /// 放大
        ZoomIn "zoom-in",
        /// 缩小
        ZoomOut "zoom-out",
        /// 查看器的上一个
        PreviousMedia "chevron-left",
        /// 查看器的下一个
        NextMedia "chevron-right",
        /// 加载中的转圈（旋转由调用方给）
        Spinner "loader",
        /// 应用页设备切换：手机（web PhoneIcon）
        Phone "smartphone",
        /// 应用页：在外部浏览器打开（web ArrowRightUpIcon）
        ArrowRightUp "arrow-up-right",
        /// 右上外链箭头（web UserMenu 官网 / 下载外链，与 ArrowRightUp 同源 arrow-up-right.svg）
        ArrowUpRight "arrow-up-right",
        /// 应用页工具条：技术细节（web CodeIcon）
        Code "code",
        /// 应用页状态：出错（web CrossCircle）
        CrossCircle "close-circle",
        /// 后台管理：数据分析
        Analytics "chart-bar",
        /// 后台管理：云
        Cloud "cloud",
        /// 后台管理：AI（web SparkleIcon）
        Sparkle "bot",
        /// 后台管理：支付
        Payments "credit-card",
        /// 后台管理：SEO
        Seo "search",
        /// 展开的目录：技术细节文件树与侧栏段名行的开合两态（CellCode folder-open）
        FolderOpen "folder-open",
        /// 手机样机状态栏的 Wi-Fi
        Wifi "wifi",
        /// 朋友圈的赞（web HeartIcon）；已赞的实心由调用方按同一条轮廓填
        Heart "heart",
        /// 发送（web SendIcon：朋友圈评论框的圆钮）
        Send "send",
        /// 复制文本（web Clipboard：朋友圈两点菜单与评论菜单）
        Clipboard "copy",
        /// 工具胶囊（web task/tool-registry 的图标，同名同字形）：read_file
        ToolRead "search",
        /// write_file
        ToolWrite "file-plus",
        /// edit_file / ast_edit
        ToolEdit "pencil",
        /// file_stat
        ToolStat "info",
        /// execute_command
        Terminal "terminal",
        /// get_process_output
        ToolProcess "terminal",
        /// kill_process
        ToolKill "stop-circle",
        /// submit_plan
        ToolPlan "checklist",
        /// 轨迹的步骤做完了（web CheckOk）
        CheckOk "check-circle",
        /// 资源维度（web MODULE_ICON.resources，收纳箱）
        Resources "box",
        /// 下载弹窗：macOS 与 iOS 的剪影
        Apple "apple",
        /// 下载弹窗：Windows 的剪影
        Windows "windows",
        /// 下载弹窗：Android 的剪影
        Android "android",
        /// 侧栏通行证蜂槽的蜜蜂（Lucide Lab ISC，16 网格归一化）：蚀刻凹印与点亮态同一枚
        Bee "bee",
        /// Maker 输入框停止钮（CellCode Icon::Stop，实心方 square-fill）
        Stop "square-fill",
        /// Maker 回到最新浮动圆钮（CellCode Icon::ArrowDown）
        ArrowDown "arrow-down",
        /// Maker 输入框附件钮
        Paperclip "paperclip",
        /// Maker 工具字形：网页搜索
        Compass "compass",
        /// Maker 工具字形：计划
        Map "map",
        /// Maker 工具字形：技能 / 魔杖
        MagicWand "magic-wand",
        /// Maker 工具字形：通用命令回退
        Command "command",
        /// Maker 插话引导 / 迭代指标（线框闪电，区别于 Skill 的实心 bolt-fill）
        Bolt "bolt",
        /// Maker 错误与警告提示
        Alert "alert-circle",
        /// Maker 工具待执行状态
        CircleDashed "circle-dashed",
        /// Maker 回合改动文件卡与截断头
        FileText "file-text",
        /// Maker 回复分叉（Lucide git-fork ISC）
        Fork "git-fork",
        /// 二维码：个人名片与活动通行证
        QrCode "qr-code",
        /// 官方细胞：个人频道定位
        Navigation "navigation",
        /// 个人主页动作：语音通话（phone.svg）
        Call "phone",
        /// 个人主页 / 菜单：拉黑用户（user-blocked.svg）
        UserBlocked "user-blocked",
        /// Lucy 资料指纹页签（fingerprint.svg）
        Fingerprint "fingerprint",
        /// Lucy 资料任务页签与任务清单（与 ToolPlan 同源 checklist.svg）
        Checklist "checklist",
        /// Lucy 任务最近回合归档记录（archive.svg）
        Archive "archive",
        /// 暂停（Hugeicons Stroke Rounded pause，同 iOS 范式）
        Pause "pause",
        /// 向上折叠箭头（Hugeicons arrow-up-01）
        ChevronUp "chevron-up",
        /// 向右箭头（Hugeicons arrow-right-02）
        ArrowRight "arrow-right",
        /// 上下排序箭头（Hugeicons arrow-up-down）
        ArrowUpDown "arrow-up-down",
        /// 展开双向箭头（Hugeicons unfold-more）
        ChevronsUpDown "chevrons-up-down",
        /// 收起双向箭头（Hugeicons unfold-less）
        ChevronsDownUp "chevrons-down-up",
        /// 参数滑块设置（Hugeicons sliders-horizontal）
        Sliders "sliders",
        /// 层级/配置列表（Hugeicons layers-01）
        Layers "layers",
        /// 测速仪表盘（Hugeicons dashboard-speed-01）
        Gauge "gauge",
        /// 网络节点/拓扑（Hugeicons globe-02）
        Network "network",
        /// 诊断/智能优化星芒（Hugeicons sparkles）
        Sparkles "sparkles",
        /// 主题色板（Hugeicons paint-board）
        Palette "palette",
        /// 处理器核心（Hugeicons cpu）
        Cpu "cpu",
        /// 存储磁盘（Hugeicons hard-drive）
        HardDrive "hard-drive",
        /// 表格视图（Hugeicons table）
        Table "table",
        /// 收起左侧栏（Hugeicons sidebar-left-01）
        SidebarClose "sidebar-close",
        /// 展开右侧检视器（Hugeicons sidebar-right）
        SidebarRightOpen "sidebar-right-open",
        /// 收起右侧检视器（Hugeicons sidebar-right-01）
        SidebarRightClose "sidebar-right-close",
        /// 最小化/收拢（Hugeicons minimize-01）
        Minimize "minimize",
        /// 警告三角（Hugeicons alert-02）
        TriangleAlert "triangle-alert",
        /// 收藏星标（Hugeicons star）
        Star "star",
        /// 禁用/拦截（Hugeicons unavailable）
        Ban "ban",
        /// 重做（Hugeicons redo）
        Redo "redo",
        /// 打开书本/规则集（Hugeicons book-open-01）
        BookOpen "book-open",
        /// 竖向更多菜单（Hugeicons more-vertical）
        MoreVertical "more-vertical",
        /// GitHub 仓库（Hugeicons github）
        Github "github",
        /// 路由分支规则（Hugeicons git-branch）
        GitBranch "git-branch",
        /// 顺时针刷新（Hugeicons rotate-clockwise）
        RotateCw "rotate-cw",
        /// 定位当前节点（Hugeicons gps-01）
        Locate "locate",
        /// 列表视图（Hugeicons left-to-right-list-bullet）
        LayoutList "layout-list",
        /// 检视/抓包透视（Hugeicons search-visual）
        Inspect "inspect",
        /// 方框终端（Hugeicons computer-terminal-01）
        SquareTerminal "square-terminal",
    }
    "media/" in "media/" {
        /// 媒体播放（填充字形，icons/media）
        PlayFill "play",
        /// 媒体暂停（填充字形，icons/media）
        PauseFill "pause",
    }
    "brand/" in "brand/" {
        /// 单色矢量 Cell 标（icons/brand/cell.svg，currentColor，宽高比 740 : 521.72）：登录页的墨色标与通行证卡面的白标，随宿主染色；原色位图是 app_mark
        BrandMark "cell",
    }
}

impl Icon {
    /// 图标在资源源里的路径。
    pub fn path(self) -> &'static str {
        TABLE
            .iter()
            .find(|(i, ..)| *i == self)
            .map(|(_, p, _)| *p)
            .unwrap_or_default()
    }

    /// SVG 原文（粉尘离屏重画字形时读）
    pub fn bytes(self) -> &'static [u8] {
        TABLE
            .iter()
            .find(|(i, ..)| *i == self)
            .map(|(.., b)| *b)
            .unwrap_or_default()
    }

    /// 一枚图标：边长 size、色 color（字形按色着）
    pub fn el(self, size: f32, color: Hsla) -> Svg {
        svg()
            .path(self.path())
            .size(px(size))
            .flex_none()
            .text_color(color)
    }
}

/// 与 web AppMark、手机 cell-mark 同源的正式品牌位图，嵌入包内，不走网络。
const MARK_PATH: &str = "brand/cell-mark.png";
const MARK_BYTES: &[u8] = include_bytes!("../../assets/cell-mark.png");

/// 原色品牌标，不套主色；圆角按共享品牌比例裁切，不使用 Dock 图标的透明留白。
pub fn app_mark(size: f32) -> Img {
    img(MARK_PATH)
        .size(px(size))
        .rounded(px(
            size * crate::foundation::tokens::rail::BRAND_RADIUS_RATIO
        ))
        .flex_none()
}

/// 资源源：Cell Icons 在前，其余（gpui-kit 组件自带的 Lucide 图标）交给 gpui-kit 的默认资源
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((.., bytes)) = TABLE.iter().find(|(_, p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some((_, bytes)) = super::asset_tables::all().find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if path == MARK_PATH {
            return Ok(Some(Cow::Borrowed(MARK_BYTES)));
        }
        if let Some(bytes) = crate::foundation::flags::bytes(path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut out: Vec<SharedString> = TABLE
            .iter()
            .filter(|(_, p, _)| p.starts_with(path))
            .map(|(_, p, _)| (*p).into())
            .collect();
        out.extend(
            super::asset_tables::all()
                .filter(|(p, _)| p.starts_with(path))
                .map(|(p, _)| (*p).into()),
        );
        if MARK_PATH.starts_with(path) {
            out.push(MARK_PATH.into());
        }
        out.extend(
            crate::foundation::flags::paths()
                .filter(|p| p.starts_with(path))
                .map(SharedString::from),
        );
        out.extend(gpui_kit::assets::Assets.list(path)?);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::{Icon, TABLE};
    use core::prelude::v1::test;

    #[test]
    fn lucy_profile_and_preserved_icons_match_expected_paths() {
        assert_eq!(Icon::Fingerprint.path(), "icons/fingerprint.svg");
        assert_eq!(Icon::Checklist.path(), "icons/checklist.svg");
        assert_eq!(Icon::Archive.path(), "icons/archive.svg");
        assert_eq!(Icon::ToolPlan.path(), "icons/checklist.svg");
        assert_eq!(Icon::Discover.path(), "icons/search.svg");
        assert_eq!(Icon::Sparkle.path(), "icons/bot.svg");
        assert_eq!(Icon::Checklist.bytes(), Icon::ToolPlan.bytes());
    }

    #[test]
    fn every_registered_icon_has_non_empty_path_and_svg_bytes() {
        for (_, path, bytes) in TABLE {
            assert!(!path.is_empty());
            assert!(!bytes.is_empty());
        }
    }
}
