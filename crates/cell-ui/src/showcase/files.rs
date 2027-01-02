// [INPUT]: 依赖文件纸张、传输卡、共享行与输入框附件。
// [OUTPUT]: 提供文件类型、尺寸、传输状态与附件样本。
// [POS]: 文件分区用本地状态切换传输阶段。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

use crate::chat::{
    ATTACHMENT_CAPSULE_W, ATTACHMENT_FILE_W, ComposerAttachmentStrip, ComposerFileCapsule,
    ComposerMediaCapsule, FileCard, FileCardState, FilePaperSheet,
};
use crate::components::button::{Button, ButtonVariant};
use crate::components::segmented::{SegmentItem, Segmented};
use crate::components::shared_items::SharedRow;
use crate::components::toast::ToastKind;
use crate::foundation::control::ControlSize;
use crate::foundation::icons::Icon;
use crate::foundation::palette as c;
use crate::foundation::theme::ink;
use crate::foundation::tokens::{radius, space, width};
use crate::primitives::dsl::*;
use crate::primitives::skin;
use crate::primitives::surface::{Look, Surface};

use super::{ShowcaseCallbacks, ShowcaseState, section_header};

struct FileSpecimen {
    sample: &'static str,
    mime: Option<&'static str>,
    name: &'static str,
    ext_hint: &'static str,
}

struct FileCategory {
    title: &'static str,
    items: &'static [FileSpecimen],
}

const fn spec(sample: &'static str, name: &'static str, ext_hint: &'static str) -> FileSpecimen {
    FileSpecimen {
        sample,
        mime: None,
        name,
        ext_hint,
    }
}

const FILE_CATEGORIES: &[FileCategory] = &[
    FileCategory {
        title: "文档出版",
        items: &[
            spec("CrommaBP_202608.pdf", "PDF 文档", ".pdf"),
            spec("产品架构方案.docx", "Word 文档", ".doc .docx .rtf"),
            spec("整理说明.txt", "纯文本 TXT", ".txt .log"),
            spec("RELEASE.md", "Markdown", ".md .mdx"),
            spec("年度规划.pages", "Apple Pages", ".pages"),
        ],
    },
    FileCategory {
        title: "表格与数据",
        items: &[
            spec("季度财务表.xlsx", "Excel 表格", ".xlsx .xls"),
            spec("users_export.csv", "CSV 数据表", ".csv .tsv"),
            spec("预算明细.numbers", "Apple Numbers", ".numbers"),
            spec("schema_v17.sql", "数据库 SQL", ".sql .sqlite .db"),
        ],
    },
    FileCategory {
        title: "演示文稿",
        items: &[
            spec("融资路演.pptx", "PowerPoint", ".pptx .ppt"),
            spec("发布会主讲.key", "Apple Keynote", ".key"),
        ],
    },
    FileCategory {
        title: "压缩与安装包",
        items: &[
            spec("assets_pack.zip", "压缩归档包", ".zip .rar .7z .tar"),
            spec("Cell-Staging.dmg", "磁盘镜像 DMG", ".dmg .pkg .iso"),
            spec("cell-android.apk", "Android 安装包", ".apk .aab"),
            spec("Cell-iOS.ipa", "应用安装程序", ".ipa .exe .msi"),
        ],
    },
    FileCategory {
        title: "代码与配置",
        items: &[
            spec("im_server.rs", "程序源码", ".rs .ts .go .py"),
            spec("manifest.json", "JSON 数据", ".json .jsonl"),
            spec("compose.yaml", "配置清单", ".yaml .toml .xml"),
            spec("eval_report.ipynb", "Jupyter 笔记本", ".ipynb"),
        ],
    },
    FileCategory {
        title: "多媒体与设计",
        items: &[
            spec("hero_cover.png", "图像文件", ".png .jpg .webp"),
            spec("product_demo.mp4", "视频文件", ".mp4 .mov .webm"),
            spec("voice_memo.mp3", "音频文件", ".mp3 .wav .flac"),
            spec("cell_ui.fig", "设计源稿", ".fig .sketch .psd"),
            spec("handbook.epub", "电子书刊", ".epub .mobi"),
            spec("GoogleSansFlex.otf", "字体文件", ".otf .ttf .woff2"),
        ],
    },
    FileCategory {
        title: "通用回退与 MIME 兜底",
        items: &[
            spec("archive_backup.dat", "未知后缀回退", ".dat → DAT"),
            spec("README", "无后缀回退", "README → FILE"),
            FileSpecimen {
                sample: "monthly_statement",
                mime: Some("application/pdf"),
                name: "MIME 兜底解析",
                ext_hint: "application/pdf → PDF",
            },
        ],
    },
];

const SIZE_SAMPLES: [&str; 10] = [
    "CrommaBP_202608.pdf",
    "整理说明.txt",
    "产品架构方案.docx",
    "季度财务表.xlsx",
    "融资路演.pptx",
    "assets_pack.zip",
    "im_server.rs",
    "cell_ui.fig",
    "product_demo.mp4",
    "README",
];

struct ProgressStage {
    id: &'static str,
    label: &'static str,
    meta: &'static str,
    hint: &'static str,
    state: FileCardState,
    tabular: bool,
}

const PROGRESS_STAGES: [ProgressStage; 4] = [
    ProgressStage {
        id: "remote",
        label: "未下载",
        meta: "8.9 MB",
        hint: "Remote 态：点击卡片或下载图标开始传输",
        state: FileCardState::Remote,
        tabular: false,
    },
    ProgressStage {
        id: "p32",
        label: "传输 32%",
        meta: "2.8 / 8.9 MB",
        hint: "Transferring 态：径向进度环 + 等宽字节，点 × 取消传输",
        state: FileCardState::Transferring { progress: 0.32 },
        tabular: true,
    },
    ProgressStage {
        id: "p74",
        label: "传输 74%",
        meta: "6.6 / 8.9 MB",
        hint: "Transferring 态：气泡主体禁用点击防误触，点 × 取消",
        state: FileCardState::Transferring { progress: 0.74 },
        tabular: true,
    },
    ProgressStage {
        id: "cached",
        label: "已缓存",
        meta: "8.9 MB",
        hint: "Cached 态：干净折角纸张 + 独立可点击定位链接",
        state: FileCardState::Cached,
        tabular: false,
    },
];

const REVEAL_LABEL: &str = if cfg!(target_os = "macos") {
    "在访达中显示"
} else {
    "在文件夹中显示"
};

fn clamp_progress(idx: usize) -> usize {
    if idx < PROGRESS_STAGES.len() { idx } else { 0 }
}

fn progress_index_of(id: &str) -> usize {
    PROGRESS_STAGES.iter().position(|s| s.id == id).unwrap_or(0)
}

/// 窗口底托盘（WINDOW + 1px 发丝边，确保明暗双态下实体折角纸张轮廓清晰）
fn window_stage(cx: &App) -> Surface<Div> {
    vstack_full(space::_16).p_n(space::_20).squircle_look(
        radius::SURFACE,
        Look::new()
            .fill(ink(c::WINDOW, cx))
            .border(1.0, skin::hairline(cx)),
    )
}

fn specimen_tile(item: &FileSpecimen, cx: &App) -> Surface<Div> {
    let mut sheet = FilePaperSheet::new(item.sample);
    if let Some(mime) = item.mime {
        sheet = sheet.mime(Some(mime));
    }
    vstack(space::_10)
        .items_center()
        .w_n(138.0)
        .pxy(space::_12, space::_14)
        .squircle_look(
            radius::CARD,
            Look::new()
                .fill(ink(c::CARD, cx))
                .border(1.0, skin::hairline_subtle(cx)),
        )
        .child(sheet)
        .child(
            vstack(space::_2)
                .items_center()
                .w_full()
                .child(trunc_label(
                    item.name,
                    style::LABEL_MEDIUM,
                    c::FOREGROUND,
                    cx,
                ))
                .child(
                    div()
                        .w_full()
                        .text_center()
                        .mono()
                        .type_style(style::CAPTION)
                        .faint_fg(cx)
                        .truncate_line()
                        .child(item.ext_hint),
                ),
        )
}

fn render_matrix(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let categories = FILE_CATEGORIES.iter().map(|cat| {
        vstack_full(space::_10)
            .child(
                hstack(space::_8)
                    .child(label(cat.title, style::BASE_MEDIUM, cx))
                    .child(faint_label(
                        format!("{} 项", cat.items.len()),
                        style::CAPTION.tabular(),
                        cx,
                    )),
            )
            .child(window_stage(cx).child(
                wrap_row(space::_12).children(cat.items.iter().map(|item| specimen_tile(item, cx))),
            ))
    });

    vstack_full(space::_16)
        .child(section_header(
            "files-matrix",
            "25 类同构折角纸张 + 回退（FilePaperSheet）",
            "FilePaperSheet",
            cb.on_toast.clone(),
            cx,
        ))
        .children(categories)
}

fn render_sizes(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let line = skin::hairline_subtle(cx);
    let tier_row = |title: &'static str, dim: &'static str, compact: bool| {
        wrap_row(space::_16)
            .w_full()
            .justify_between()
            .pxy(space::_16, space::_14)
            .squircle_look(
                radius::CARD,
                Look::new().fill(ink(c::CARD, cx)).border(1.0, line),
            )
            .child(
                vstack(space::_2)
                    .min_w_n(width::_160)
                    .child(label(title, style::LABEL_MEDIUM, cx))
                    .child(
                        div()
                            .mono()
                            .type_style(style::CAPTION)
                            .muted_fg(cx)
                            .child(dim),
                    ),
            )
            .child(
                wrap_row(space::_12).children(SIZE_SAMPLES.into_iter().map(|name| {
                    let sheet = FilePaperSheet::new(name);
                    if compact { sheet.compact() } else { sheet }
                })),
            )
    };

    vstack_full(space::_16)
        .child(section_header(
            "files-sizes",
            "桌面双档尺寸同构（标准 · 紧凑）",
            "FilePaperSheet::compact",
            cb.on_toast.clone(),
            cx,
        ))
        .child(
            window_stage(cx)
                .child(tier_row("标准档 · 聊天文件卡", "44 × 58 · FileCard", false))
                .child(tier_row(
                    "紧凑档 · 共享与搜索行",
                    "32 × 42 · SharedRow",
                    true,
                )),
        )
}

fn render_file_cards(state: &ShowcaseState, cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let stage_idx = clamp_progress(state.file_progress);
    let stage = &PROGRESS_STAGES[stage_idx];
    let next_idx = (stage_idx + 1) % PROGRESS_STAGES.len();
    let upd_seg = cb.on_update_state.clone();
    let upd_next = cb.on_update_state.clone();

    let toolbar = wrap_row(space::_12)
        .justify_between()
        .child(
            Segmented::new(
                "ds-file-progress-seg",
                PROGRESS_STAGES
                    .iter()
                    .map(|s| SegmentItem::new(s.id, s.label))
                    .collect(),
                stage.id,
            )
            .on_change(move |val, w, cx| {
                let next = progress_index_of(val.as_ref());
                upd_seg(Box::new(move |s| s.file_progress = next), w, cx);
            }),
        )
        .child(
            Button::new("ds-file-progress-next")
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Small)
                .icon(Icon::Swap)
                .label("切换下一态")
                .on_click(move |_, w, cx| {
                    upd_next(Box::new(move |s| s.file_progress = next_idx), w, cx)
                }),
        );

    let mut live_card = FileCard::new("ds-file-live-card", "CrommaBP_202608.pdf", stage.meta)
        .state(stage.state)
        .meta_tabular(stage.tabular)
        .time(Some("10:48".into()));

    match stage.state {
        FileCardState::Remote => {
            let upd_open = cb.on_update_state.clone();
            let upd_icon = cb.on_update_state.clone();
            live_card = live_card
                .on_open(move |_, w, cx| upd_open(Box::new(|s| s.file_progress = 1), w, cx))
                .on_icon_click(move |_, w, cx| upd_icon(Box::new(|s| s.file_progress = 1), w, cx));
        }
        FileCardState::Transferring { .. } => {
            let upd_cancel = cb.on_update_state.clone();
            let toast_cancel = cb.on_toast.clone();
            live_card = live_card.on_icon_click(move |_, w, cx| {
                upd_cancel(Box::new(|s| s.file_progress = 0), w, cx);
                toast_cancel(ToastKind::Info, "已取消传输，回到 Remote 态".into(), w, cx);
            });
        }
        FileCardState::Cached => {
            let toast_open = cb.on_toast.clone();
            let toast_icon = cb.on_toast.clone();
            let toast_reveal = cb.on_toast.clone();
            live_card = live_card
                .action_label(Some(REVEAL_LABEL))
                .on_open(move |_, w, cx| {
                    toast_open(
                        ToastKind::Info,
                        "触发 on_open：CrommaBP_202608.pdf".into(),
                        w,
                        cx,
                    )
                })
                .on_icon_click(move |_, w, cx| {
                    toast_icon(
                        ToastKind::Info,
                        "触发 on_icon_click：CrommaBP_202608.pdf".into(),
                        w,
                        cx,
                    )
                })
                .on_action(move |_, w, cx| {
                    toast_reveal(
                        ToastKind::Info,
                        format!("触发 on_action：{REVEAL_LABEL}").into(),
                        w,
                        cx,
                    )
                });
        }
    }

    let wrap_card = |card: FileCard| {
        div()
            .flex_1()
            .min_w_n(width::_240)
            .max_w_n(width::_380)
            .child(card)
    };

    let live_stage = window_stage(cx).child(
        wrap_row(space::_16)
            .w_full()
            .justify_between()
            .child(wrap_card(live_card))
            .child(
                grow_col_gap(space::_4)
                    .min_w_n(width::_200)
                    .max_w_full()
                    .child(label(
                        format!("交互态：{}", stage.label),
                        style::LABEL_MEDIUM,
                        cx,
                    ))
                    .child(muted_label(stage.hint, style::NOTE, cx)),
            ),
    );

    let toast_reveal_fig = cb.on_toast.clone();
    let toast_open_fig = cb.on_toast.clone();
    let toast_open_long = cb.on_toast.clone();
    let toast_open_mime = cb.on_toast.clone();

    let specimen_cards = window_stage(cx)
        .child(muted_label(
            "三态与边界变体：未下载 · 传输中 · 已缓存 · 超长中间省略 · 无后缀 MIME · 未知回退",
            style::CAPTION_MEDIUM,
            cx,
        ))
        .child(
            wrap_row(space::_14)
                .w_full()
                .child(wrap_card(
                    FileCard::new("ds-file-spec-remote", "Cell_架构方案.docx", "2.4 MB")
                        .state(FileCardState::Remote)
                        .time(Some("10:49".into())),
                ))
                .child(wrap_card(
                    FileCard::new("ds-file-spec-xfer", "Q4_营收模型.xlsx", "1.2 / 1.8 MB")
                        .state(FileCardState::Transferring { progress: 0.64 })
                        .meta_tabular(true)
                        .time(Some("10:50".into())),
                ))
                .child(wrap_card(
                    FileCard::new("ds-file-spec-cached", "Cell_Design_v3.fig", "14.6 MB")
                        .state(FileCardState::Cached)
                        .action_label(Some(REVEAL_LABEL))
                        .time(Some("10:51".into()))
                        .on_open(move |_, w, cx| {
                            toast_open_fig(
                                ToastKind::Info,
                                "触发 on_open：Cell_Design_v3.fig".into(),
                                w,
                                cx,
                            )
                        })
                        .on_action(move |_, w, cx| {
                            toast_reveal_fig(
                                ToastKind::Info,
                                format!("触发 on_action：{REVEAL_LABEL}").into(),
                                w,
                                cx,
                            )
                        }),
                ))
                .child(wrap_card(
                    FileCard::new(
                        "ds-file-spec-long",
                        "Cell_Release_2026_Architecture_Specification_Final_v12.pdf",
                        "12.4 MB",
                    )
                    .state(FileCardState::Cached)
                    .time(Some("10:52".into()))
                    .on_open(move |_, w, cx| {
                        toast_open_long(
                            ToastKind::Info,
                            "超长文件名自动中间省略保后缀".into(),
                            w,
                            cx,
                        )
                    }),
                ))
                .child(wrap_card(
                    FileCard::new("ds-file-spec-mime", "monthly_statement", "680 KB")
                        .mime(Some("application/pdf"))
                        .state(FileCardState::Cached)
                        .time(Some("10:53".into()))
                        .on_open(move |_, w, cx| {
                            toast_open_mime(
                                ToastKind::Info,
                                "无后缀文件经 MIME 解析为 PDF 纸张".into(),
                                w,
                                cx,
                            )
                        }),
                ))
                .child(wrap_card(
                    FileCard::new("ds-file-spec-dat", "telemetry.dat", "312 KB")
                        .state(FileCardState::Remote)
                        .time(Some("10:54".into())),
                ))
                .child(wrap_card(
                    FileCard::new("ds-file-spec-makefile", "Makefile", "4 KB")
                        .state(FileCardState::Cached)
                        .time(Some("10:55".into())),
                )),
        );

    vstack_full(space::_16)
        .child(section_header(
            "files-card",
            "三态聊天文件卡（FileCard · FileCardState）",
            "FileCard",
            cb.on_toast.clone(),
            cx,
        ))
        .child(toolbar)
        .child(live_stage)
        .child(specimen_cards)
}

fn render_shared_rows(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let entries = [
        ("CrommaBP_202608.pdf", "8.9 MB · 今天 10:48"),
        ("季度财务表.xlsx", "1.8 MB · 昨天 18:20"),
        ("im_server.rs", "42 KB · 周三 14:05"),
        ("README", "4 KB · 无后缀回退"),
    ];
    let rows = entries.into_iter().enumerate().map(|(i, (name, sub))| {
        let toast = cb.on_toast.clone();
        SharedRow::new(
            ("ds-file-shared", i),
            FilePaperSheet::new(name).compact(),
            name,
        )
        .bare_tile(true)
        .subtitle(sub)
        .on_click(move |_, w, cx| {
            toast(
                ToastKind::Info,
                format!("预览共享文件行：{name}").into(),
                w,
                cx,
            )
        })
    });

    vstack_full(space::_16)
        .child(section_header(
            "files-shared",
            "共享文件列表行（SharedRow · bare_tile）",
            "SharedRow",
            cb.on_toast.clone(),
            cx,
        ))
        .child(
            divided_col(rows, space::_12, cx)
                .p_n(space::_8)
                .squircle_look(
                    radius::SURFACE,
                    Look::new()
                        .fill(ink(c::CARD, cx))
                        .border(1.0, skin::hairline(cx)),
                ),
        )
}

fn render_composer_strip(cb: &ShowcaseCallbacks, cx: &App) -> Div {
    let make_remove = |name: &'static str| {
        let toast = cb.on_toast.clone();
        move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
            toast(
                ToastKind::Info,
                format!("触发 on_remove：{name}").into(),
                w,
                cx,
            );
        }
    };
    let toast_edit = cb.on_toast.clone();

    let strip = ComposerAttachmentStrip::new("ds-files-att-strip")
        .tile(
            "ds-files-att-t1",
            ATTACHMENT_FILE_W,
            ComposerFileCapsule::new("ds-files-att-f1", "产品架构方案.docx")
                .on_remove(make_remove("产品架构方案.docx")),
        )
        .tile(
            "ds-files-att-t2",
            ATTACHMENT_FILE_W,
            ComposerFileCapsule::new("ds-files-att-f2", "assets_pack.zip")
                .processing(true)
                .on_remove(make_remove("assets_pack.zip")),
        )
        .tile(
            "ds-files-att-t3",
            ATTACHMENT_FILE_W,
            ComposerFileCapsule::new("ds-files-att-f3", "Interview.m4a")
                .icon(Icon::Music)
                .note(Some("3:07".into()))
                .focused(true)
                .on_remove(make_remove("Interview.m4a")),
        )
        .tile(
            "ds-files-att-t4",
            ATTACHMENT_CAPSULE_W,
            ComposerMediaCapsule::new("ds-files-att-m1")
                .on_edit(move |_, w, cx| {
                    toast_edit(ToastKind::Info, "触发 on_edit：待发图片占位".into(), w, cx)
                })
                .on_remove(make_remove("待发图片占位")),
        )
        .tile(
            "ds-files-att-t5",
            ATTACHMENT_CAPSULE_W,
            ComposerMediaCapsule::new("ds-files-att-m2")
                .video(true)
                .processing(true)
                .on_remove(make_remove("待发视频处理中")),
        );

    vstack_full(space::_16)
        .child(section_header(
            "files-composer",
            "待发附件胶囊条（ComposerAttachmentStrip）",
            "ComposerFileCapsule",
            cb.on_toast.clone(),
            cx,
        ))
        .child(
            vstack_full(space::_10)
                .p_n(space::_20)
                .squircle_look(
                    radius::SURFACE,
                    Look::new()
                        .fill(ink(c::CARD, cx))
                        .border(1.0, skin::hairline(cx)),
                )
                .child(muted_label(
                    "56px 全圆角文件与媒体胶囊，含处理中加载态与 CARD 左右渐隐软边",
                    style::CAPTION_MEDIUM,
                    cx,
                ))
                .child(strip),
        )
}

pub(super) fn render(state: &ShowcaseState, cb: &ShowcaseCallbacks, cx: &App) -> Div {
    vstack_full(space::_24)
        .child(render_matrix(cb, cx))
        .child(render_sizes(cb, cx))
        .child(render_file_cards(state, cb, cx))
        .child(render_shared_rows(cb, cx))
        .child(render_composer_strip(cb, cx))
}
