// [INPUT]: 依赖 gpui-kit 的 Element、ContentMask、Edges。
// [OUTPUT]: 提供 ClipBox（SurfaceExt::clip_bleed 的返回类型）；对 surface 提供 ClipBox::new。
// [POS]: primitives::surface 的裁切盒。它把子树裁进自身盒外扩 bleed 的矩形，给子面的阴影留余量。为滑入、换页而裁的容器用它代替 overflow_hidden。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui_kit::*;

// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
// ClipBox：把子树裁进「自身盒外扩 bleed」的矩形。
// 祖先的矩形裁切贴着子面的外沿时，子面的阴影被切成直线；为滑入、换页而裁的容器一律用它代替 overflow_hidden，
// bleed 不小于其中子面的 Look::reach（壳取面板间距）。滚动容器的裁切是视口本身，余量由内容的内距给
// ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━

/// 四边各外扩 bleed 裁切的盒；inner 本身不应再 overflow_hidden
pub struct ClipBox<E> {
    inner: E,
    bleed: Edges<f32>,
}

impl<E: Element> ClipBox<E> {
    pub(super) fn new(inner: E, bleed: Edges<f32>) -> Self {
        Self { inner, bleed }
    }

    fn mask(&self, bounds: Bounds<Pixels>) -> Option<ContentMask<Pixels>> {
        let b = &self.bleed;
        Some(ContentMask {
            bounds: bounds.extend(Edges {
                top: px(b.top),
                right: px(b.right),
                bottom: px(b.bottom),
                left: px(b.left),
            }),
        })
    }
}

impl<E: Element> Element for ClipBox<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.inner.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.inner.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.inner.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        window.with_content_mask(self.mask(bounds), |window| {
            self.inner
                .prepaint(id, inspector_id, bounds, layout, window, cx)
        })
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(self.mask(bounds), |window| {
            self.inner
                .paint(id, inspector_id, bounds, layout, prepaint, window, cx)
        })
    }

    fn a11y_role(&self) -> Option<accesskit::Role> {
        self.inner.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.inner.write_a11y_info(node)
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        self.inner.a11y_synthetic_children(prepaint, builder)
    }
}

forward!(ClipBox);

impl<E: Element> IntoElement for ClipBox<E> {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
