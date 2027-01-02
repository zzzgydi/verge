// [INPUT]: 无依赖（纯几何）。
// [OUTPUT]: 提供 P、Seg、Outline、KAPPA 与子模块 corner、capsule、bubble、avatar、convex、cutout、shadow。P 是点。Seg 是路径的一段。Outline 是闭合轮廓的段序列。corner 是连续曲率角与平滑圆角矩形。capsule 是胶囊。bubble 是气泡轮廓。avatar 是头像轮廓。convex 是凸区域求交。cutout 是封面让出头像的流体相切轮廓。shadow 是表面与阴影的层几何。
// [POS]: cell-ui 桌面一端的几何真相：与 web的 smooth-corner.ts、bubble-path.ts、avatar-geometry.ts 逐式同构，只出段序列不碰 GPUI。画法在 primitives::paint，面的画法在 primitives::surface。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 纯几何：与 web、iOS 逐式同构的轮廓，只出段序列，不碰 GPUI。

pub mod avatar;
pub mod bubble;
pub mod capsule;
pub mod convex;
pub mod corner;
pub mod cutout;
pub mod shadow;

/// 四分之一圆弧的三次近似系数（控制柄 = 半径 × KAPPA）
pub const KAPPA: f32 = 0.552_284_8;

/// 点（x, y），y 朝下，单位 px
pub type P = [f32; 2];

/// 路径的一段：web 的 SVG d 的四种命令
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(P),
    Line(P),
    Cubic(P, P, P),
    Close,
}

/// 一条轮廓：可含多条子路径（每条以 Move 起、Close 收），填充规则由画的一方定
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    pub segs: Vec<Seg>,
    current: P,
}

impl Outline {
    /// 一条空轮廓。
    pub fn new() -> Self {
        Self::default()
    }

    /// 笔尖此刻的位置（尾巴接续切线时要用）
    pub fn current(&self) -> P {
        self.current
    }

    /// 起一条子路径。
    pub fn move_to(&mut self, p: P) {
        self.segs.push(Seg::Move(p));
        self.current = p;
    }

    /// 直线到 p。
    pub fn line_to(&mut self, p: P) {
        self.segs.push(Seg::Line(p));
        self.current = p;
    }

    /// 三次贝塞尔到 to。
    pub fn cubic_to(&mut self, c1: P, c2: P, to: P) {
        self.segs.push(Seg::Cubic(c1, c2, to));
        self.current = to;
    }

    /// 闭合当前子路径。
    pub fn close(&mut self) {
        self.segs.push(Seg::Close);
    }

    /// 把另一条轮廓接进来（窗框、凹口这类子路径）
    pub fn extend(&mut self, other: &Outline) {
        self.segs.extend_from_slice(&other.segs);
        self.current = other.current;
    }

    /// 逐点换坐标（镜像、平移）
    pub fn map(&self, f: impl Fn(P) -> P) -> Outline {
        let segs = self
            .segs
            .iter()
            .map(|s| match *s {
                Seg::Move(p) => Seg::Move(f(p)),
                Seg::Line(p) => Seg::Line(f(p)),
                Seg::Cubic(a, b, c) => Seg::Cubic(f(a), f(b), f(c)),
                Seg::Close => Seg::Close,
            })
            .collect();
        Outline {
            segs,
            current: f(self.current),
        }
    }
}
