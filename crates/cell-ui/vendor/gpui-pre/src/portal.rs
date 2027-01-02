// [INPUT]: 依赖 crate 的 Bounds、CornerMask、Corners、Hitbox、HitboxId、Pixels、Point 与 smallvec。
// [OUTPUT]: 导出 PendingPortal、PortalRegion、PortalHitMap（GPU 透孔容器的帧级裁剪与遮挡命中表）及 Windows 合成输入契约（WindowsUnderlayHost / WindowsPortalMouseKind / WindowsPortalEvent / WindowsPortalInputHandler）。
// [POS]: GPUI GPU 管线原生容器（五指山）的跨平台命中与裁剪真相层。按画序记录每一枚透孔的矩形裁剪、超椭圆自身角、祖先圆角遮罩与一切排在其后的 GPUI 浮层 Hitbox，供 macOS NSView::hitTest: 与 Windows WndProc 零锁判定指针归属原生层还是 GPUI 浮层。带单测。
// [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use crate::{Bounds, CornerMask, Corners, Hitbox, HitboxId, Pixels, Point, point, px, size};
use smallvec::SmallVec;

#[cfg(target_os = "windows")]
use std::{ffi::c_void, rc::Rc};

/// Frame-local record collected when a GPU portal underlay is painted.
#[derive(Clone, Debug)]
pub(crate) struct PendingPortal {
    pub(crate) id: u64,
    pub(crate) hitbox_id: HitboxId,
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) content_mask: Bounds<Pixels>,
    pub(crate) corner_radii: Corners<Pixels>,
    pub(crate) corner_shape: f32,
    pub(crate) corner_mask: CornerMask<Pixels>,
}

/// Resolved GPU portal region in unzoomed platform logical coordinates.
#[derive(Clone, Debug)]
pub struct PortalRegion {
    /// Stable portal identifier (e.g. WebView instance ID).
    pub id: u64,
    /// Unclipped layout bounds of the portal in unzoomed window logical pixels.
    pub bounds: Bounds<Pixels>,
    /// Visible clipped rectangle (`bounds ∩ content_mask`) in unzoomed window logical pixels.
    pub clipped_bounds: Bounds<Pixels>,
    /// Own corner radii in unzoomed window logical pixels.
    pub corner_radii: Corners<Pixels>,
    /// CSS superellipse K parameter (`<= 1.0` circular arc, `2.0` squircle).
    pub corner_shape: f32,
    /// Ancestor rounded content mask in unzoomed window logical pixels.
    pub corner_mask: CornerMask<Pixels>,
    /// Clipped rectangles of all GPUI hitboxes painted after this portal that intersect it.
    pub occluders: SmallVec<[Bounds<Pixels>; 8]>,
}

impl PortalRegion {
    /// Returns true if `pt` lies inside the portal's visible clipped shape (rect + own squircle + ancestor corner mask).
    pub fn contains_point(&self, pt: Point<Pixels>) -> bool {
        if self.clipped_bounds.is_empty() || !self.clipped_bounds.contains(&pt) {
            return false;
        }
        if shaped_quad_sdf(pt, self.bounds, self.corner_radii, self.corner_shape) > 0.0 {
            return false;
        }
        corner_mask_contains(pt, &self.corner_mask)
    }

    /// Returns true if any GPUI overlay hitbox painted above this portal covers `pt`.
    pub fn is_occluded_at(&self, pt: Point<Pixels>) -> bool {
        self.occluders.iter().any(|rect| rect.contains(&pt))
    }
}

/// Immutable frame snapshot of all active GPU portals in back-to-front paint order.
#[derive(Clone, Debug, Default)]
pub struct PortalHitMap {
    portals: Vec<PortalRegion>,
}

impl PortalHitMap {
    /// Builds a `PortalHitMap` from painted portals and the finalized frame hitboxes, scaling GPUI pixels by `zoom` into unzoomed platform logical coordinates.
    pub(crate) fn build(pending: &[PendingPortal], hitboxes: &[Hitbox], zoom: f32) -> Self {
        if pending.is_empty() {
            return Self::default();
        }
        let z = if zoom.is_finite() && zoom > 0.05 { zoom } else { 1.0 };
        let mut portals = Vec::with_capacity(pending.len());
        for p in pending {
            let gpui_clipped = p.bounds.intersect(&p.content_mask);
            if gpui_clipped.is_empty() {
                continue;
            }
            let portal_hb_index = hitboxes.iter().position(|hb| hb.id == p.hitbox_id);
            let mut occluders = SmallVec::new();
            if let Some(start_ix) = portal_hb_index {
                for hb in &hitboxes[(start_ix + 1)..] {
                    let hb_clipped = hb.bounds.intersect(&hb.content_mask.bounds);
                    if hb_clipped.is_empty() {
                        continue;
                    }
                    let overlap = hb_clipped.intersect(&gpui_clipped);
                    if !overlap.is_empty() {
                        occluders.push(scale_bounds(overlap, z));
                    }
                }
            }
            portals.push(PortalRegion {
                id: p.id,
                bounds: scale_bounds(p.bounds, z),
                clipped_bounds: scale_bounds(gpui_clipped, z),
                corner_radii: scale_corners(p.corner_radii, z),
                corner_shape: p.corner_shape,
                corner_mask: scale_corner_mask(&p.corner_mask, z),
                occluders,
            });
        }
        Self { portals }
    }

    /// Constructs a `PortalHitMap` directly from resolved portal regions in back-to-front paint order.
    pub fn from_regions(portals: Vec<PortalRegion>) -> Self {
        Self { portals }
    }

    /// Returns true when no GPU portals are active in the current frame.
    pub fn is_empty(&self) -> bool {
        self.portals.is_empty()
    }

    /// Returns all active portal regions in back-to-front paint order.
    pub fn portals(&self) -> &[PortalRegion] {
        &self.portals
    }

    /// Returns `Some(portal_id)` if `pt` (unzoomed platform logical coordinates) hits an unobstructed portal, or `None` if GPUI owns `pt`.
    pub fn hit_test(&self, pt: Point<Pixels>) -> Option<u64> {
        for portal in self.portals.iter().rev() {
            if !portal.contains_point(pt) {
                continue;
            }
            if portal.is_occluded_at(pt) {
                return None;
            }
            return Some(portal.id);
        }
        None
    }
}

/// Scales logical bounds by `zoom` into unzoomed platform coordinates.
fn scale_bounds(b: Bounds<Pixels>, z: f32) -> Bounds<Pixels> {
    Bounds {
        origin: point(px(f32::from(b.origin.x) * z), px(f32::from(b.origin.y) * z)),
        size: size(px(f32::from(b.size.width) * z), px(f32::from(b.size.height) * z)),
    }
}

/// Scales corner radii by `zoom`.
fn scale_corners(c: Corners<Pixels>, z: f32) -> Corners<Pixels> {
    Corners {
        top_left: px(f32::from(c.top_left) * z),
        top_right: px(f32::from(c.top_right) * z),
        bottom_right: px(f32::from(c.bottom_right) * z),
        bottom_left: px(f32::from(c.bottom_left) * z),
    }
}

/// Scales an ancestor rounded corner mask by `zoom`.
fn scale_corner_mask(m: &CornerMask<Pixels>, z: f32) -> CornerMask<Pixels> {
    CornerMask {
        bounds: scale_bounds(m.bounds, z),
        corner_radii: scale_corners(m.corner_radii, z),
        corner_shape: m.corner_shape,
    }
}

/// Tests whether `pt` lies inside an ancestor superellipse `CornerMask` (all-zero radii = no clip).
fn corner_mask_contains(pt: Point<Pixels>, mask: &CornerMask<Pixels>) -> bool {
    let r = mask.corner_radii;
    if f32::from(r.top_left) <= 0.0
        && f32::from(r.top_right) <= 0.0
        && f32::from(r.bottom_right) <= 0.0
        && f32::from(r.bottom_left) <= 0.0
    {
        return true;
    }
    shaped_quad_sdf(pt, mask.bounds, mask.corner_radii, mask.corner_shape) <= 0.0
}

/// CPU mirror of Metal/HLSL `shaped_quad_sdf` so pointer hit-testing matches GPU clipping pixel-for-pixel.
fn shaped_quad_sdf(
    pt: Point<Pixels>,
    bounds: Bounds<Pixels>,
    corner_radii: Corners<Pixels>,
    corner_shape: f32,
) -> f32 {
    let hw = f32::from(bounds.size.width) * 0.5;
    let hh = f32::from(bounds.size.height) * 0.5;
    let cx = f32::from(bounds.origin.x) + hw;
    let cy = f32::from(bounds.origin.y) + hh;
    let dx = f32::from(pt.x) - cx;
    let dy = f32::from(pt.y) - cy;
    let radius = if dx < 0.0 {
        if dy < 0.0 {
            f32::from(corner_radii.top_left)
        } else {
            f32::from(corner_radii.bottom_left)
        }
    } else if dy < 0.0 {
        f32::from(corner_radii.top_right)
    } else {
        f32::from(corner_radii.bottom_right)
    };
    let radius = radius.max(0.0);
    let qx = dx.abs() - hw + radius;
    let qy = dy.abs() - hh + radius;
    let exponent = if corner_shape > 1.0 { corner_shape.exp2() } else { 2.0 };
    if exponent == 2.0 || radius == 0.0 {
        if radius == 0.0 {
            return qx.max(qy);
        }
        let px = qx.max(0.0);
        let py = qy.max(0.0);
        return (px * px + py * py).sqrt() + qx.max(qy).min(0.0) - radius;
    }
    let px = qx.max(0.0);
    let py = qy.max(0.0);
    let inside = qx.max(qy).min(0.0);
    let m = px.max(py);
    if m <= 0.0 {
        return inside - radius;
    }
    let ux = px / m;
    let uy = py / m;
    let norm_unit = (ux.powf(exponent) + uy.powf(exponent)).powf(1.0 / exponent);
    let gx = ux.powf(exponent - 1.0) / norm_unit.powf(exponent - 1.0);
    let gy = uy.powf(exponent - 1.0) / norm_unit.powf(exponent - 1.0);
    let glen = (gx * gx + gy * gy).sqrt().max(1e-6);
    (m * norm_unit - radius) / glen + inside
}

/// Raw DirectComposition underlay host pointers exposed by `gpui-pre-windows` for composited native portals.
#[cfg(target_os = "windows")]
#[derive(Clone, Copy, Debug)]
pub struct WindowsUnderlayHost {
    /// Non-owning raw `IDCompositionDevice*` pointer (caller must `AddRef` if retaining).
    pub comp_device: *mut c_void,
    /// Non-owning raw `IDCompositionVisual*` underlay container positioned behind GPUI's swap chain visual.
    pub parent_visual: *mut c_void,
}

/// Mouse/wheel event kinds forwarded from `gpui-pre-windows` to a composited WebView2 portal.
#[cfg(target_os = "windows")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowsPortalMouseKind {
    /// Mouse moved (`WM_MOUSEMOVE`).
    Move,
    /// Mouse left the portal (`WM_MOUSELEAVE` or moved onto GPUI chrome/overlay).
    Leave,
    /// Left button down (`WM_LBUTTONDOWN`).
    LeftDown,
    /// Left button up (`WM_LBUTTONUP`).
    LeftUp,
    /// Left button double-click (`WM_LBUTTONDBLCLK`).
    LeftDoubleClick,
    /// Right button down (`WM_RBUTTONDOWN`).
    RightDown,
    /// Right button up (`WM_RBUTTONUP`).
    RightUp,
    /// Right button double-click (`WM_RBUTTONDBLCLK`).
    RightDoubleClick,
    /// Middle button down (`WM_MBUTTONDOWN`).
    MiddleDown,
    /// Middle button up (`WM_MBUTTONUP`).
    MiddleUp,
    /// Middle button double-click (`WM_MBUTTONDBLCLK`).
    MiddleDoubleClick,
    /// X button down (`WM_XBUTTONDOWN`).
    XDown,
    /// X button up (`WM_XBUTTONUP`).
    XUp,
    /// Vertical wheel (`WM_MOUSEWHEEL`).
    Wheel,
    /// Horizontal wheel (`WM_MOUSEHWHEEL`).
    HorizontalWheel,
}

/// Input or cursor query dispatched to a Windows composited portal handler.
#[cfg(target_os = "windows")]
#[derive(Clone, Copy, Debug)]
pub enum WindowsPortalEvent {
    /// Forward a mouse/wheel message (physical client coordinates + Win32 virtual-key flags + mouse_data).
    Mouse {
        /// Event kind.
        kind: WindowsPortalMouseKind,
        /// Win32 `MK_*` virtual-key bitmask.
        virtual_keys: u32,
        /// Wheel delta or XBUTTON id.
        mouse_data: u32,
        /// Physical client X coordinate in parent HWND.
        x: i32,
        /// Physical client Y coordinate in parent HWND.
        y: i32,
    },
    /// Query the portal's current Win32 `HCURSOR` (returned as `Some(hcursor as isize)`).
    QueryCursor,
}

/// Main-thread callback registered by a Windows composited portal to receive mouse/wheel/cursor routing.
#[cfg(target_os = "windows")]
pub type WindowsPortalInputHandler = Rc<dyn Fn(WindowsPortalEvent) -> Option<isize>>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ContentMask, HitboxBehavior};

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) }
    }

    fn hitbox(id: u64, bounds: Bounds<Pixels>, behavior: HitboxBehavior) -> Hitbox {
        Hitbox {
            id: HitboxId::from_raw_for_test(id),
            bounds,
            content_mask: ContentMask { bounds: rect(0.0, 0.0, 2000.0, 2000.0) },
            behavior,
        }
    }

    #[test]
    fn portal_clipped_by_ancestor_content_mask_blocks_outside_clicks() {
        let portal_hb = hitbox(10, rect(0.0, 100.0, 400.0, 300.0), HitboxBehavior::BlockMouse);
        let pending = vec![PendingPortal {
            id: 1,
            hitbox_id: portal_hb.id,
            bounds: rect(0.0, 100.0, 400.0, 300.0),
            // Ancestor scroll container clips top 50px and right 100px
            content_mask: rect(0.0, 150.0, 300.0, 250.0),
            corner_radii: Corners::all(px(0.0)),
            corner_shape: 0.0,
            corner_mask: CornerMask::default(),
        }];
        let map = PortalHitMap::build(&pending, &[portal_hb], 1.0);
        // Inside visible clipped region
        assert_eq!(map.hit_test(point(px(150.0), px(250.0))), Some(1));
        // Inside unclipped portal bounds, but clipped out by ancestor scroll container!
        assert_eq!(map.hit_test(point(px(150.0), px(120.0))), None);
        assert_eq!(map.hit_test(point(px(350.0), px(250.0))), None);
    }

    #[test]
    fn higher_z_overlay_occludes_portal_while_lower_z_background_does_not() {
        let bg_hb = hitbox(1, rect(0.0, 0.0, 800.0, 600.0), HitboxBehavior::Normal);
        let portal_hb = hitbox(2, rect(100.0, 100.0, 400.0, 300.0), HitboxBehavior::BlockMouse);
        let dropdown_hb = hitbox(3, rect(200.0, 100.0, 150.0, 120.0), HitboxBehavior::BlockMouse);
        let pending = vec![PendingPortal {
            id: 42,
            hitbox_id: portal_hb.id,
            bounds: rect(100.0, 100.0, 400.0, 300.0),
            content_mask: rect(0.0, 0.0, 800.0, 600.0),
            corner_radii: Corners::all(px(0.0)),
            corner_shape: 0.0,
            corner_mask: CornerMask::default(),
        }];
        let map = PortalHitMap::build(&pending, &[bg_hb, portal_hb, dropdown_hb], 1.0);
        // Over dropdown above portal -> GPUI wins!
        assert_eq!(map.hit_test(point(px(250.0), px(150.0))), None);
        // Inside portal outside dropdown -> WebView portal wins (background hitbox behind it does NOT occlude!)
        assert_eq!(map.hit_test(point(px(150.0), px(250.0))), Some(42));
    }

    #[test]
    fn squircle_corners_and_ancestor_corner_mask_clip_hit_test() {
        let portal_hb = hitbox(1, rect(0.0, 0.0, 200.0, 200.0), HitboxBehavior::BlockMouse);
        let pending = vec![PendingPortal {
            id: 7,
            hitbox_id: portal_hb.id,
            bounds: rect(0.0, 0.0, 200.0, 200.0),
            content_mask: rect(0.0, 0.0, 200.0, 200.0),
            corner_radii: Corners::all(px(40.0)),
            corner_shape: 2.0,
            corner_mask: CornerMask::default(),
        }];
        let map = PortalHitMap::build(&pending, &[portal_hb], 1.0);
        // Center is inside
        assert_eq!(map.hit_test(point(px(100.0), px(100.0))), Some(7));
        // Extreme top-left corner (1, 1) is outside squircle curve
        assert_eq!(map.hit_test(point(px(1.0), px(1.0))), None);
    }

    #[test]
    fn interleaved_multi_portal_stack_and_zoom_scaling() {
        let p1_hb = hitbox(1, rect(0.0, 0.0, 300.0, 300.0), HitboxBehavior::BlockMouse);
        let mid_overlay = hitbox(2, rect(50.0, 50.0, 100.0, 100.0), HitboxBehavior::BlockMouse);
        let p2_hb = hitbox(3, rect(100.0, 100.0, 200.0, 200.0), HitboxBehavior::BlockMouse);
        let top_modal = hitbox(4, rect(180.0, 180.0, 50.0, 50.0), HitboxBehavior::BlockMouse);
        let pending = vec![
            PendingPortal {
                id: 101,
                hitbox_id: p1_hb.id,
                bounds: rect(0.0, 0.0, 300.0, 300.0),
                content_mask: rect(0.0, 0.0, 500.0, 500.0),
                corner_radii: Corners::all(px(0.0)),
                corner_shape: 0.0,
                corner_mask: CornerMask::default(),
            },
            PendingPortal {
                id: 202,
                hitbox_id: p2_hb.id,
                bounds: rect(100.0, 100.0, 200.0, 200.0),
                content_mask: rect(0.0, 0.0, 500.0, 500.0),
                corner_radii: Corners::all(px(0.0)),
                corner_shape: 0.0,
                corner_mask: CornerMask::default(),
            },
        ];
        // Zoom = 0.8 -> unzoomed coordinates are 0.8x GPUI logical coordinates
        let map = PortalHitMap::build(&pending, &[p1_hb, mid_overlay, p2_hb, top_modal], 0.8);
        // Point (20, 20) in GPUI = (16, 16) unzoomed -> Portal 101
        assert_eq!(map.hit_test(point(px(16.0), px(16.0))), Some(101));
        // Point (75, 75) in GPUI = (60, 60) unzoomed -> middle overlay over P1 -> GPUI wins
        assert_eq!(map.hit_test(point(px(60.0), px(60.0))), None);
        // Point (120, 120) in GPUI = (96, 96) unzoomed -> P2 is ABOVE middle overlay -> Portal 202 wins!
        assert_eq!(map.hit_test(point(px(96.0), px(96.0))), Some(202));
        // Point (200, 200) in GPUI = (160, 160) unzoomed -> top_modal is ABOVE P2 -> GPUI wins!
        assert_eq!(map.hit_test(point(px(160.0), px(160.0))), None);
    }
}
