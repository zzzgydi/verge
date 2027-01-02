// [INPUT]: 无依赖。数值是 GPUI deferred 的绘制优先级（with_priority 的 usize）。
// [OUTPUT]: 提供 OVERLAY、MODAL、MENU、TOAST 四个浮层优先级与 modal（一层模态按叠放号的优先级），经 crate 根转出为命名空间 layer。
// [POS]: foundation 层的浮层次序，web role.big.layer（LAYER 与 --layer-*）的桌面同序：overlay < modal < menu < viewer < toast。
//        GPUI 先画普通子元素，再按优先级画全部 deferred；同优先级按登记先后，嵌套的 deferred 后登记，所以子菜单压在主菜单上。
//        模态一档是 MODAL 到 MENU 之间的一段：每层模态取 MODAL 加叠放号，后开的那扇画在上面，与壳里登记的先后无关。
//        查看器不是 deferred：它是壳根的末一个普通子元素，压过页面与资料栏，而它自己的倍速菜单（MENU）浮在它上面。
//        所以 viewer 这一档只是次序上的位置，没有常量；模态压在查看器之上，与 web 不同。
//        数值只比大小，不与 web 的 z 值相等。读者只有 components 的四个浮层原语：modal.rs、menu.rs、tip.rs、toast.rs。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 浮层次序：deferred 的绘制优先级，与 web 的层同序。

/// 跟着指针或锚点的轻浮层（导航轨的墨色提示）
pub const OVERLAY: usize = 1;

/// 居中模态与整屏页的底档：一层模态的优先级是它加叠放号（modal），后开的在上
pub const MODAL: usize = 2;

/// 模态一档容得下的叠放号个数：叠放号是全 app 只增不减的计数，一次会话用不完
const STACK: usize = 1 << 30;

/// 菜单与子菜单：压过一切模态，模态里开的菜单因此不被遮罩盖住（web 同）
pub const MENU: usize = MODAL + STACK;

/// 全局消息卡：压过一切，模态与查看器开着时也看得见（web 同）
pub const TOAST: usize = MENU + 2;

/// 一层模态的绘制优先级：MODAL 加叠放号（ModalSlot 与 Shown::reveal 由合到开时取），夹在 MENU 之下。
/// GPUI 按优先级排 deferred，叠放因此只认号、不认登记先后
pub fn modal(raised: u64) -> usize {
    MODAL + raised.min(STACK as u64 - 1) as usize
}
