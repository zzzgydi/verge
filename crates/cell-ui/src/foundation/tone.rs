// [INPUT]: 无依赖。
// [OUTPUT]: 提供 Tone。Tone 是一个令牌的亮暗两值。
// [POS]: foundation 层的令牌值类型。palette 与 tokens 两份生成物只用这些类型落值。取色经 theme::ink。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

/// 一个令牌的亮暗两值，sRGB 的 0xRRGGBBAA。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tone {
    /// 亮色模式的值。
    pub light: u32,
    /// 暗色模式的值。
    pub dark: u32,
}

impl Tone {
    /// 由亮暗两值造一个令牌。
    pub const fn new(light: u32, dark: u32) -> Self {
        Self { light, dark }
    }

    /// 按此刻的明暗取值。
    pub const fn of(self, dark: bool) -> u32 {
        if dark { self.dark } else { self.light }
    }
}
