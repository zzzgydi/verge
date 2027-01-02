//! [INPUT]: 依赖 [cell] [INPUT]: CoreVideo NV12 格式与矩阵附件、逻辑圆角和 UV 仿射。
//! [OUTPUT]: 提供 VideoSurfaceOptions（帧与原生视频底层透孔共用的圆角、透明度、UV）与设备无关的 YCbCr→RGB 系数。
//! [POS]: 系统播放器到 GPUI的绘制契约。SDR 帧保持 CVPixelBuffer 不拷贝，HDR、EDR 交给窗口下方的系统视频层，渲染器不做 tone mapping。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use crate::{Corners, Pixels};

/// [cell] 视频帧的呈现选项，UV 为显示坐标到缓冲区坐标（包含 cover 裁切、旋转与镜像）。
#[derive(Clone, Copy, Debug)]
pub struct VideoSurfaceOptions {
    /// 四角逻辑半径；绘制时夹在盒高宽的一半以内。
    pub corner_radii: Corners<Pixels>,
    /// 额外透明度，与当前元素透明度相乘。
    pub opacity: f32,
    /// [a,b,c,d,tx,ty]：u'=a*u+c*v+tx，v'=b*u+d*v+ty。
    pub uv_transform: [f32; 6],
}

impl Default for VideoSurfaceOptions {
    fn default() -> Self {
        Self { corner_radii: Corners::all(Pixels::ZERO), opacity: 1., uv_transform: [1., 0., 0., 1., 0., 0.] }
    }
}

/// 返回 RGB 三行仿射系数，作用在 [Y, Cb, Cr, 1]；NV12 中性 Cb/Cr 的编码值为128。
#[cfg(any(target_os = "macos", test))]
fn yuv_rows(kr: f32, kb: f32, limited: bool) -> [[f32; 4]; 3] {
    let kg = 1. - kr - kb;
    let (ys, yo, cs) = if limited { (255. / 219., 16. / 255., 255. / 224.) } else { (1., 0., 1.) };
    let co = 128. / 255.;
    let rc = 2. * (1. - kr) * cs;
    let bc = 2. * (1. - kb) * cs;
    let gc = -2. * kb * (1. - kb) / kg * cs;
    let gr = -2. * kr * (1. - kr) / kg * cs;
    [[ys, 0., rc, -ys * yo - rc * co], [ys, gc, gr, -ys * yo - (gc + gr) * co], [ys, bc, 0., -ys * yo - bc * co]]
}

/// 按实际格式选 full/video range，按附件选601/709/2020 NCL；附件缺失或未知时沿用601回退，不猜HD=709。
#[cfg(target_os = "macos")]
pub(crate) fn video_yuv_rows(buffer: &core_video::pixel_buffer::CVPixelBuffer) -> [[f32; 4]; 3] {
    use core_foundation::string::CFString;
    use core_video::{buffer::TCVBuffer, image_buffer::{CVImageBufferKeys, CVImageBufferYCbCrMatrix as Matrix}, pixel_buffer::kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange};
    let matrix = buffer.as_buffer().get_attachment(&CVImageBufferKeys::YCbCrMatrix.into(), None).and_then(|v| v.downcast::<CFString>());
    let (kr, kb) = match matrix {
        Some(m) if m == CFString::from(Matrix::ITU_R_709_2) => (0.2126, 0.0722),
        Some(m) if m == CFString::from(Matrix::ITU_R_2020) => (0.2627, 0.0593),
        Some(m) if m == CFString::from(Matrix::SMPTE_240M_1995) => (0.212, 0.087),
        _ => (0.299, 0.114),
    };
    yuv_rows(kr, kb, buffer.get_pixel_format() == kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rgb(rows: [[f32; 4]; 3], yuv: [f32; 3]) -> [f32; 3] {
        rows.map(|r| r[0] * yuv[0] + r[1] * yuv[1] + r[2] * yuv[2] + r[3])
    }
    #[test]
    fn legal_black_and_white_are_neutral_for_all_matrices() {
        for (kr,kb) in [(0.299,0.114),(0.2126,0.0722),(0.2627,0.0593)] {
            for limited in [false,true] {
                let (black,white) = if limited {(16./255.,235./255.)} else {(0.,1.)};
                let rows = yuv_rows(kr,kb,limited);
                assert!(rgb(rows,[black,128./255.,128./255.]).iter().all(|x| x.abs() < 1e-5));
                assert!(rgb(rows,[white,128./255.,128./255.]).iter().all(|x| (x-1.).abs() < 1e-5));
            }
        }
    }
    #[test]
    fn colour_primaries_follow_each_matrix_not_a_fixed_601() {
        for (kr,kb) in [(0.299,0.114),(0.2126,0.0722),(0.2627,0.0593)] {
            for limited in [false,true] {
                let ys = if limited {219./255.} else {1.};
                let yo = if limited {16./255.} else {0.};
                let cs = if limited {224./255.} else {1.};
                let red = [kr*ys+yo,128./255.-kr/(2.*(1.-kb))*cs,128./255.+0.5*cs];
                let decoded = rgb(yuv_rows(kr,kb,limited), red);
                for (actual,expected) in decoded.into_iter().zip([1.,0.,0.]) { assert!((actual-expected).abs() < 1e-5); }
            }
        }
    }
}
