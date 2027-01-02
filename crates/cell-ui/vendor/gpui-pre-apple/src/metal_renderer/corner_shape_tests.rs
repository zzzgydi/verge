//! [cell] CSS corner-shape 的无头像素测：同一圆角半径，superellipse(2) 比圆角更贴近外角，
//! 落在两条曲线之间的像素在圆角下是空的、在 squircle 下是实的；影与图片走同一个距离函数。
//! [bees] 圆角面的一角只有一种形：同 K 同半径的 backdrop 模糊与 squircle 底逐像素同覆盖率；
//! 贴着面内沿的子底取同心内角（平滑角半径减发丝线宽）才不出面，直角的子底在角外留一块方形毛刺。
//! [bees] 圆角内容遮罩：同 K 同半径的 CornerMask 把直角子底、文字以外的各图元裁成与卡逐像素同覆盖率；
//! 四角全 0 的遮罩与没有遮罩逐像素相同。

use super::*;
use gpui::{Corners, Hsla, Quad, Shadow, white};

fn px(v: f32) -> ScaledPixels {
    ScaledPixels(v)
}

fn full() -> Bounds<ScaledPixels> {
    Bounds { origin: point(px(0.), px(0.)), size: size(px(64.), px(64.)) }
}

fn render(scene: &mut Scene) -> RgbaImage {
    scene.finish();
    let mut renderer = MetalRenderer::new_headless(Arc::new(Mutex::new(InstanceBufferPool::default())));
    renderer.render_scene_to_image(scene, size(DevicePixels(64), DevicePixels(64))).unwrap()
}

fn black() -> Hsla {
    Hsla { h: 0., s: 0., l: 0., a: 1. }
}

fn quad_with(corner_shape: f32) -> RgbaImage {
    let mut scene = Scene::default();
    scene.insert_primitive(Quad { bounds: full(), content_mask: ContentMask { bounds: full() }, background: black().into(), ..Default::default() });
    scene.insert_primitive(Quad {
        bounds: full(),
        content_mask: ContentMask { bounds: full() },
        background: white().into(),
        corner_radii: Corners::all(px(24.)),
        corner_shape,
        ..Default::default()
    });
    render(&mut scene)
}

#[test]
fn squircle_fills_between_circle_and_corner() {
    // (6, 6)：离圆心 (24, 24) 25.5 > 24，在圆外；(18/24)⁴ × 2 ≈ 0.63 < 1，在 n = 4 的超椭圆内
    let round = quad_with(1.).get_pixel(6, 6).0[0];
    let squircle = quad_with(2.).get_pixel(6, 6).0[0];
    assert!(round < 60, "round corner leaves (6,6) empty, got {round}");
    assert!(squircle > 200, "squircle covers (6,6), got {squircle}");
    // 直边与角的最外点两者相同
    assert_eq!(quad_with(2.).get_pixel(32, 0).0[0], quad_with(1.).get_pixel(32, 0).0[0]);
    assert!(quad_with(2.).get_pixel(0, 0).0[0] < 30);
}

#[test]
fn zeroed_shape_stays_round() {
    // Default 出来的 0 与 1 同是圆角（别处按 Default 构造的 Quad 不受影响）
    assert_eq!(quad_with(0.).get_pixel(6, 6).0[0], quad_with(1.).get_pixel(6, 6).0[0]);
}

#[test]
fn crisp_shadow_takes_the_shape() {
    let shadow = |corner_shape| {
        let mut scene = Scene::default();
        scene.insert_primitive(Quad { bounds: full(), content_mask: ContentMask { bounds: full() }, background: black().into(), ..Default::default() });
        scene.insert_primitive(Shadow {
            order: 0,
            blur_radius: px(0.),
            inset: 0,
            bounds: full(),
            content_mask: ContentMask { bounds: full() },
            corner_radii: Corners::all(px(24.)),
            color: white(),
            element_bounds: full(),
            element_corner_radii: Corners::all(px(24.)),
            corner_shape,
            corner_mask: Default::default(),
        });
        render(&mut scene).get_pixel(6, 6).0[0]
    };
    assert!(shadow(1.) < 60 && shadow(2.) > 200, "got {} / {}", shadow(1.), shadow(2.));
}

// ─── [bees] 一角一形：模糊、底与贴边子底 ─────────────────────────────────
// 卡角是 app 的 radius::CARD = 14（平滑角），vendor 收 CSS squircle 半径 14 / 0.565 ≈ 24.78；
// 发丝线 1，同心内角 13 / 0.565 ≈ 23.01

const CARD_CSS: f32 = 14. / 0.565;
const INNER_CSS: f32 = 13. / 0.565;

fn yellow() -> Hsla {
    Hsla { h: 1. / 6., s: 1., l: 0.5, a: 1. }
}

fn backdrop() -> Quad {
    Quad { bounds: full(), content_mask: ContentMask { bounds: full() }, background: yellow().into(), ..Default::default() }
}

/// 黄底上 squircle 白底的覆盖率：蓝通道 = 255 × 覆盖率
fn quad_coverage() -> RgbaImage {
    let mut scene = Scene::default();
    scene.insert_primitive(backdrop());
    scene.insert_primitive(Quad {
        bounds: full(),
        content_mask: ContentMask { bounds: full() },
        background: white().into(),
        corner_radii: Corners::all(px(CARD_CSS)),
        corner_shape: 2.,
        ..Default::default()
    });
    render(&mut scene)
}

/// 黄底上饱和度 0 的模糊：糊开的仍是匀黄，去色成灰（亮度 0.9278），蓝通道 = 237 × 覆盖率
fn blur_coverage(corner_shape: f32) -> RgbaImage {
    let mut scene = Scene::default();
    scene.insert_primitive(backdrop());
    scene.insert_primitive(BackdropBlur {
        blur_radius: px(4.),
        bounds: full(),
        content_mask: ContentMask { bounds: full() },
        corner_radii: Corners::all(px(CARD_CSS)),
        saturation: 0.,
        corner_shape,
        ..Default::default()
    });
    render(&mut scene)
}

#[test]
fn blur_takes_the_quad_corner() {
    let quad = quad_coverage();
    let blur = blur_coverage(2.);
    let arc = blur_coverage(0.);
    let inside = blur.get_pixel(32, 32).0[2] as f32;
    assert!(inside > 220., "the blur covers the middle, got {inside}");
    let cov = |image: &RgbaImage, x, y, full: f32| image.get_pixel(x, y).0[2] as f32 / full;
    let mut worst = 0f32;
    for y in 0..64 {
        for x in 0..64 {
            worst = worst.max((cov(&blur, x, y, inside) - cov(&quad, x, y, 255.)).abs());
        }
    }
    assert!(worst < 0.03, "blur and squircle fill share one coverage, worst gap {worst}");
    // 圆弧的模糊在 squircle 的角里缺一块：形不同，测得出来
    let (sq, round) = (cov(&blur, 6, 6, inside), cov(&arc, 6, 6, inside));
    assert!(sq > 0.8 && round < 0.3, "the arc blur misses the squircle corner, got {sq} / {round}");
}

/// 卡（黑底上的白 squircle）与贴着它左内沿的子底（左上、左下两角取 r）各自的覆盖率
fn card_and_child(r: f32) -> (RgbaImage, RgbaImage) {
    let solo = |quad: Quad| {
        let mut scene = Scene::default();
        scene.insert_primitive(Quad { bounds: full(), content_mask: ContentMask { bounds: full() }, background: black().into(), ..Default::default() });
        scene.insert_primitive(quad);
        render(&mut scene)
    };
    let card = Quad {
        bounds: full(),
        content_mask: ContentMask { bounds: full() },
        background: white().into(),
        corner_radii: Corners::all(px(CARD_CSS)),
        corner_shape: 2.,
        ..Default::default()
    };
    // 子底在 1 点发丝线以内，铺左半边：设置窗的左栏
    let child = Quad {
        bounds: Bounds { origin: point(px(1.), px(1.)), size: size(px(30.), px(62.)) },
        content_mask: ContentMask { bounds: full() },
        background: white().into(),
        corner_radii: Corners { top_left: px(r), bottom_left: px(r), ..Default::default() },
        corner_shape: 2.,
        ..Default::default()
    };
    (solo(card), solo(child))
}

#[test]
fn square_child_pokes_out_of_the_card() {
    let (card, child) = card_and_child(0.);
    let (c, k) = (card.get_pixel(1, 1).0[0], child.get_pixel(1, 1).0[0]);
    assert!(c < 30 && k == 255, "a square child paints the corner the card leaves empty, got card {c} / child {k}");
}

#[test]
fn concentric_child_stays_inside_the_card() {
    let (card, child) = card_and_child(INNER_CSS);
    for y in 0..64 {
        for x in 0..64 {
            let (c, k) = (card.get_pixel(x, y).0[0], child.get_pixel(x, y).0[0]);
            assert!(k <= c.saturating_add(1), "child pokes out of the card at ({x}, {y}): card {c} / child {k}");
        }
    }
}

// ─── [bees] 圆角内容遮罩：卡把内容裁进自己的 squircle ─────────────────────

fn card_mask() -> gpui::CornerMask<ScaledPixels> {
    gpui::CornerMask { bounds: full(), corner_radii: Corners::all(px(CARD_CSS)), corner_shape: 2. }
}

/// 黑底上一块直角白底，铺满整卡，带 mask
fn masked_square(mask: gpui::CornerMask<ScaledPixels>) -> RgbaImage {
    let mut scene = Scene::default();
    scene.insert_primitive(Quad { bounds: full(), content_mask: ContentMask { bounds: full() }, background: black().into(), ..Default::default() });
    scene.insert_primitive(Quad {
        bounds: full(),
        content_mask: ContentMask { bounds: full() },
        background: white().into(),
        corner_mask: mask,
        ..Default::default()
    });
    render(&mut scene)
}

#[test]
fn corner_mask_clips_a_square_child_to_the_card() {
    // 直角子底裹进卡的遮罩：与卡自己的 squircle 底逐像素同覆盖率（同一个 SDF、同一道抗锯齿）
    let (card, _) = card_and_child(0.);
    let clipped = masked_square(card_mask());
    for y in 0..64 {
        for x in 0..64 {
            let (c, k) = (card.get_pixel(x, y).0[0] as i32, clipped.get_pixel(x, y).0[0] as i32);
            assert!((c - k).abs() <= 1, "masked child differs from the card at ({x}, {y}): card {c} / child {k}");
        }
    }
    assert!(clipped.get_pixel(1, 1).0[0] < 30, "the card corner stays empty");
}

#[test]
fn zero_radius_mask_is_a_no_op() {
    let plain = masked_square(gpui::CornerMask::default());
    assert_eq!(plain.get_pixel(0, 0).0[0], 255);
    assert_eq!(plain.get_pixel(63, 63).0[0], 255);
}

#[test]
fn corner_mask_clips_shadows_and_blurs() {
    // 实心影与模糊同样认遮罩：角外不着色
    let mut scene = Scene::default();
    scene.insert_primitive(Quad { bounds: full(), content_mask: ContentMask { bounds: full() }, background: black().into(), ..Default::default() });
    scene.insert_primitive(Shadow {
        order: 0,
        blur_radius: px(0.),
        inset: 0,
        bounds: full(),
        content_mask: ContentMask { bounds: full() },
        corner_radii: Corners::default(),
        color: white(),
        element_bounds: full(),
        element_corner_radii: Corners::default(),
        corner_shape: 1.,
        corner_mask: card_mask(),
    });
    let shadow = render(&mut scene);
    assert!(shadow.get_pixel(1, 1).0[0] < 30 && shadow.get_pixel(32, 32).0[0] > 250);

    let mut scene = Scene::default();
    scene.insert_primitive(backdrop());
    scene.insert_primitive(BackdropBlur {
        blur_radius: px(4.),
        bounds: full(),
        content_mask: ContentMask { bounds: full() },
        saturation: 0.,
        corner_mask: card_mask(),
        ..Default::default()
    });
    let blur = render(&mut scene);
    // 角外留着黄底（蓝通道 0），角内是去色的灰
    assert!(blur.get_pixel(1, 1).0[2] < 30 && blur.get_pixel(32, 32).0[2] > 220);
}
