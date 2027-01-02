// [INPUT]: 依赖 gpui-kit（gpui 的 Global、RenderImage、img），geometry 的 Outline（裁形），foundation::motion 的转场登记表 transition::ARRIVE 与 MotionExt（到达的真图 fade_in）。
// [OUTPUT]: 提供 图片请求、状态接缝、预取与显式重试；layer 与 layer_cover 共享占位与淡入。
// [POS]: primitives 层的与图片管线之间唯一的接缝：组件只说「画哪张、画多大、裁成什么形」，不认识网络、磁盘与解码。管线 cell-desktop/image实现 Pictures 并由宿主 install，没装时一律落占位（预览与测试照样能画）。Avatar、RemoteImage、MediaAlbum 都经它。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

//! 动态图片接缝：组件说画哪张、多大、什么形，取数与解码归宿主装的管线。

use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::*;

use crate::foundation::motion::{MotionExt, transition};
use crate::geometry::Outline;

/// 一张要画的图：来路是不透明的 URI（http(s)、data:、宿主登记的 scheme 如 im-media:），管线按 scheme 找取数者；
/// 占位同样是一张图的 URI（通常是内核把 ThumbHash 解成的 data URL），真图未到时垫底
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Picture {
    pub uri: SharedString,
    pub placeholder: Option<SharedString>,
}

impl Picture {
    /// 以 URI 造一张图。
    pub fn new(uri: impl Into<SharedString>) -> Self {
        Self {
            uri: uri.into(),
            placeholder: None,
        }
    }

    /// 真图未到时垫底的占位 URI；空串视为没有。
    pub fn placeholder(mut self, uri: Option<SharedString>) -> Self {
        self.placeholder = uri.filter(|u| !u.is_empty());
        self
    }
}

/// 预裁的形：轮廓（坐标相对请求的盒、逻辑像素）按 even_odd 或非零规则裁进图的 alpha，在后台做一次、随图进缓存；
/// id 认形——同一个 id 必须是同一条轮廓（它进缓存键）
#[derive(Clone, Debug)]
pub struct Clip {
    pub id: SharedString,
    pub outline: Arc<Outline>,
    pub even_odd: bool,
}

/// 一次取图：画多大（逻辑像素，管线乘屏幕像素比再降采样，铺满裁中）与裁成什么形
#[derive(Clone, Debug)]
pub struct PictureRequest {
    pub picture: Picture,
    pub size: (f32, f32),
    pub clip: Option<Clip>,
}

/// 此刻能画什么：真图、占位，或两者都没有（取不到时 failed，交组件落自己的占位：首字、群字形、底色）
#[derive(Clone, Default)]
pub struct PictureState {
    pub image: Option<Arc<RenderImage>>,
    pub placeholder: Option<Arc<RenderImage>>,
    /// 真图是等来的（不是内存里现成的）：到达的时刻，组件据此淡入
    pub arrived: Option<Instant>,
    pub failed: bool,
}

impl PictureState {
    /// 还在等真图（组件不落首字一类的兜底，只铺底）
    pub fn pending(&self) -> bool {
        self.image.is_none() && !self.failed
    }

    /// 真图是否仍在到达淡入期间
    pub fn fading(&self) -> bool {
        self.arrived
            .is_some_and(|t| t.elapsed().as_secs_f32() < transition::ARRIVE.secs())
    }
}

/// 取图者：管线实现它。request 在渲染里调——内存命中即同步给图；没命中就登记「这一帧的这个视图要它」、后台去取，到了只重画要过它的视图
pub trait Pictures: 'static {
    /// 取一张图：内存命中即给图，没命中就登记并后台去取。
    fn request(&self, req: &PictureRequest, window: &mut Window, cx: &mut App) -> PictureState;
    /// 预取（即将滚到的）：低优先级、不挂在任何视图上，到了只进缓存
    fn prefetch(&self, reqs: &[PictureRequest], scale: f32, cx: &mut App);
    /// 丢掉这张图的失败记录并重取。
    fn retry(&self, picture: &Picture, cx: &mut App);
}

struct Installed(Rc<dyn Pictures>);

impl Global for Installed {}

/// 宿主在启动时装上管线
pub fn install(pictures: impl Pictures, cx: &mut App) {
    cx.set_global(Installed(Rc::new(pictures)));
}

/// 组件取图的唯一入口；没装管线即「取不到」
pub fn request(req: &PictureRequest, window: &mut Window, cx: &mut App) -> PictureState {
    match cx.try_global::<Installed>().map(|g| g.0.clone()) {
        Some(p) => p.request(req, window, cx),
        None => PictureState {
            failed: true,
            ..Default::default()
        },
    }
}

/// 重取一张取失败的图；没装管线时什么也不做。
pub fn retry(picture: &Picture, cx: &mut App) {
    if let Some(p) = cx.try_global::<Installed>().map(|g| g.0.clone()) {
        p.retry(picture, cx);
    }
}

/// 预取即将用到的图；没装管线时什么也不做。
pub fn prefetch(reqs: &[PictureRequest], window: &Window, cx: &mut App) {
    if let Some(p) = cx.try_global::<Installed>().map(|g| g.0.clone()) {
        p.prefetch(reqs, window.scale_factor(), cx);
    }
}

fn bitmap(image: Arc<RenderImage>, radii: Corners<Pixels>, cover: bool) -> Img {
    img(ImageSource::Render(image))
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .object_fit(if cover {
            ObjectFit::Cover
        } else {
            ObjectFit::Fill
        })
        .rounded_tl(radii.top_left)
        .rounded_tr(radii.top_right)
        .rounded_bl(radii.bottom_left)
        .rounded_br(radii.bottom_right)
}

/// 图层：占位垫底、真图在上，刚等到的真图按 quick 淡入；图已按盒降采样并按形预裁，这里只贴方图。
pub fn layer(id: impl Into<SharedString>, state: &PictureState) -> Div {
    layer_mode(id, state, Corners::default(), false)
}

/// 查看器复用同一占位与淡入，取 contain 成品后在动画盒内 cover 裁切；radii 走 GPUI 精灵的圆弧裁切。
pub fn layer_cover(
    id: impl Into<SharedString>,
    state: &PictureState,
    radii: Corners<Pixels>,
) -> Div {
    layer_mode(id, state, radii, true)
}

fn layer_mode(
    id: impl Into<SharedString>,
    state: &PictureState,
    radii: Corners<Pixels>,
    cover: bool,
) -> Div {
    let id: SharedString = id.into();
    let under = state
        .placeholder
        .clone()
        .filter(|_| state.image.is_none() || state.fading())
        .map(|p| bitmap(p, radii, cover));
    let over = state.image.clone().map(|i| {
        let el = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(bitmap(i, radii, cover));
        if state.fading() {
            el.fade_in(ElementId::Name(id.clone()), transition::ARRIVE)
                .into_any_element()
        } else {
            el.into_any_element()
        }
    });
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .children(under)
        .children(over)
}
