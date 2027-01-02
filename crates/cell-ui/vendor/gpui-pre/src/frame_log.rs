//! [INPUT]: 依赖环境变量 BEES_FRAME_LOG 给的日志路径；Window 的 rendered_frame.scene（图元与批次）、gpu_specs、视口与缩放。
//! [OUTPUT]: 提供 FrameLog（from_env、tick、frame、present_only）：[bees] 每个窗口每秒追加一行帧时间账。
//! [POS]: 帧调度的旁听者。window.rs 的 on_request_frame 在三平台共用的一条路上调它；变量不设即 None，逐帧只多一次判空，零分配零计时。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md
//!
//! 一行的字段（毫秒）：
//!   span       本行覆盖的时长（空闲时平台不要帧，跨度会长于 1 秒）
//!   ticks      平台递来的帧请求数（Windows 是每个 vsync 一次）
//!   frames     重建了场景的帧数；present_only 只重画未变场景的次数
//!   interval   相邻两次重建帧的间隔 avg/p95/max
//!   build      场景构建（布局、预绘、绘制）avg/p95/max
//!   present    渲染器编码加呈现 avg/p95/max；GPU 积压时这一项变长
//!   峰值计数    本秒内单帧的最大图元数与批次数（path_batches 每批一次全窗 MSAA 清与解析）

use std::{
    fs::File,
    io::Write,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use crate::{PrimitiveBatch, Scene, Window};

/// 进程级的日志文件：变量没设、路径打不开都是 None，此后整场不再问
static SINK: LazyLock<Option<Mutex<File>>> = LazyLock::new(|| {
    let path = std::env::var_os("BEES_FRAME_LOG").filter(|p| !p.is_empty())?;
    match std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        Ok(file) => Some(Mutex::new(file)),
        Err(err) => {
            log::warn!("BEES_FRAME_LOG {path:?} 打不开：{err}");
            None
        }
    }
});

/// 进程起点：各窗口的行用同一把尺
static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

/// 一帧里各类图元与批次的数目
#[derive(Default, Clone, Copy)]
struct Counts {
    quads: usize,
    shadows: usize,
    paths: usize,
    underlines: usize,
    mono: usize,
    subpixel: usize,
    poly: usize,
    surfaces: usize,
    blurs: usize,
    meshes: usize,
    particles: usize,
    batches: usize,
    path_batches: usize,
}

impl Counts {
    fn of(scene: &Scene) -> Self {
        let (mut batches, mut path_batches) = (0, 0);
        for batch in scene.batches() {
            batches += 1;
            if matches!(batch, PrimitiveBatch::Paths(_)) {
                path_batches += 1;
            }
        }
        Self {
            quads: scene.quads.len(),
            shadows: scene.shadows.len(),
            paths: scene.paths.len(),
            underlines: scene.underlines.len(),
            mono: scene.monochrome_sprites.len(),
            subpixel: scene.subpixel_sprites.len(),
            poly: scene.polychrome_sprites.len(),
            surfaces: scene.surfaces.len(),
            blurs: scene.backdrop_blurs.len(),
            meshes: scene.meshes.len(),
            particles: scene.particles.len(),
            batches,
            path_batches,
        }
    }

    /// 逐项取大：一行报本秒最重的那一帧量级
    fn max(self, o: Self) -> Self {
        Self {
            quads: self.quads.max(o.quads),
            shadows: self.shadows.max(o.shadows),
            paths: self.paths.max(o.paths),
            underlines: self.underlines.max(o.underlines),
            mono: self.mono.max(o.mono),
            subpixel: self.subpixel.max(o.subpixel),
            poly: self.poly.max(o.poly),
            surfaces: self.surfaces.max(o.surfaces),
            blurs: self.blurs.max(o.blurs),
            meshes: self.meshes.max(o.meshes),
            particles: self.particles.max(o.particles),
            batches: self.batches.max(o.batches),
            path_batches: self.path_batches.max(o.path_batches),
        }
    }
}

/// 一个窗口的帧账：攒满一秒落一行
pub(crate) struct FrameLog {
    window: u64,
    headed: bool,
    since: Instant,
    ticks: u32,
    present_only: u32,
    last_frame: Option<Instant>,
    interval: Vec<f32>,
    build: Vec<f32>,
    present: Vec<f32>,
    peak: Counts,
}

impl FrameLog {
    /// BEES_FRAME_LOG 没设即 None：调用方的 Option 判空就是全部开销
    pub(crate) fn from_env(window: u64) -> Option<Self> {
        SINK.as_ref()?;
        Some(Self {
            window,
            headed: false,
            since: Instant::now(),
            ticks: 0,
            present_only: 0,
            last_frame: None,
            interval: Vec::with_capacity(256),
            build: Vec::with_capacity(256),
            present: Vec::with_capacity(256),
            peak: Counts::default(),
        })
    }

    /// 平台递来一次帧请求；跨过一秒即落一行
    pub(crate) fn tick(&mut self) {
        self.ticks += 1;
        if self.since.elapsed() >= Duration::from_secs(1) {
            self.flush();
        }
    }

    /// 一次重建场景的帧：build 是 Window::draw，present 是 Window::present
    pub(crate) fn frame(&mut self, build: Duration, present: Duration, window: &Window) {
        if !self.headed {
            self.headed = true;
            self.header(window);
        }
        let now = Instant::now();
        if let Some(last) = self.last_frame.replace(now) {
            self.interval.push(ms(now - last));
        }
        self.build.push(ms(build));
        self.present.push(ms(present));
        self.peak = self.peak.max(Counts::of(&window.rendered_frame.scene));
    }

    /// 场景没变、只重画一遍的呈现
    pub(crate) fn present_only(&mut self) {
        self.present_only += 1;
    }

    /// 首帧前的一行：平台、显卡与窗口尺寸，读日志的人先知道是哪台机器上的数
    fn header(&self, window: &Window) {
        let gpu = window.gpu_specs().map_or_else(
            || "unknown".to_string(),
            |g| format!("{} | {} | {} | software={}", g.device_name, g.driver_name, g.driver_info, g.is_software_emulated),
        );
        let size = window.viewport_size();
        let scale = window.scale_factor();
        write_line(&format!(
            "# bees-frame-log v1 os={} win={} gpu=[{gpu}] scale={scale} viewport={}x{}pt ({}x{}px)",
            std::env::consts::OS,
            self.window,
            f32::from(size.width),
            f32::from(size.height),
            (f32::from(size.width) * scale).round(),
            (f32::from(size.height) * scale).round(),
        ));
    }

    fn flush(&mut self) {
        let span = self.since.elapsed();
        let c = self.peak;
        write_line(&format!(
            "t={:.2}s win={} span={:.2}s ticks={} frames={} present_only={} interval={} build={} present={} \
             | quads={} shadows={} paths={} underlines={} mono={} subpixel={} poly={} surfaces={} blurs={} meshes={} particles={} batches={} path_batches={}",
            EPOCH.elapsed().as_secs_f32(),
            self.window,
            span.as_secs_f32(),
            self.ticks,
            self.build.len(),
            self.present_only,
            stats(&mut self.interval),
            stats(&mut self.build),
            stats(&mut self.present),
            c.quads,
            c.shadows,
            c.paths,
            c.underlines,
            c.mono,
            c.subpixel,
            c.poly,
            c.surfaces,
            c.blurs,
            c.meshes,
            c.particles,
            c.batches,
            c.path_batches,
        ));
        self.since = Instant::now();
        self.ticks = 0;
        self.present_only = 0;
        self.interval.clear();
        self.build.clear();
        self.present.clear();
        self.peak = Counts::default();
    }
}

fn ms(d: Duration) -> f32 {
    d.as_secs_f32() * 1000.
}

/// avg/p95/max，样本为空写 -
fn stats(samples: &mut [f32]) -> String {
    if samples.is_empty() {
        return "-".into();
    }
    samples.sort_by(f32::total_cmp);
    let avg = samples.iter().sum::<f32>() / samples.len() as f32;
    let p95 = samples[((samples.len() - 1) as f32 * 0.95).round() as usize];
    let max = samples[samples.len() - 1];
    format!("{avg:.2}/{p95:.2}/{max:.2}")
}

fn write_line(line: &str) {
    if let Some(sink) = SINK.as_ref()
        && let Ok(mut file) = sink.lock()
    {
        let _ = writeln!(file, "{line}");
    }
}
