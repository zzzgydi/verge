//! Static Kubai Line icon geometry and motion definitions.
//!
//! Source: https://github.com/kubai087/kubai-icons (`icons-line/*.json`).
//! Licensed under the MIT License:
//! Copyright (c) 2026 Kubai087 and the Kubai Icons contributors.

use super::schema::{
    ClipKind, FromSpec, FxKind, FxSpec, FxTarget, KeysSpec, LineClip, LineIconDef, LineLayer,
    LineSnapshot,
};

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KubaiLineIcon {
    LayoutDashboard,
    Globe,
    FileText,
    File,
    BookOpen,
    Network,
    SquareTerminal,
    Settings,
    PanelLeftOpen,
    PanelLeftClose,
}

impl KubaiLineIcon {
    #[cfg(test)]
    pub const ALL: &'static [Self] = &[
        Self::LayoutDashboard,
        Self::Globe,
        Self::FileText,
        Self::File,
        Self::BookOpen,
        Self::Network,
        Self::SquareTerminal,
        Self::Settings,
        Self::PanelLeftOpen,
        Self::PanelLeftClose,
    ];

    pub const fn def(self) -> &'static LineIconDef {
        match self {
            Self::LayoutDashboard => &LAYOUT_DASHBOARD,
            Self::Globe => &GLOBE,
            Self::FileText => &FILE_TEXT,
            Self::File => &FILE,
            Self::BookOpen => &BOOK_OPEN,
            Self::Network => &NETWORK,
            Self::SquareTerminal => &SQUARE_TERMINAL,
            Self::Settings => &SETTINGS,
            Self::PanelLeftOpen => &PANEL_LEFT_OPEN,
            Self::PanelLeftClose => &PANEL_LEFT_CLOSE,
        }
    }
}

const LAYOUT_DASHBOARD: LineIconDef = LineIconDef {
    name: "layout-dashboard",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["hl"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_y: &[-2.5, 0.3],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["hr"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_y: &[2.5, -0.3],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[
        LineSnapshot {
            stroke: 2.0,
            outline: &[
                LineLayer {
                    path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                    key: "frame",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 5L12 19",
                    key: "v",
                    part: Some("#1"),
                    lit: true,
                    host: Some("frame"),
                    clips: &[LineClip {
                        key: "frame",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M3 15L12 15",
                    key: "hl",
                    part: Some("#2"),
                    lit: true,
                    host: Some("frame"),
                    clips: &[LineClip {
                        key: "frame",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 9L21 9",
                    key: "hr",
                    part: Some("#3"),
                    lit: true,
                    host: Some("frame"),
                    clips: &[LineClip {
                        key: "frame",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                    key: "frame",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 6L12 18",
                    key: "v",
                    part: Some("#1"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M4.05 15L12 15",
                    key: "hl",
                    part: Some("#2"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 9L19.95 9",
                    key: "hr",
                    part: Some("#3"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 1.5,
            outline: &[
                LineLayer {
                    path_data: "M1.75 10.05C1.75 7.45 1.75 5.8 2.775 4.775C3.8 3.75 5.45 3.75 8.05 3.75L15.95 3.75C18.55 3.75 20.2 3.75 21.225 4.775C22.25 5.8 22.25 7.45 22.25 10.05L22.25 13.95C22.25 16.55 22.25 18.2 21.225 19.225C20.2 20.25 18.55 20.25 15.95 20.25L8.05 20.25C5.45 20.25 3.8 20.25 2.775 19.225C1.75 18.2 1.75 16.55 1.75 13.95Z",
                    key: "frame",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 4.5L12 19.5",
                    key: "v",
                    part: Some("#1"),
                    lit: true,
                    host: Some("frame"),
                    clips: &[LineClip {
                        key: "frame",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M2.5 15L12 15",
                    key: "hl",
                    part: Some("#2"),
                    lit: true,
                    host: Some("frame"),
                    clips: &[LineClip {
                        key: "frame",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 9L21.5 9",
                    key: "hr",
                    part: Some("#3"),
                    lit: true,
                    host: Some("frame"),
                    clips: &[LineClip {
                        key: "frame",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M1.75 10.05C1.75 7.45 1.75 5.8 2.775 4.775C3.8 3.75 5.45 3.75 8.05 3.75L15.95 3.75C18.55 3.75 20.2 3.75 21.225 4.775C22.25 5.8 22.25 7.45 22.25 10.05L22.25 13.95C22.25 16.55 22.25 18.2 21.225 19.225C20.2 20.25 18.55 20.25 15.95 20.25L8.05 20.25C5.45 20.25 3.8 20.25 2.775 19.225C1.75 18.2 1.75 16.55 1.75 13.95Z",
                    key: "frame",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 5.25L12 18.75",
                    key: "v",
                    part: Some("#1"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M3.3 15L12 15",
                    key: "hl",
                    part: Some("#2"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 9L20.7 9",
                    key: "hr",
                    part: Some("#3"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 2.5,
            outline: &[
                LineLayer {
                    path_data: "M2.25 9.65C2.25 7.421 2.25 6.007 3.129 5.129C4.007 4.25 5.421 4.25 7.65 4.25L16.35 4.25C18.579 4.25 19.993 4.25 20.871 5.129C21.75 6.007 21.75 7.421 21.75 9.65L21.75 14.35C21.75 16.579 21.75 17.993 20.871 18.871C19.993 19.75 18.579 19.75 16.35 19.75L7.65 19.75C5.421 19.75 4.007 19.75 3.129 18.871C2.25 17.993 2.25 16.579 2.25 14.35Z",
                    key: "frame",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 5.5L12 18.5",
                    key: "v",
                    part: Some("#1"),
                    lit: true,
                    host: Some("frame"),
                    clips: &[LineClip {
                        key: "frame",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M3.5 15L12 15",
                    key: "hl",
                    part: Some("#2"),
                    lit: true,
                    host: Some("frame"),
                    clips: &[LineClip {
                        key: "frame",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 9L20.5 9",
                    key: "hr",
                    part: Some("#3"),
                    lit: true,
                    host: Some("frame"),
                    clips: &[LineClip {
                        key: "frame",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M2.25 9.65C2.25 7.421 2.25 6.007 3.129 5.129C4.007 4.25 5.421 4.25 7.65 4.25L16.35 4.25C18.579 4.25 19.993 4.25 20.871 5.129C21.75 6.007 21.75 7.421 21.75 9.65L21.75 14.35C21.75 16.579 21.75 17.993 20.871 18.871C19.993 19.75 18.579 19.75 16.35 19.75L7.65 19.75C5.421 19.75 4.007 19.75 3.129 18.871C2.25 17.993 2.25 16.579 2.25 14.35Z",
                    key: "frame",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 6.75L12 17.25",
                    key: "v",
                    part: Some("#1"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M4.8 15L12 15",
                    key: "hl",
                    part: Some("#2"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 9L19.2 9",
                    key: "hr",
                    part: Some("#3"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
    ],
};

const GLOBE: LineIconDef = LineIconDef {
    name: "globe",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["west"], &["east"], &["back"]]),
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Turn {
            longitudes: &[-30.51, 30.51, -91.53],
            step_deg: 61.02,
            duration_ms: 900.0,
            edge_deg: [66.0, 90.0],
            fill_edge_deg: Some([38.0, 54.0]),
        },
    }],
    snapshots: &[
        LineSnapshot {
            stroke: 2.0,
            outline: &[
                LineLayer {
                    path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                    key: "ring",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 2A4.95 10 0 0 0 12 22",
                    key: "west",
                    part: Some("meridian"),
                    lit: true,
                    host: Some("ring"),
                    clips: &[LineClip {
                        key: "ring",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 2A4.95 10 0 0 1 12 22",
                    key: "east",
                    part: Some("meridian"),
                    lit: true,
                    host: Some("ring"),
                    clips: &[LineClip {
                        key: "ring",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M2.25 12L21.75 12",
                    key: "equator",
                    part: Some("#3"),
                    lit: true,
                    host: Some("ring"),
                    clips: &[LineClip {
                        key: "ring",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 2A9.747 10 0 0 0 12 22",
                    key: "back",
                    part: Some("meridian"),
                    lit: true,
                    ghost: true,
                    host: Some("ring"),
                    clips: &[LineClip {
                        key: "ring",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M2 12A10 10 0 1 1 22 12A10 10 0 1 1 2 12Z",
                    key: "ring",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 4A4.427 8 0 0 0 12 20",
                    key: "west",
                    part: Some("meridian"),
                    host: Some("ring"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 4A4.427 8 0 0 1 12 20",
                    key: "east",
                    part: Some("meridian"),
                    host: Some("ring"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M4.05 12L19.95 12",
                    key: "equator",
                    part: Some("#3"),
                    host: Some("ring"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 4A8.718 8 0 0 0 12 20",
                    key: "back",
                    part: Some("meridian"),
                    ghost: true,
                    host: Some("ring"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 1.5,
            outline: &[
                LineLayer {
                    path_data: "M1.75 12A10.25 10.25 0 1 1 22.25 12A10.25 10.25 0 1 1 1.75 12Z",
                    key: "ring",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 1.75A4.95 10.25 0 0 0 12 22.25",
                    key: "west",
                    part: Some("meridian"),
                    lit: true,
                    host: Some("ring"),
                    clips: &[LineClip {
                        key: "ring",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 1.75A4.95 10.25 0 0 1 12 22.25",
                    key: "east",
                    part: Some("meridian"),
                    lit: true,
                    host: Some("ring"),
                    clips: &[LineClip {
                        key: "ring",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M2 12L22 12",
                    key: "equator",
                    part: Some("#3"),
                    lit: true,
                    host: Some("ring"),
                    clips: &[LineClip {
                        key: "ring",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 1.75A9.747 10.25 0 0 0 12 22.25",
                    key: "back",
                    part: Some("meridian"),
                    lit: true,
                    ghost: true,
                    host: Some("ring"),
                    clips: &[LineClip {
                        key: "ring",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M1.75 12A10.25 10.25 0 1 1 22.25 12A10.25 10.25 0 1 1 1.75 12Z",
                    key: "ring",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 3.25A4.573 8.75 0 0 0 12 20.75",
                    key: "west",
                    part: Some("meridian"),
                    host: Some("ring"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 3.25A4.573 8.75 0 0 1 12 20.75",
                    key: "east",
                    part: Some("meridian"),
                    host: Some("ring"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M3.3 12L20.7 12",
                    key: "equator",
                    part: Some("#3"),
                    host: Some("ring"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 3.25A9.005 8.75 0 0 0 12 20.75",
                    key: "back",
                    part: Some("meridian"),
                    ghost: true,
                    host: Some("ring"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 2.5,
            outline: &[
                LineLayer {
                    path_data: "M2.25 12A9.75 9.75 0 1 1 21.75 12A9.75 9.75 0 1 1 2.25 12Z",
                    key: "ring",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 2.25A4.95 9.75 0 0 0 12 21.75",
                    key: "west",
                    part: Some("meridian"),
                    lit: true,
                    host: Some("ring"),
                    clips: &[LineClip {
                        key: "ring",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 2.25A4.95 9.75 0 0 1 12 21.75",
                    key: "east",
                    part: Some("meridian"),
                    lit: true,
                    host: Some("ring"),
                    clips: &[LineClip {
                        key: "ring",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M2.5 12L21.5 12",
                    key: "equator",
                    part: Some("#3"),
                    lit: true,
                    host: Some("ring"),
                    clips: &[LineClip {
                        key: "ring",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 2.25A9.747 9.75 0 0 0 12 21.75",
                    key: "back",
                    part: Some("meridian"),
                    lit: true,
                    ghost: true,
                    host: Some("ring"),
                    clips: &[LineClip {
                        key: "ring",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M2.25 12A9.75 9.75 0 1 1 21.75 12A9.75 9.75 0 1 1 2.25 12Z",
                    key: "ring",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 4.75A4.268 7.25 0 0 0 12 19.25",
                    key: "west",
                    part: Some("meridian"),
                    host: Some("ring"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 4.75A4.268 7.25 0 0 1 12 19.25",
                    key: "east",
                    part: Some("meridian"),
                    host: Some("ring"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M4.8 12L19.2 12",
                    key: "equator",
                    part: Some("#3"),
                    host: Some("ring"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 4.75A8.405 7.25 0 0 0 12 19.25",
                    key: "back",
                    part: Some("meridian"),
                    ghost: true,
                    host: Some("ring"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
    ],
};

const FILE_TEXT: LineIconDef = LineIconDef {
    name: "file-text",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["l1"], &["l2"], &["l3"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Draw { stagger_ms: 150.0 },
    }],
    snapshots: &[
        LineSnapshot {
            stroke: 2.0,
            outline: &[
                LineLayer {
                    path_data: "M4 7.85C4 5.435 4 3.904 4.952 2.952C5.904 2 7.435 2 9.85 2L14.15 2C16.565 2 18.096 2 19.048 2.952C20 3.904 20 5.435 20 7.85L20 16.15C20 18.565 20 20.096 19.048 21.048C18.096 22 16.565 22 14.15 22L9.85 22C7.435 22 5.904 22 4.952 21.048C4 20.096 4 18.565 4 16.15Z",
                    key: "page",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M8 8L16 8",
                    key: "l1",
                    part: Some("#1"),
                    lit: true,
                    host: Some("page"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M8 12L16 12",
                    key: "l2",
                    part: Some("#2"),
                    lit: true,
                    host: Some("page"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M8 16L12.4 16",
                    key: "l3",
                    part: Some("#3"),
                    lit: true,
                    host: Some("page"),
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M4 7.85C4 5.435 4 3.904 4.952 2.952C5.904 2 7.435 2 9.85 2L14.15 2C16.565 2 18.096 2 19.048 2.952C20 3.904 20 5.435 20 7.85L20 16.15C20 18.565 20 20.096 19.048 21.048C18.096 22 16.565 22 14.15 22L9.85 22C7.435 22 5.904 22 4.952 21.048C4 20.096 4 18.565 4 16.15Z",
                    key: "page",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M8 8L16 8",
                    key: "l1",
                    part: Some("#1"),
                    host: Some("page"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M8 12L16 12",
                    key: "l2",
                    part: Some("#2"),
                    host: Some("page"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M8 16L12.4 16",
                    key: "l3",
                    part: Some("#3"),
                    host: Some("page"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 1.5,
            outline: &[
                LineLayer {
                    path_data: "M3.75 8.05C3.75 5.45 3.75 3.8 4.775 2.775C5.8 1.75 7.45 1.75 10.05 1.75L13.95 1.75C16.55 1.75 18.2 1.75 19.225 2.775C20.25 3.8 20.25 5.45 20.25 8.05L20.25 15.95C20.25 18.55 20.25 20.2 19.225 21.225C18.2 22.25 16.55 22.25 13.95 22.25L10.05 22.25C7.45 22.25 5.8 22.25 4.775 21.225C3.75 20.2 3.75 18.55 3.75 15.95Z",
                    key: "page",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M7.25 8L16.75 8",
                    key: "l1",
                    part: Some("#1"),
                    lit: true,
                    host: Some("page"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M7.25 12L16.75 12",
                    key: "l2",
                    part: Some("#2"),
                    lit: true,
                    host: Some("page"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M7.25 16L12.475 16",
                    key: "l3",
                    part: Some("#3"),
                    lit: true,
                    host: Some("page"),
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M3.75 8.05C3.75 5.45 3.75 3.8 4.775 2.775C5.8 1.75 7.45 1.75 10.05 1.75L13.95 1.75C16.55 1.75 18.2 1.75 19.225 2.775C20.25 3.8 20.25 5.45 20.25 8.05L20.25 15.95C20.25 18.55 20.25 20.2 19.225 21.225C18.2 22.25 16.55 22.25 13.95 22.25L10.05 22.25C7.45 22.25 5.8 22.25 4.775 21.225C3.75 20.2 3.75 18.55 3.75 15.95Z",
                    key: "page",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M7.25 8L16.75 8",
                    key: "l1",
                    part: Some("#1"),
                    host: Some("page"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M7.25 12L16.75 12",
                    key: "l2",
                    part: Some("#2"),
                    host: Some("page"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M7.25 16L12.475 16",
                    key: "l3",
                    part: Some("#3"),
                    host: Some("page"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 2.5,
            outline: &[
                LineLayer {
                    path_data: "M4.25 7.65C4.25 5.421 4.25 4.007 5.129 3.129C6.007 2.25 7.421 2.25 9.65 2.25L14.35 2.25C16.579 2.25 17.993 2.25 18.871 3.129C19.75 4.007 19.75 5.421 19.75 7.65L19.75 16.35C19.75 18.579 19.75 19.993 18.871 20.871C17.993 21.75 16.579 21.75 14.35 21.75L9.65 21.75C7.421 21.75 6.007 21.75 5.129 20.871C4.25 19.993 4.25 18.579 4.25 16.35Z",
                    key: "page",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M8.75 8L15.25 8",
                    key: "l1",
                    part: Some("#1"),
                    lit: true,
                    host: Some("page"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M8.75 12L15.25 12",
                    key: "l2",
                    part: Some("#2"),
                    lit: true,
                    host: Some("page"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M8.75 16L12.325 16",
                    key: "l3",
                    part: Some("#3"),
                    lit: true,
                    host: Some("page"),
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M4.25 7.65C4.25 5.421 4.25 4.007 5.129 3.129C6.007 2.25 7.421 2.25 9.65 2.25L14.35 2.25C16.579 2.25 17.993 2.25 18.871 3.129C19.75 4.007 19.75 5.421 19.75 7.65L19.75 16.35C19.75 18.579 19.75 19.993 18.871 20.871C17.993 21.75 16.579 21.75 14.35 21.75L9.65 21.75C7.421 21.75 6.007 21.75 5.129 20.871C4.25 19.993 4.25 18.579 4.25 16.35Z",
                    key: "page",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M8.75 7L15.25 7",
                    key: "l1",
                    part: Some("#1"),
                    host: Some("page"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M8.75 12L15.25 12",
                    key: "l2",
                    part: Some("#2"),
                    host: Some("page"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M8.75 17L12.325 17",
                    key: "l3",
                    part: Some("#3"),
                    host: Some("page"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
    ],
};

const FILE: LineIconDef = LineIconDef {
    name: "file",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: Some([12.0, 23.0]),
        origin_from_badge: false,
        kind: FxKind::Bounce {
            amp: 0.5,
            dir_down: false,
            by_group: false,
            stagger_ms: 90.0,
        },
    }],
    snapshots: &[
        LineSnapshot {
            stroke: 2.0,
            outline: &[LineLayer {
                path_data: "M4 7.85C4 5.435 4 3.904 4.952 2.952C5.904 2 7.435 2 9.85 2L14.15 2C16.565 2 18.096 2 19.048 2.952C20 3.904 20 5.435 20 7.85L20 16.15C20 18.565 20 20.096 19.048 21.048C18.096 22 16.565 22 14.15 22L9.85 22C7.435 22 5.904 22 4.952 21.048C4 20.096 4 18.565 4 16.15Z",
                key: "page",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            }],
            fill: &[LineLayer {
                path_data: "M4 7.85C4 5.435 4 3.904 4.952 2.952C5.904 2 7.435 2 9.85 2L14.15 2C16.565 2 18.096 2 19.048 2.952C20 3.904 20 5.435 20 7.85L20 16.15C20 18.565 20 20.096 19.048 21.048C18.096 22 16.565 22 14.15 22L9.85 22C7.435 22 5.904 22 4.952 21.048C4 20.096 4 18.565 4 16.15Z",
                key: "page",
                part: Some("#0"),
                ..LineLayer::SHELL
            }],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 1.5,
            outline: &[LineLayer {
                path_data: "M3.75 8.05C3.75 5.45 3.75 3.8 4.775 2.775C5.8 1.75 7.45 1.75 10.05 1.75L13.95 1.75C16.55 1.75 18.2 1.75 19.225 2.775C20.25 3.8 20.25 5.45 20.25 8.05L20.25 15.95C20.25 18.55 20.25 20.2 19.225 21.225C18.2 22.25 16.55 22.25 13.95 22.25L10.05 22.25C7.45 22.25 5.8 22.25 4.775 21.225C3.75 20.2 3.75 18.55 3.75 15.95Z",
                key: "page",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            }],
            fill: &[LineLayer {
                path_data: "M3.75 8.05C3.75 5.45 3.75 3.8 4.775 2.775C5.8 1.75 7.45 1.75 10.05 1.75L13.95 1.75C16.55 1.75 18.2 1.75 19.225 2.775C20.25 3.8 20.25 5.45 20.25 8.05L20.25 15.95C20.25 18.55 20.25 20.2 19.225 21.225C18.2 22.25 16.55 22.25 13.95 22.25L10.05 22.25C7.45 22.25 5.8 22.25 4.775 21.225C3.75 20.2 3.75 18.55 3.75 15.95Z",
                key: "page",
                part: Some("#0"),
                ..LineLayer::SHELL
            }],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 2.5,
            outline: &[LineLayer {
                path_data: "M4.25 7.65C4.25 5.421 4.25 4.007 5.129 3.129C6.007 2.25 7.421 2.25 9.65 2.25L14.35 2.25C16.579 2.25 17.993 2.25 18.871 3.129C19.75 4.007 19.75 5.421 19.75 7.65L19.75 16.35C19.75 18.579 19.75 19.993 18.871 20.871C17.993 21.75 16.579 21.75 14.35 21.75L9.65 21.75C7.421 21.75 6.007 21.75 5.129 20.871C4.25 19.993 4.25 18.579 4.25 16.35Z",
                key: "page",
                part: Some("#0"),
                tint: true,
                ..LineLayer::SHELL
            }],
            fill: &[LineLayer {
                path_data: "M4.25 7.65C4.25 5.421 4.25 4.007 5.129 3.129C6.007 2.25 7.421 2.25 9.65 2.25L14.35 2.25C16.579 2.25 17.993 2.25 18.871 3.129C19.75 4.007 19.75 5.421 19.75 7.65L19.75 16.35C19.75 18.579 19.75 19.993 18.871 20.871C17.993 21.75 16.579 21.75 14.35 21.75L9.65 21.75C7.421 21.75 6.007 21.75 5.129 20.871C4.25 19.993 4.25 18.579 4.25 16.35Z",
                key: "page",
                part: Some("#0"),
                ..LineLayer::SHELL
            }],
            extra_areas: &[],
            accent_areas: &[],
        },
    ],
};

const BOOK_OPEN: LineIconDef = LineIconDef {
    name: "book-open",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["leaf1"], &["leaf2"]]),
        origin: Some([12.0, 12.0]),
        origin_from_badge: false,
        kind: FxKind::Leaf {
            duration_ms: 560.0,
            stagger_ms: 220.0,
            axis_y: false,
        },
    }],
    snapshots: &[
        LineSnapshot {
            stroke: 2.0,
            outline: &[
                LineLayer {
                    path_data: "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21A3 3 0 0 0 9 18H3.75A1.75 1.75 0 0 1 2 16.25V6.75A1.75 1.75 0 0 1 3.75 5H9A3 3 0 0 1 12 8Z",
                    key: "book",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 8L12 21",
                    key: "spine",
                    part: Some("#1"),
                    lit: true,
                    host: Some("book"),
                    clips: &[LineClip {
                        key: "book",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21Z",
                    key: "leaf1",
                    part: Some("#2"),
                    tint: true,
                    ghost: true,
                    cut_path: Some(
                        "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21Z",
                    ),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21Z",
                    key: "leaf2",
                    part: Some("#3"),
                    tint: true,
                    ghost: true,
                    cut_path: Some(
                        "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21Z",
                    ),
                    ..LineLayer::SHELL
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21A3 3 0 0 0 9 18H3.75A1.75 1.75 0 0 1 2 16.25V6.75A1.75 1.75 0 0 1 3.75 5H9A3 3 0 0 1 12 8Z",
                    key: "book",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 10L12 17",
                    key: "spine",
                    part: Some("#1"),
                    host: Some("book"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21Z",
                    key: "leaf1",
                    part: Some("#2"),
                    ghost: true,
                    occ: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 8A3 3 0 0 1 15 5H20.25A1.75 1.75 0 0 1 22 6.75V16.25A1.75 1.75 0 0 1 20.25 18H15A3 3 0 0 0 12 21Z",
                    key: "leaf2",
                    part: Some("#3"),
                    ghost: true,
                    occ: true,
                    ..LineLayer::SHELL
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 1.5,
            outline: &[
                LineLayer {
                    path_data: "M12 7.75A3 3 0 0 1 15 4.75H20.25A2 2 0 0 1 22.25 6.75V16.25A2 2 0 0 1 20.25 18.25H15A3 3 0 0 0 12 21.25A3 3 0 0 0 9 18.25H3.75A2 2 0 0 1 1.75 16.25V6.75A2 2 0 0 1 3.75 4.75H9A3 3 0 0 1 12 7.75Z",
                    key: "book",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 7.75L12 21.25",
                    key: "spine",
                    part: Some("#1"),
                    lit: true,
                    host: Some("book"),
                    clips: &[LineClip {
                        key: "book",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 7.75A3 3 0 0 1 15 4.75H20.25A2 2 0 0 1 22.25 6.75V16.25A2 2 0 0 1 20.25 18.25H15A3 3 0 0 0 12 21.25Z",
                    key: "leaf1",
                    part: Some("#2"),
                    tint: true,
                    ghost: true,
                    cut_path: Some(
                        "M12 7.75A3 3 0 0 1 15 4.75H20.25A2 2 0 0 1 22.25 6.75V16.25A2 2 0 0 1 20.25 18.25H15A3 3 0 0 0 12 21.25Z",
                    ),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 7.75A3 3 0 0 1 15 4.75H20.25A2 2 0 0 1 22.25 6.75V16.25A2 2 0 0 1 20.25 18.25H15A3 3 0 0 0 12 21.25Z",
                    key: "leaf2",
                    part: Some("#3"),
                    tint: true,
                    ghost: true,
                    cut_path: Some(
                        "M12 7.75A3 3 0 0 1 15 4.75H20.25A2 2 0 0 1 22.25 6.75V16.25A2 2 0 0 1 20.25 18.25H15A3 3 0 0 0 12 21.25Z",
                    ),
                    ..LineLayer::SHELL
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M12 7.75A3 3 0 0 1 15 4.75H20.25A2 2 0 0 1 22.25 6.75V16.25A2 2 0 0 1 20.25 18.25H15A3 3 0 0 0 12 21.25A3 3 0 0 0 9 18.25H3.75A2 2 0 0 1 1.75 16.25V6.75A2 2 0 0 1 3.75 4.75H9A3 3 0 0 1 12 7.75Z",
                    key: "book",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 9.25L12 17.85",
                    key: "spine",
                    part: Some("#1"),
                    host: Some("book"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 7.75A3 3 0 0 1 15 4.75H20.25A2 2 0 0 1 22.25 6.75V16.25A2 2 0 0 1 20.25 18.25H15A3 3 0 0 0 12 21.25Z",
                    key: "leaf1",
                    part: Some("#2"),
                    ghost: true,
                    occ: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 7.75A3 3 0 0 1 15 4.75H20.25A2 2 0 0 1 22.25 6.75V16.25A2 2 0 0 1 20.25 18.25H15A3 3 0 0 0 12 21.25Z",
                    key: "leaf2",
                    part: Some("#3"),
                    ghost: true,
                    occ: true,
                    ..LineLayer::SHELL
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 2.5,
            outline: &[
                LineLayer {
                    path_data: "M12 8.25A3 3 0 0 1 15 5.25H20.25A1.5 1.5 0 0 1 21.75 6.75V16.25A1.5 1.5 0 0 1 20.25 17.75H15A3 3 0 0 0 12 20.75A3 3 0 0 0 9 17.75H3.75A1.5 1.5 0 0 1 2.25 16.25V6.75A1.5 1.5 0 0 1 3.75 5.25H9A3 3 0 0 1 12 8.25Z",
                    key: "book",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 8.25L12 20.75",
                    key: "spine",
                    part: Some("#1"),
                    lit: true,
                    host: Some("book"),
                    clips: &[LineClip {
                        key: "book",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 8.25A3 3 0 0 1 15 5.25H20.25A1.5 1.5 0 0 1 21.75 6.75V16.25A1.5 1.5 0 0 1 20.25 17.75H15A3 3 0 0 0 12 20.75Z",
                    key: "leaf1",
                    part: Some("#2"),
                    tint: true,
                    ghost: true,
                    cut_path: Some(
                        "M12 8.25A3 3 0 0 1 15 5.25H20.25A1.5 1.5 0 0 1 21.75 6.75V16.25A1.5 1.5 0 0 1 20.25 17.75H15A3 3 0 0 0 12 20.75Z",
                    ),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 8.25A3 3 0 0 1 15 5.25H20.25A1.5 1.5 0 0 1 21.75 6.75V16.25A1.5 1.5 0 0 1 20.25 17.75H15A3 3 0 0 0 12 20.75Z",
                    key: "leaf2",
                    part: Some("#3"),
                    tint: true,
                    ghost: true,
                    cut_path: Some(
                        "M12 8.25A3 3 0 0 1 15 5.25H20.25A1.5 1.5 0 0 1 21.75 6.75V16.25A1.5 1.5 0 0 1 20.25 17.75H15A3 3 0 0 0 12 20.75Z",
                    ),
                    ..LineLayer::SHELL
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M12 8.25A3 3 0 0 1 15 5.25H20.25A1.5 1.5 0 0 1 21.75 6.75V16.25A1.5 1.5 0 0 1 20.25 17.75H15A3 3 0 0 0 12 20.75A3 3 0 0 0 9 17.75H3.75A1.5 1.5 0 0 1 2.25 16.25V6.75A1.5 1.5 0 0 1 3.75 5.25H9A3 3 0 0 1 12 8.25Z",
                    key: "book",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 10.75L12 16.1",
                    key: "spine",
                    part: Some("#1"),
                    host: Some("book"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12 8.25A3 3 0 0 1 15 5.25H20.25A1.5 1.5 0 0 1 21.75 6.75V16.25A1.5 1.5 0 0 1 20.25 17.75H15A3 3 0 0 0 12 20.75Z",
                    key: "leaf1",
                    part: Some("#2"),
                    ghost: true,
                    occ: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M12 8.25A3 3 0 0 1 15 5.25H20.25A1.5 1.5 0 0 1 21.75 6.75V16.25A1.5 1.5 0 0 1 20.25 17.75H15A3 3 0 0 0 12 20.75Z",
                    key: "leaf2",
                    part: Some("#3"),
                    ghost: true,
                    occ: true,
                    ..LineLayer::SHELL
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
    ],
};

const NETWORK: LineIconDef = LineIconDef {
    name: "network",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["top"], &["links"], &["left", "right"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Variable {
            iterative: false,
            step_ms: 180.0,
        },
    }],
    snapshots: &[
        LineSnapshot {
            stroke: 2.0,
            outline: &[
                LineLayer {
                    path_data: "M12 7V11M6 15V13A2 2 0 0 1 8 11H16A2 2 0 0 1 18 13V15",
                    key: "links",
                    part: Some("#0"),
                    lit: true,
                    clips: &[
                        LineClip {
                            key: "top",
                            kind: ClipKind::Out,
                            area: None,
                        },
                        LineClip {
                            key: "left",
                            kind: ClipKind::Out,
                            area: None,
                        },
                        LineClip {
                            key: "right",
                            kind: ClipKind::Out,
                            area: None,
                        },
                    ],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M8 3.35C8 2.793 8 2.439 8.22 2.22C8.439 2 8.793 2 9.35 2L14.65 2C15.207 2 15.561 2 15.78 2.22C16 2.439 16 2.793 16 3.35L16 5.65C16 6.207 16 6.561 15.78 6.78C15.561 7 15.207 7 14.65 7L9.35 7C8.793 7 8.439 7 8.22 6.78C8 6.561 8 6.207 8 5.65Z",
                    key: "top",
                    part: Some("#1"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M3 16.35C3 15.793 3 15.439 3.22 15.22C3.439 15 3.793 15 4.35 15L7.65 15C8.207 15 8.561 15 8.78 15.22C9 15.439 9 15.793 9 16.35L9 18.65C9 19.207 9 19.561 8.78 19.78C8.561 20 8.207 20 7.65 20L4.35 20C3.793 20 3.439 20 3.22 19.78C3 19.561 3 19.207 3 18.65Z",
                    key: "left",
                    part: Some("#2"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M15 16.35C15 15.793 15 15.439 15.22 15.22C15.439 15 15.793 15 16.35 15L19.65 15C20.207 15 20.561 15 20.78 15.22C21 15.439 21 15.793 21 16.35L21 18.65C21 19.207 21 19.561 20.78 19.78C20.561 20 20.207 20 19.65 20L16.35 20C15.793 20 15.439 20 15.22 19.78C15 19.561 15 19.207 15 18.65Z",
                    key: "right",
                    part: Some("#3"),
                    tint: true,
                    ..LineLayer::SHELL
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M12 7V11M6 15V13A2 2 0 0 1 8 11H16A2 2 0 0 1 18 13V15",
                    key: "links",
                    part: Some("#0"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M8 3.35C8 2.793 8 2.439 8.22 2.22C8.439 2 8.793 2 9.35 2L14.65 2C15.207 2 15.561 2 15.78 2.22C16 2.439 16 2.793 16 3.35L16 5.65C16 6.207 16 6.561 15.78 6.78C15.561 7 15.207 7 14.65 7L9.35 7C8.793 7 8.439 7 8.22 6.78C8 6.561 8 6.207 8 5.65Z",
                    key: "top",
                    part: Some("#1"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M3 16.35C3 15.793 3 15.439 3.22 15.22C3.439 15 3.793 15 4.35 15L7.65 15C8.207 15 8.561 15 8.78 15.22C9 15.439 9 15.793 9 16.35L9 18.65C9 19.207 9 19.561 8.78 19.78C8.561 20 8.207 20 7.65 20L4.35 20C3.793 20 3.439 20 3.22 19.78C3 19.561 3 19.207 3 18.65Z",
                    key: "left",
                    part: Some("#2"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M15 16.35C15 15.793 15 15.439 15.22 15.22C15.439 15 15.793 15 16.35 15L19.65 15C20.207 15 20.561 15 20.78 15.22C21 15.439 21 15.793 21 16.35L21 18.65C21 19.207 21 19.561 20.78 19.78C20.561 20 20.207 20 19.65 20L16.35 20C15.793 20 15.439 20 15.22 19.78C15 19.561 15 19.207 15 18.65Z",
                    key: "right",
                    part: Some("#3"),
                    ..LineLayer::SHELL
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 1.5,
            outline: &[
                LineLayer {
                    path_data: "M12 7.25V11M6 14.75V13A2 2 0 0 1 8 11H16A2 2 0 0 1 18 13V14.75",
                    key: "links",
                    part: Some("#0"),
                    lit: true,
                    clips: &[
                        LineClip {
                            key: "top",
                            kind: ClipKind::Out,
                            area: None,
                        },
                        LineClip {
                            key: "left",
                            kind: ClipKind::Out,
                            area: None,
                        },
                        LineClip {
                            key: "right",
                            kind: ClipKind::Out,
                            area: None,
                        },
                    ],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M7.75 3.55C7.75 2.807 7.75 2.336 8.043 2.043C8.336 1.75 8.807 1.75 9.55 1.75L14.45 1.75C15.193 1.75 15.664 1.75 15.957 2.043C16.25 2.336 16.25 2.807 16.25 3.55L16.25 5.45C16.25 6.193 16.25 6.664 15.957 6.957C15.664 7.25 15.193 7.25 14.45 7.25L9.55 7.25C8.807 7.25 8.336 7.25 8.043 6.957C7.75 6.664 7.75 6.193 7.75 5.45Z",
                    key: "top",
                    part: Some("#1"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M2.75 16.55C2.75 15.807 2.75 15.336 3.043 15.043C3.336 14.75 3.807 14.75 4.55 14.75L7.45 14.75C8.193 14.75 8.664 14.75 8.957 15.043C9.25 15.336 9.25 15.807 9.25 16.55L9.25 18.45C9.25 19.193 9.25 19.664 8.957 19.957C8.664 20.25 8.193 20.25 7.45 20.25L4.55 20.25C3.807 20.25 3.336 20.25 3.043 19.957C2.75 19.664 2.75 19.193 2.75 18.45Z",
                    key: "left",
                    part: Some("#2"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M14.75 16.55C14.75 15.807 14.75 15.336 15.043 15.043C15.336 14.75 15.807 14.75 16.55 14.75L19.45 14.75C20.193 14.75 20.664 14.75 20.957 15.043C21.25 15.336 21.25 15.807 21.25 16.55L21.25 18.45C21.25 19.193 21.25 19.664 20.957 19.957C20.664 20.25 20.193 20.25 19.45 20.25L16.55 20.25C15.807 20.25 15.336 20.25 15.043 19.957C14.75 19.664 14.75 19.193 14.75 18.45Z",
                    key: "right",
                    part: Some("#3"),
                    tint: true,
                    ..LineLayer::SHELL
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M12 7.25V11M6 14.75V13A2 2 0 0 1 8 11H16A2 2 0 0 1 18 13V14.75",
                    key: "links",
                    part: Some("#0"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M7.75 3.55C7.75 2.807 7.75 2.336 8.043 2.043C8.336 1.75 8.807 1.75 9.55 1.75L14.45 1.75C15.193 1.75 15.664 1.75 15.957 2.043C16.25 2.336 16.25 2.807 16.25 3.55L16.25 5.45C16.25 6.193 16.25 6.664 15.957 6.957C15.664 7.25 15.193 7.25 14.45 7.25L9.55 7.25C8.807 7.25 8.336 7.25 8.043 6.957C7.75 6.664 7.75 6.193 7.75 5.45Z",
                    key: "top",
                    part: Some("#1"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M2.75 16.55C2.75 15.807 2.75 15.336 3.043 15.043C3.336 14.75 3.807 14.75 4.55 14.75L7.45 14.75C8.193 14.75 8.664 14.75 8.957 15.043C9.25 15.336 9.25 15.807 9.25 16.55L9.25 18.45C9.25 19.193 9.25 19.664 8.957 19.957C8.664 20.25 8.193 20.25 7.45 20.25L4.55 20.25C3.807 20.25 3.336 20.25 3.043 19.957C2.75 19.664 2.75 19.193 2.75 18.45Z",
                    key: "left",
                    part: Some("#2"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M14.75 16.55C14.75 15.807 14.75 15.336 15.043 15.043C15.336 14.75 15.807 14.75 16.55 14.75L19.45 14.75C20.193 14.75 20.664 14.75 20.957 15.043C21.25 15.336 21.25 15.807 21.25 16.55L21.25 18.45C21.25 19.193 21.25 19.664 20.957 19.957C20.664 20.25 20.193 20.25 19.45 20.25L16.55 20.25C15.807 20.25 15.336 20.25 15.043 19.957C14.75 19.664 14.75 19.193 14.75 18.45Z",
                    key: "right",
                    part: Some("#3"),
                    ..LineLayer::SHELL
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 2.5,
            outline: &[
                LineLayer {
                    path_data: "M12 6.75V11M6 15.25V13A2 2 0 0 1 8 11H16A2 2 0 0 1 18 13V15.25",
                    key: "links",
                    part: Some("#0"),
                    lit: true,
                    clips: &[
                        LineClip {
                            key: "top",
                            kind: ClipKind::Out,
                            area: None,
                        },
                        LineClip {
                            key: "left",
                            kind: ClipKind::Out,
                            area: None,
                        },
                        LineClip {
                            key: "right",
                            kind: ClipKind::Out,
                            area: None,
                        },
                    ],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M8.25 3.15C8.25 2.779 8.25 2.543 8.396 2.396C8.543 2.25 8.778 2.25 9.15 2.25L14.85 2.25C15.222 2.25 15.457 2.25 15.604 2.396C15.75 2.543 15.75 2.779 15.75 3.15L15.75 5.85C15.75 6.221 15.75 6.457 15.604 6.604C15.457 6.75 15.222 6.75 14.85 6.75L9.15 6.75C8.778 6.75 8.543 6.75 8.396 6.604C8.25 6.457 8.25 6.221 8.25 5.85Z",
                    key: "top",
                    part: Some("#1"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M3.25 16.15C3.25 15.778 3.25 15.543 3.396 15.396C3.543 15.25 3.779 15.25 4.15 15.25L7.85 15.25C8.222 15.25 8.457 15.25 8.604 15.396C8.75 15.543 8.75 15.778 8.75 16.15L8.75 18.85C8.75 19.221 8.75 19.457 8.604 19.604C8.457 19.75 8.222 19.75 7.85 19.75L4.15 19.75C3.779 19.75 3.543 19.75 3.396 19.604C3.25 19.457 3.25 19.221 3.25 18.85Z",
                    key: "left",
                    part: Some("#2"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M15.25 16.15C15.25 15.778 15.25 15.543 15.396 15.396C15.543 15.25 15.778 15.25 16.15 15.25L19.85 15.25C20.221 15.25 20.457 15.25 20.604 15.396C20.75 15.543 20.75 15.778 20.75 16.15L20.75 18.85C20.75 19.221 20.75 19.457 20.604 19.604C20.457 19.75 20.221 19.75 19.85 19.75L16.15 19.75C15.778 19.75 15.543 19.75 15.396 19.604C15.25 19.457 15.25 19.221 15.25 18.85Z",
                    key: "right",
                    part: Some("#3"),
                    tint: true,
                    ..LineLayer::SHELL
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M12 6.75V11M6 15.25V13A2 2 0 0 1 8 11H16A2 2 0 0 1 18 13V15.25",
                    key: "links",
                    part: Some("#0"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M8.25 3.15C8.25 2.779 8.25 2.543 8.396 2.396C8.543 2.25 8.778 2.25 9.15 2.25L14.85 2.25C15.222 2.25 15.457 2.25 15.604 2.396C15.75 2.543 15.75 2.779 15.75 3.15L15.75 5.85C15.75 6.221 15.75 6.457 15.604 6.604C15.457 6.75 15.222 6.75 14.85 6.75L9.15 6.75C8.778 6.75 8.543 6.75 8.396 6.604C8.25 6.457 8.25 6.221 8.25 5.85Z",
                    key: "top",
                    part: Some("#1"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M3.25 16.15C3.25 15.778 3.25 15.543 3.396 15.396C3.543 15.25 3.779 15.25 4.15 15.25L7.85 15.25C8.222 15.25 8.457 15.25 8.604 15.396C8.75 15.543 8.75 15.778 8.75 16.15L8.75 18.85C8.75 19.221 8.75 19.457 8.604 19.604C8.457 19.75 8.222 19.75 7.85 19.75L4.15 19.75C3.779 19.75 3.543 19.75 3.396 19.604C3.25 19.457 3.25 19.221 3.25 18.85Z",
                    key: "left",
                    part: Some("#2"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M15.25 16.15C15.25 15.778 15.25 15.543 15.396 15.396C15.543 15.25 15.778 15.25 16.15 15.25L19.85 15.25C20.221 15.25 20.457 15.25 20.604 15.396C20.75 15.543 20.75 15.778 20.75 16.15L20.75 18.85C20.75 19.221 20.75 19.457 20.604 19.604C20.457 19.75 20.221 19.75 19.85 19.75L16.15 19.75C15.778 19.75 15.543 19.75 15.396 19.604C15.25 19.457 15.25 19.221 15.25 18.85Z",
                    key: "right",
                    part: Some("#3"),
                    ..LineLayer::SHELL
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
    ],
};

const SQUARE_TERMINAL: LineIconDef = LineIconDef {
    name: "square-terminal",
    effects: &[FxSpec {
        target: FxTarget::Groups(&[&["cursor"]]),
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Keys(KeysSpec {
            duration_ms: Some(720.0),
            opacity: &[0.0, 1.0, 0.0, 1.0],
            ..KeysSpec::DEFAULT
        }),
    }],
    snapshots: &[
        LineSnapshot {
            stroke: 2.0,
            outline: &[
                LineLayer {
                    path_data: "M3 10.2C3 7.228 3 5.343 4.172 4.172C5.343 3 7.228 3 10.2 3L13.8 3C16.772 3 18.657 3 19.828 4.172C21 5.343 21 7.228 21 10.2L21 13.8C21 16.772 21 18.657 19.828 19.828C18.657 21 16.772 21 13.8 21L10.2 21C7.228 21 5.343 21 4.172 19.828C3 18.657 3 16.772 3 13.8Z",
                    key: "window",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M7 8L11 12L7 16",
                    key: "prompt",
                    part: Some("#1"),
                    lit: true,
                    host: Some("window"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M13.5 16L17 16",
                    key: "cursor",
                    part: Some("#2"),
                    lit: true,
                    host: Some("window"),
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M3 10.2C3 7.228 3 5.343 4.172 4.172C5.343 3 7.228 3 10.2 3L13.8 3C16.772 3 18.657 3 19.828 4.172C21 5.343 21 7.228 21 10.2L21 13.8C21 16.772 21 18.657 19.828 19.828C18.657 21 16.772 21 13.8 21L10.2 21C7.228 21 5.343 21 4.172 19.828C3 18.657 3 16.772 3 13.8Z",
                    key: "window",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M6.927 8L10.927 12L6.927 16",
                    key: "prompt",
                    part: Some("#1"),
                    host: Some("window"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M13.573 16L17 16",
                    key: "cursor",
                    part: Some("#2"),
                    host: Some("window"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 1.5,
            outline: &[
                LineLayer {
                    path_data: "M2.75 10.4C2.75 7.242 2.75 5.24 3.995 3.995C5.24 2.75 7.242 2.75 10.4 2.75L13.6 2.75C16.758 2.75 18.76 2.75 20.005 3.995C21.25 5.24 21.25 7.242 21.25 10.4L21.25 13.6C21.25 16.758 21.25 18.76 20.005 20.005C18.76 21.25 16.758 21.25 13.6 21.25L10.4 21.25C7.242 21.25 5.24 21.25 3.995 20.005C2.75 18.76 2.75 16.758 2.75 13.6Z",
                    key: "window",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M6.25 8L10.25 12L6.25 16",
                    key: "prompt",
                    part: Some("#1"),
                    lit: true,
                    host: Some("window"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12.75 16L17.75 16",
                    key: "cursor",
                    part: Some("#2"),
                    lit: true,
                    host: Some("window"),
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M2.75 10.4C2.75 7.242 2.75 5.24 3.995 3.995C5.24 2.75 7.242 2.75 10.4 2.75L13.6 2.75C16.758 2.75 18.76 2.75 20.005 3.995C21.25 5.24 21.25 7.242 21.25 10.4L21.25 13.6C21.25 16.758 21.25 18.76 20.005 20.005C18.76 21.25 16.758 21.25 13.6 21.25L10.4 21.25C7.242 21.25 5.24 21.25 3.995 20.005C2.75 18.76 2.75 16.758 2.75 13.6Z",
                    key: "window",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M6.25 8L10.25 12L6.25 16",
                    key: "prompt",
                    part: Some("#1"),
                    host: Some("window"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M12.75 16L17.75 16",
                    key: "cursor",
                    part: Some("#2"),
                    host: Some("window"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 2.5,
            outline: &[
                LineLayer {
                    path_data: "M3.25 10C3.25 7.214 3.25 5.447 4.348 4.348C5.447 3.25 7.214 3.25 10 3.25L14 3.25C16.786 3.25 18.553 3.25 19.652 4.348C20.75 5.447 20.75 7.214 20.75 10L20.75 14C20.75 16.786 20.75 18.553 19.652 19.652C18.553 20.75 16.786 20.75 14 20.75L10 20.75C7.214 20.75 5.447 20.75 4.348 19.652C3.25 18.553 3.25 16.786 3.25 14Z",
                    key: "window",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M7.5 9L10.5 12L7.5 15",
                    key: "prompt",
                    part: Some("#1"),
                    lit: true,
                    host: Some("window"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M13 15L16.5 15",
                    key: "cursor",
                    part: Some("#2"),
                    lit: true,
                    host: Some("window"),
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M3.25 10C3.25 7.214 3.25 5.447 4.348 4.348C5.447 3.25 7.214 3.25 10 3.25L14 3.25C16.786 3.25 18.553 3.25 19.652 4.348C20.75 5.447 20.75 7.214 20.75 10L20.75 14C20.75 16.786 20.75 18.553 19.652 19.652C18.553 20.75 16.786 20.75 14 20.75L10 20.75C7.214 20.75 5.447 20.75 4.348 19.652C3.25 18.553 3.25 16.786 3.25 14Z",
                    key: "window",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M6.75 9L9.75 12L6.75 15",
                    key: "prompt",
                    part: Some("#1"),
                    host: Some("window"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M13.75 15L16.5 15",
                    key: "cursor",
                    part: Some("#2"),
                    host: Some("window"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
    ],
};

const SETTINGS: LineIconDef = LineIconDef {
    name: "settings",
    effects: &[FxSpec {
        target: FxTarget::All,
        origin: None,
        origin_from_badge: false,
        kind: FxKind::Rotate {
            deg: 90.0,
            dip: 0.0,
        },
    }],
    snapshots: &[
        LineSnapshot {
            stroke: 2.0,
            outline: &[
                LineLayer {
                    path_data: "M9.191 5.218C9.063 5.271 8.933 5.146 8.981 5.016L9.716 3.034C9.819 2.758 9.954 2.394 10.237 2.197C10.52 2 10.909 2 11.203 2L12.797 2C13.091 2 13.48 2 13.763 2.197C14.046 2.394 14.181 2.758 14.284 3.034L15.019 5.016C15.067 5.146 14.937 5.271 14.809 5.218L14.809 5.218C14.681 5.165 14.678 4.985 14.804 4.927L16.725 4.045C16.992 3.923 17.346 3.761 17.685 3.822C18.025 3.883 18.3 4.157 18.507 4.365L19.635 5.493C19.843 5.7 20.117 5.975 20.178 6.315C20.239 6.654 20.077 7.008 19.955 7.275L19.073 9.196C19.015 9.322 18.835 9.319 18.782 9.191L18.782 9.191C18.729 9.063 18.854 8.933 18.984 8.981L20.966 9.716C21.242 9.819 21.606 9.954 21.803 10.237C22 10.52 22 10.909 22 11.203L22 12.797C22 13.091 22 13.48 21.803 13.763C21.606 14.046 21.242 14.181 20.966 14.284L18.984 15.019C18.854 15.067 18.729 14.937 18.782 14.809L18.782 14.809C18.835 14.681 19.015 14.678 19.073 14.804L19.955 16.725C20.077 16.992 20.239 17.346 20.178 17.685C20.117 18.025 19.843 18.3 19.635 18.507L18.507 19.635C18.3 19.843 18.025 20.117 17.685 20.178C17.346 20.239 16.992 20.077 16.725 19.955L14.804 19.073C14.678 19.015 14.681 18.835 14.809 18.782L14.809 18.782C14.937 18.729 15.067 18.854 15.019 18.984L14.284 20.966C14.181 21.242 14.046 21.606 13.763 21.803C13.48 22 13.091 22 12.797 22L11.203 22C10.909 22 10.52 22 10.237 21.803C9.954 21.606 9.819 21.242 9.716 20.966L8.981 18.984C8.933 18.854 9.063 18.729 9.191 18.782L9.191 18.782C9.319 18.835 9.322 19.015 9.196 19.073L7.275 19.955C7.008 20.077 6.654 20.239 6.315 20.178C5.975 20.117 5.7 19.843 5.493 19.635L4.365 18.507C4.157 18.3 3.883 18.025 3.822 17.685C3.761 17.346 3.923 16.992 4.045 16.725L4.927 14.804C4.985 14.678 5.165 14.681 5.218 14.809L5.218 14.809C5.271 14.937 5.146 15.067 5.016 15.019L3.034 14.284C2.758 14.181 2.394 14.046 2.197 13.763C2 13.48 2 13.091 2 12.797L2 11.203C2 10.909 2 10.52 2.197 10.237C2.394 9.954 2.758 9.819 3.034 9.716L5.016 8.981C5.146 8.933 5.271 9.063 5.218 9.191L5.218 9.191C5.165 9.319 4.985 9.322 4.927 9.196L4.045 7.275C3.923 7.008 3.761 6.654 3.822 6.315C3.883 5.975 4.157 5.7 4.365 5.493L5.493 4.365C5.7 4.157 5.975 3.883 6.315 3.822C6.654 3.761 7.008 3.923 7.275 4.045L9.196 4.927C9.322 4.985 9.319 5.165 9.191 5.218Z",
                    key: "gear",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9.125 12A2.875 2.875 0 1 1 14.875 12A2.875 2.875 0 1 1 9.125 12Z",
                    key: "hole",
                    part: Some("#1"),
                    lit: true,
                    host: Some("gear"),
                    ..LineLayer::SHELL
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M9.191 5.218C9.063 5.271 8.933 5.146 8.981 5.016L9.716 3.034C9.819 2.758 9.954 2.394 10.237 2.197C10.52 2 10.909 2 11.203 2L12.797 2C13.091 2 13.48 2 13.763 2.197C14.046 2.394 14.181 2.758 14.284 3.034L15.019 5.016C15.067 5.146 14.937 5.271 14.809 5.218L14.809 5.218C14.681 5.165 14.678 4.985 14.804 4.927L16.725 4.045C16.992 3.923 17.346 3.761 17.685 3.822C18.025 3.883 18.3 4.157 18.507 4.365L19.635 5.493C19.843 5.7 20.117 5.975 20.178 6.315C20.239 6.654 20.077 7.008 19.955 7.275L19.073 9.196C19.015 9.322 18.835 9.319 18.782 9.191L18.782 9.191C18.729 9.063 18.854 8.933 18.984 8.981L20.966 9.716C21.242 9.819 21.606 9.954 21.803 10.237C22 10.52 22 10.909 22 11.203L22 12.797C22 13.091 22 13.48 21.803 13.763C21.606 14.046 21.242 14.181 20.966 14.284L18.984 15.019C18.854 15.067 18.729 14.937 18.782 14.809L18.782 14.809C18.835 14.681 19.015 14.678 19.073 14.804L19.955 16.725C20.077 16.992 20.239 17.346 20.178 17.685C20.117 18.025 19.843 18.3 19.635 18.507L18.507 19.635C18.3 19.843 18.025 20.117 17.685 20.178C17.346 20.239 16.992 20.077 16.725 19.955L14.804 19.073C14.678 19.015 14.681 18.835 14.809 18.782L14.809 18.782C14.937 18.729 15.067 18.854 15.019 18.984L14.284 20.966C14.181 21.242 14.046 21.606 13.763 21.803C13.48 22 13.091 22 12.797 22L11.203 22C10.909 22 10.52 22 10.237 21.803C9.954 21.606 9.819 21.242 9.716 20.966L8.981 18.984C8.933 18.854 9.063 18.729 9.191 18.782L9.191 18.782C9.319 18.835 9.322 19.015 9.196 19.073L7.275 19.955C7.008 20.077 6.654 20.239 6.315 20.178C5.975 20.117 5.7 19.843 5.493 19.635L4.365 18.507C4.157 18.3 3.883 18.025 3.822 17.685C3.761 17.346 3.923 16.992 4.045 16.725L4.927 14.804C4.985 14.678 5.165 14.681 5.218 14.809L5.218 14.809C5.271 14.937 5.146 15.067 5.016 15.019L3.034 14.284C2.758 14.181 2.394 14.046 2.197 13.763C2 13.48 2 13.091 2 12.797L2 11.203C2 10.909 2 10.52 2.197 10.237C2.394 9.954 2.758 9.819 3.034 9.716L5.016 8.981C5.146 8.933 5.271 9.063 5.218 9.191L5.218 9.191C5.165 9.319 4.985 9.322 4.927 9.196L4.045 7.275C3.923 7.008 3.761 6.654 3.822 6.315C3.883 5.975 4.157 5.7 4.365 5.493L5.493 4.365C5.7 4.157 5.975 3.883 6.315 3.822C6.654 3.761 7.008 3.923 7.275 4.045L9.196 4.927C9.322 4.985 9.319 5.165 9.191 5.218Z",
                    key: "gear",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9.125 12A2.875 2.875 0 1 1 14.875 12A2.875 2.875 0 1 1 9.125 12Z",
                    key: "hole",
                    part: Some("#1"),
                    host: Some("gear"),
                    ..LineLayer::SHELL
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 1.5,
            outline: &[
                LineLayer {
                    path_data: "M9.093 4.983C9 5.021 8.906 4.93 8.941 4.836L9.717 2.77C9.817 2.504 9.953 2.142 10.236 1.946C10.518 1.75 10.905 1.75 11.19 1.75L12.81 1.75C13.095 1.75 13.482 1.75 13.764 1.946C14.047 2.142 14.183 2.504 14.283 2.77L15.059 4.836C15.094 4.93 15 5.021 14.907 4.983L14.907 4.983C14.814 4.944 14.811 4.813 14.903 4.771L16.912 3.859C17.171 3.742 17.524 3.582 17.862 3.643C18.2 3.704 18.474 3.978 18.675 4.179L19.821 5.325C20.022 5.526 20.296 5.8 20.357 6.138C20.418 6.476 20.258 6.829 20.141 7.088L19.229 9.097C19.187 9.189 19.056 9.186 19.017 9.093L19.017 9.093C18.979 9 19.07 8.906 19.164 8.941L21.23 9.717C21.496 9.817 21.858 9.953 22.054 10.236C22.25 10.518 22.25 10.905 22.25 11.19L22.25 12.81C22.25 13.095 22.25 13.482 22.054 13.764C21.858 14.047 21.496 14.183 21.23 14.283L19.164 15.059C19.07 15.094 18.979 15 19.017 14.907L19.017 14.907C19.056 14.814 19.187 14.811 19.229 14.903L20.141 16.912C20.258 17.171 20.418 17.524 20.357 17.862C20.296 18.2 20.022 18.474 19.821 18.675L18.675 19.821C18.474 20.022 18.2 20.296 17.862 20.357C17.524 20.418 17.171 20.258 16.912 20.141L14.903 19.229C14.811 19.187 14.814 19.056 14.907 19.017L14.907 19.017C15 18.979 15.094 19.07 15.059 19.164L14.283 21.23C14.183 21.496 14.047 21.858 13.764 22.054C13.482 22.25 13.095 22.25 12.81 22.25L11.19 22.25C10.905 22.25 10.518 22.25 10.236 22.054C9.953 21.858 9.817 21.496 9.717 21.23L8.941 19.164C8.906 19.07 9 18.979 9.093 19.017L9.093 19.017C9.186 19.056 9.189 19.187 9.097 19.229L7.088 20.141C6.829 20.258 6.476 20.418 6.138 20.357C5.8 20.296 5.526 20.022 5.325 19.821L4.179 18.675C3.978 18.474 3.704 18.2 3.643 17.862C3.582 17.524 3.742 17.171 3.859 16.912L4.771 14.903C4.813 14.811 4.944 14.814 4.983 14.907L4.983 14.907C5.021 15 4.93 15.094 4.836 15.059L2.77 14.283C2.504 14.183 2.142 14.047 1.946 13.764C1.75 13.482 1.75 13.095 1.75 12.81L1.75 11.19C1.75 10.905 1.75 10.518 1.946 10.236C2.142 9.953 2.504 9.817 2.77 9.717L4.836 8.941C4.93 8.906 5.021 9 4.983 9.093L4.983 9.093C4.944 9.186 4.813 9.189 4.771 9.097L3.859 7.088C3.742 6.829 3.582 6.476 3.643 6.138C3.704 5.8 3.978 5.526 4.179 5.325L5.325 4.179C5.526 3.978 5.8 3.704 6.138 3.643C6.476 3.582 6.829 3.742 7.088 3.859L9.097 4.771C9.189 4.813 9.186 4.944 9.093 4.983Z",
                    key: "gear",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M8.625 12A3.375 3.375 0 1 1 15.375 12A3.375 3.375 0 1 1 8.625 12Z",
                    key: "hole",
                    part: Some("#1"),
                    lit: true,
                    host: Some("gear"),
                    ..LineLayer::SHELL
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M9.093 4.983C9 5.021 8.906 4.93 8.941 4.836L9.717 2.77C9.817 2.504 9.953 2.142 10.236 1.946C10.518 1.75 10.905 1.75 11.19 1.75L12.81 1.75C13.095 1.75 13.482 1.75 13.764 1.946C14.047 2.142 14.183 2.504 14.283 2.77L15.059 4.836C15.094 4.93 15 5.021 14.907 4.983L14.907 4.983C14.814 4.944 14.811 4.813 14.903 4.771L16.912 3.859C17.171 3.742 17.524 3.582 17.862 3.643C18.2 3.704 18.474 3.978 18.675 4.179L19.821 5.325C20.022 5.526 20.296 5.8 20.357 6.138C20.418 6.476 20.258 6.829 20.141 7.088L19.229 9.097C19.187 9.189 19.056 9.186 19.017 9.093L19.017 9.093C18.979 9 19.07 8.906 19.164 8.941L21.23 9.717C21.496 9.817 21.858 9.953 22.054 10.236C22.25 10.518 22.25 10.905 22.25 11.19L22.25 12.81C22.25 13.095 22.25 13.482 22.054 13.764C21.858 14.047 21.496 14.183 21.23 14.283L19.164 15.059C19.07 15.094 18.979 15 19.017 14.907L19.017 14.907C19.056 14.814 19.187 14.811 19.229 14.903L20.141 16.912C20.258 17.171 20.418 17.524 20.357 17.862C20.296 18.2 20.022 18.474 19.821 18.675L18.675 19.821C18.474 20.022 18.2 20.296 17.862 20.357C17.524 20.418 17.171 20.258 16.912 20.141L14.903 19.229C14.811 19.187 14.814 19.056 14.907 19.017L14.907 19.017C15 18.979 15.094 19.07 15.059 19.164L14.283 21.23C14.183 21.496 14.047 21.858 13.764 22.054C13.482 22.25 13.095 22.25 12.81 22.25L11.19 22.25C10.905 22.25 10.518 22.25 10.236 22.054C9.953 21.858 9.817 21.496 9.717 21.23L8.941 19.164C8.906 19.07 9 18.979 9.093 19.017L9.093 19.017C9.186 19.056 9.189 19.187 9.097 19.229L7.088 20.141C6.829 20.258 6.476 20.418 6.138 20.357C5.8 20.296 5.526 20.022 5.325 19.821L4.179 18.675C3.978 18.474 3.704 18.2 3.643 17.862C3.582 17.524 3.742 17.171 3.859 16.912L4.771 14.903C4.813 14.811 4.944 14.814 4.983 14.907L4.983 14.907C5.021 15 4.93 15.094 4.836 15.059L2.77 14.283C2.504 14.183 2.142 14.047 1.946 13.764C1.75 13.482 1.75 13.095 1.75 12.81L1.75 11.19C1.75 10.905 1.75 10.518 1.946 10.236C2.142 9.953 2.504 9.817 2.77 9.717L4.836 8.941C4.93 8.906 5.021 9 4.983 9.093L4.983 9.093C4.944 9.186 4.813 9.189 4.771 9.097L3.859 7.088C3.742 6.829 3.582 6.476 3.643 6.138C3.704 5.8 3.978 5.526 4.179 5.325L5.325 4.179C5.526 3.978 5.8 3.704 6.138 3.643C6.476 3.582 6.829 3.742 7.088 3.859L9.097 4.771C9.189 4.813 9.186 4.944 9.093 4.983Z",
                    key: "gear",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M8.625 12A3.375 3.375 0 1 1 15.375 12A3.375 3.375 0 1 1 8.625 12Z",
                    key: "hole",
                    part: Some("#1"),
                    host: Some("gear"),
                    ..LineLayer::SHELL
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 2.5,
            outline: &[
                LineLayer {
                    path_data: "M9.289 5.454C9.126 5.522 8.96 5.363 9.021 5.198L9.716 3.299C9.821 3.013 9.955 2.647 10.239 2.448C10.522 2.25 10.913 2.25 11.217 2.25L12.783 2.25C13.087 2.25 13.478 2.25 13.761 2.448C14.045 2.647 14.179 3.013 14.284 3.299L14.979 5.198C15.04 5.363 14.874 5.522 14.711 5.454L14.711 5.454C14.548 5.387 14.544 5.158 14.704 5.083L16.537 4.232C16.814 4.104 17.168 3.94 17.509 4C17.849 4.061 18.125 4.337 18.341 4.552L19.448 5.659C19.663 5.875 19.939 6.151 20 6.491C20.06 6.832 19.896 7.186 19.768 7.463L18.917 9.296C18.842 9.456 18.613 9.452 18.546 9.289L18.546 9.289C18.478 9.126 18.637 8.96 18.802 9.021L20.701 9.716C20.987 9.821 21.353 9.955 21.552 10.239C21.75 10.522 21.75 10.913 21.75 11.217L21.75 12.783C21.75 13.087 21.75 13.478 21.552 13.761C21.353 14.045 20.987 14.179 20.701 14.284L18.802 14.979C18.637 15.04 18.478 14.874 18.546 14.711L18.546 14.711C18.613 14.548 18.842 14.544 18.917 14.704L19.768 16.537C19.896 16.814 20.06 17.168 20 17.509C19.939 17.849 19.663 18.125 19.448 18.341L18.341 19.448C18.125 19.663 17.849 19.939 17.509 20C17.168 20.06 16.814 19.896 16.537 19.768L14.704 18.917C14.544 18.842 14.548 18.613 14.711 18.546L14.711 18.546C14.874 18.478 15.04 18.637 14.979 18.802L14.284 20.701C14.179 20.987 14.045 21.353 13.761 21.552C13.478 21.75 13.087 21.75 12.783 21.75L11.217 21.75C10.913 21.75 10.522 21.75 10.239 21.552C9.955 21.353 9.821 20.987 9.716 20.701L9.021 18.802C8.96 18.637 9.126 18.478 9.289 18.546L9.289 18.546C9.452 18.613 9.456 18.842 9.296 18.917L7.463 19.768C7.186 19.896 6.832 20.06 6.491 20C6.151 19.939 5.875 19.663 5.659 19.448L4.552 18.341C4.337 18.125 4.061 17.849 4 17.509C3.94 17.168 4.104 16.814 4.232 16.537L5.083 14.704C5.158 14.544 5.387 14.548 5.454 14.711L5.454 14.711C5.522 14.874 5.363 15.04 5.198 14.979L3.299 14.284C3.013 14.179 2.647 14.045 2.448 13.761C2.25 13.478 2.25 13.087 2.25 12.783L2.25 11.217C2.25 10.913 2.25 10.522 2.448 10.239C2.647 9.955 3.013 9.821 3.299 9.716L5.198 9.021C5.363 8.96 5.522 9.126 5.454 9.289L5.454 9.289C5.387 9.452 5.158 9.456 5.083 9.296L4.232 7.463C4.104 7.186 3.94 6.832 4 6.491C4.061 6.151 4.337 5.875 4.552 5.659L5.659 4.552C5.875 4.337 6.151 4.061 6.491 4C6.832 3.94 7.186 4.104 7.463 4.232L9.296 5.083C9.456 5.158 9.452 5.387 9.289 5.454Z",
                    key: "gear",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9.625 12A2.375 2.375 0 1 1 14.375 12A2.375 2.375 0 1 1 9.625 12Z",
                    key: "hole",
                    part: Some("#1"),
                    lit: true,
                    host: Some("gear"),
                    ..LineLayer::SHELL
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M9.289 5.454C9.126 5.522 8.96 5.363 9.021 5.198L9.716 3.299C9.821 3.013 9.955 2.647 10.239 2.448C10.522 2.25 10.913 2.25 11.217 2.25L12.783 2.25C13.087 2.25 13.478 2.25 13.761 2.448C14.045 2.647 14.179 3.013 14.284 3.299L14.979 5.198C15.04 5.363 14.874 5.522 14.711 5.454L14.711 5.454C14.548 5.387 14.544 5.158 14.704 5.083L16.537 4.232C16.814 4.104 17.168 3.94 17.509 4C17.849 4.061 18.125 4.337 18.341 4.552L19.448 5.659C19.663 5.875 19.939 6.151 20 6.491C20.06 6.832 19.896 7.186 19.768 7.463L18.917 9.296C18.842 9.456 18.613 9.452 18.546 9.289L18.546 9.289C18.478 9.126 18.637 8.96 18.802 9.021L20.701 9.716C20.987 9.821 21.353 9.955 21.552 10.239C21.75 10.522 21.75 10.913 21.75 11.217L21.75 12.783C21.75 13.087 21.75 13.478 21.552 13.761C21.353 14.045 20.987 14.179 20.701 14.284L18.802 14.979C18.637 15.04 18.478 14.874 18.546 14.711L18.546 14.711C18.613 14.548 18.842 14.544 18.917 14.704L19.768 16.537C19.896 16.814 20.06 17.168 20 17.509C19.939 17.849 19.663 18.125 19.448 18.341L18.341 19.448C18.125 19.663 17.849 19.939 17.509 20C17.168 20.06 16.814 19.896 16.537 19.768L14.704 18.917C14.544 18.842 14.548 18.613 14.711 18.546L14.711 18.546C14.874 18.478 15.04 18.637 14.979 18.802L14.284 20.701C14.179 20.987 14.045 21.353 13.761 21.552C13.478 21.75 13.087 21.75 12.783 21.75L11.217 21.75C10.913 21.75 10.522 21.75 10.239 21.552C9.955 21.353 9.821 20.987 9.716 20.701L9.021 18.802C8.96 18.637 9.126 18.478 9.289 18.546L9.289 18.546C9.452 18.613 9.456 18.842 9.296 18.917L7.463 19.768C7.186 19.896 6.832 20.06 6.491 20C6.151 19.939 5.875 19.663 5.659 19.448L4.552 18.341C4.337 18.125 4.061 17.849 4 17.509C3.94 17.168 4.104 16.814 4.232 16.537L5.083 14.704C5.158 14.544 5.387 14.548 5.454 14.711L5.454 14.711C5.522 14.874 5.363 15.04 5.198 14.979L3.299 14.284C3.013 14.179 2.647 14.045 2.448 13.761C2.25 13.478 2.25 13.087 2.25 12.783L2.25 11.217C2.25 10.913 2.25 10.522 2.448 10.239C2.647 9.955 3.013 9.821 3.299 9.716L5.198 9.021C5.363 8.96 5.522 9.126 5.454 9.289L5.454 9.289C5.387 9.452 5.158 9.456 5.083 9.296L4.232 7.463C4.104 7.186 3.94 6.832 4 6.491C4.061 6.151 4.337 5.875 4.552 5.659L5.659 4.552C5.875 4.337 6.151 4.061 6.491 4C6.832 3.94 7.186 4.104 7.463 4.232L9.296 5.083C9.456 5.158 9.452 5.387 9.289 5.454Z",
                    key: "gear",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9.625 12A2.375 2.375 0 1 1 14.375 12A2.375 2.375 0 1 1 9.625 12Z",
                    key: "hole",
                    part: Some("#1"),
                    host: Some("gear"),
                    ..LineLayer::SHELL
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
    ],
};

const PANEL_LEFT_OPEN: LineIconDef = LineIconDef {
    name: "panel-left-open",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["v"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::From(FromSpec {
                delay_ms: 0.0,
                by_group: false,
                stagger_ms: 80.0,
                freq_hz: 2.2,
                damping: 0.55,
                translate_x: Some(-4.0),
                translate_y: None,
                rotate_deg: None,
                scale: None,
                scale_x: None,
                scale_y: None,
                geom_scale_x: None,
                geom_scale_y: None,
                opacity: None,
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["chev"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[1.2, -0.2],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[
        LineSnapshot {
            stroke: 2.0,
            outline: &[
                LineLayer {
                    path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                    key: "frame",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9 5L9 19",
                    key: "v",
                    part: Some("#1"),
                    lit: true,
                    host: Some("frame"),
                    clips: &[LineClip {
                        key: "frame",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M14 15L17 12L14 9",
                    key: "chev",
                    part: Some("#2"),
                    lit: true,
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                    key: "frame",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9 6L9 18",
                    key: "v",
                    part: Some("#1"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M14 15L17 12L14 9",
                    key: "chev",
                    part: Some("#2"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 1.5,
            outline: &[
                LineLayer {
                    path_data: "M1.75 10.05C1.75 7.45 1.75 5.8 2.775 4.775C3.8 3.75 5.45 3.75 8.05 3.75L15.95 3.75C18.55 3.75 20.2 3.75 21.225 4.775C22.25 5.8 22.25 7.45 22.25 10.05L22.25 13.95C22.25 16.55 22.25 18.2 21.225 19.225C20.2 20.25 18.55 20.25 15.95 20.25L8.05 20.25C5.45 20.25 3.8 20.25 2.775 19.225C1.75 18.2 1.75 16.55 1.75 13.95Z",
                    key: "frame",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9 4.5L9 19.5",
                    key: "v",
                    part: Some("#1"),
                    lit: true,
                    host: Some("frame"),
                    clips: &[LineClip {
                        key: "frame",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M14 15L17 12L14 9",
                    key: "chev",
                    part: Some("#2"),
                    lit: true,
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M1.75 10.05C1.75 7.45 1.75 5.8 2.775 4.775C3.8 3.75 5.45 3.75 8.05 3.75L15.95 3.75C18.55 3.75 20.2 3.75 21.225 4.775C22.25 5.8 22.25 7.45 22.25 10.05L22.25 13.95C22.25 16.55 22.25 18.2 21.225 19.225C20.2 20.25 18.55 20.25 15.95 20.25L8.05 20.25C5.45 20.25 3.8 20.25 2.775 19.225C1.75 18.2 1.75 16.55 1.75 13.95Z",
                    key: "frame",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9 5.25L9 18.75",
                    key: "v",
                    part: Some("#1"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M14 15L17 12L14 9",
                    key: "chev",
                    part: Some("#2"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 2.5,
            outline: &[
                LineLayer {
                    path_data: "M2.25 9.65C2.25 7.421 2.25 6.007 3.129 5.129C4.007 4.25 5.421 4.25 7.65 4.25L16.35 4.25C18.579 4.25 19.993 4.25 20.871 5.129C21.75 6.007 21.75 7.421 21.75 9.65L21.75 14.35C21.75 16.579 21.75 17.993 20.871 18.871C19.993 19.75 18.579 19.75 16.35 19.75L7.65 19.75C5.421 19.75 4.007 19.75 3.129 18.871C2.25 17.993 2.25 16.579 2.25 14.35Z",
                    key: "frame",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9 5.5L9 18.5",
                    key: "v",
                    part: Some("#1"),
                    lit: true,
                    host: Some("frame"),
                    clips: &[LineClip {
                        key: "frame",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M14 15L17 12L14 9",
                    key: "chev",
                    part: Some("#2"),
                    lit: true,
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M2.25 9.65C2.25 7.421 2.25 6.007 3.129 5.129C4.007 4.25 5.421 4.25 7.65 4.25L16.35 4.25C18.579 4.25 19.993 4.25 20.871 5.129C21.75 6.007 21.75 7.421 21.75 9.65L21.75 14.35C21.75 16.579 21.75 17.993 20.871 18.871C19.993 19.75 18.579 19.75 16.35 19.75L7.65 19.75C5.421 19.75 4.007 19.75 3.129 18.871C2.25 17.993 2.25 16.579 2.25 14.35Z",
                    key: "frame",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9 6.75L9 17.25",
                    key: "v",
                    part: Some("#1"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M14 15L17 12L14 9",
                    key: "chev",
                    part: Some("#2"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
    ],
};

const PANEL_LEFT_CLOSE: LineIconDef = LineIconDef {
    name: "panel-left-close",
    effects: &[
        FxSpec {
            target: FxTarget::Groups(&[&["v"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[-3.5, 0.3],
                ..KeysSpec::DEFAULT
            }),
        },
        FxSpec {
            target: FxTarget::Groups(&[&["chev"]]),
            origin: None,
            origin_from_badge: false,
            kind: FxKind::Keys(KeysSpec {
                translate_x: &[-1.2, 0.2],
                ..KeysSpec::DEFAULT
            }),
        },
    ],
    snapshots: &[
        LineSnapshot {
            stroke: 2.0,
            outline: &[
                LineLayer {
                    path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                    key: "frame",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9 5L9 19",
                    key: "v",
                    part: Some("#1"),
                    lit: true,
                    host: Some("frame"),
                    clips: &[LineClip {
                        key: "frame",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M17 9L14 12L17 15",
                    key: "chev",
                    part: Some("#2"),
                    lit: true,
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M2 9.85C2 7.435 2 5.904 2.952 4.952C3.904 4 5.435 4 7.85 4L16.15 4C18.565 4 20.096 4 21.048 4.952C22 5.904 22 7.435 22 9.85L22 14.15C22 16.565 22 18.096 21.048 19.048C20.096 20 18.565 20 16.15 20L7.85 20C5.435 20 3.904 20 2.952 19.048C2 18.096 2 16.565 2 14.15Z",
                    key: "frame",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9 6L9 18",
                    key: "v",
                    part: Some("#1"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M17 9L14 12L17 15",
                    key: "chev",
                    part: Some("#2"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 1.5,
            outline: &[
                LineLayer {
                    path_data: "M1.75 10.05C1.75 7.45 1.75 5.8 2.775 4.775C3.8 3.75 5.45 3.75 8.05 3.75L15.95 3.75C18.55 3.75 20.2 3.75 21.225 4.775C22.25 5.8 22.25 7.45 22.25 10.05L22.25 13.95C22.25 16.55 22.25 18.2 21.225 19.225C20.2 20.25 18.55 20.25 15.95 20.25L8.05 20.25C5.45 20.25 3.8 20.25 2.775 19.225C1.75 18.2 1.75 16.55 1.75 13.95Z",
                    key: "frame",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9 4.5L9 19.5",
                    key: "v",
                    part: Some("#1"),
                    lit: true,
                    host: Some("frame"),
                    clips: &[LineClip {
                        key: "frame",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M17 9L14 12L17 15",
                    key: "chev",
                    part: Some("#2"),
                    lit: true,
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M1.75 10.05C1.75 7.45 1.75 5.8 2.775 4.775C3.8 3.75 5.45 3.75 8.05 3.75L15.95 3.75C18.55 3.75 20.2 3.75 21.225 4.775C22.25 5.8 22.25 7.45 22.25 10.05L22.25 13.95C22.25 16.55 22.25 18.2 21.225 19.225C20.2 20.25 18.55 20.25 15.95 20.25L8.05 20.25C5.45 20.25 3.8 20.25 2.775 19.225C1.75 18.2 1.75 16.55 1.75 13.95Z",
                    key: "frame",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9 5.25L9 18.75",
                    key: "v",
                    part: Some("#1"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M17 9L14 12L17 15",
                    key: "chev",
                    part: Some("#2"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
        LineSnapshot {
            stroke: 2.5,
            outline: &[
                LineLayer {
                    path_data: "M2.25 9.65C2.25 7.421 2.25 6.007 3.129 5.129C4.007 4.25 5.421 4.25 7.65 4.25L16.35 4.25C18.579 4.25 19.993 4.25 20.871 5.129C21.75 6.007 21.75 7.421 21.75 9.65L21.75 14.35C21.75 16.579 21.75 17.993 20.871 18.871C19.993 19.75 18.579 19.75 16.35 19.75L7.65 19.75C5.421 19.75 4.007 19.75 3.129 18.871C2.25 17.993 2.25 16.579 2.25 14.35Z",
                    key: "frame",
                    part: Some("#0"),
                    tint: true,
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9 5.5L9 18.5",
                    key: "v",
                    part: Some("#1"),
                    lit: true,
                    host: Some("frame"),
                    clips: &[LineClip {
                        key: "frame",
                        kind: ClipKind::In,
                        area: None,
                    }],
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M17 9L14 12L17 15",
                    key: "chev",
                    part: Some("#2"),
                    lit: true,
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
            ],
            fill: &[
                LineLayer {
                    path_data: "M2.25 9.65C2.25 7.421 2.25 6.007 3.129 5.129C4.007 4.25 5.421 4.25 7.65 4.25L16.35 4.25C18.579 4.25 19.993 4.25 20.871 5.129C21.75 6.007 21.75 7.421 21.75 9.65L21.75 14.35C21.75 16.579 21.75 17.993 20.871 18.871C19.993 19.75 18.579 19.75 16.35 19.75L7.65 19.75C5.421 19.75 4.007 19.75 3.129 18.871C2.25 17.993 2.25 16.579 2.25 14.35Z",
                    key: "frame",
                    part: Some("#0"),
                    ..LineLayer::SHELL
                },
                LineLayer {
                    path_data: "M9 6.75L9 17.25",
                    key: "v",
                    part: Some("#1"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
                LineLayer {
                    path_data: "M17 9L14 12L17 15",
                    key: "chev",
                    part: Some("#2"),
                    host: Some("frame"),
                    ..LineLayer::LINE
                },
            ],
            extra_areas: &[],
            accent_areas: &[],
        },
    ],
};
