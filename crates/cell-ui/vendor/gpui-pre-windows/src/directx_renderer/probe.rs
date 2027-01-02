//! [INPUT]: 依赖环境变量 BEES_PERF（日志文件）与 BEES_PERF_NOBLUR（A/B）；gpui 的 PrimitiveBatch；windows 的 D3D11 时间戳查询
//! [OUTPUT]: 提供 on、skip_blur、batch、frame 与 GpuTimer（begin、end、wait）
//! [POS]: [bees] DirectX 渲染器的性能探针，gpui-pre-apple 的 metal_renderer.rs 末尾 mod probe 的同构移植，与 app 的 game/perf.rs 写同一个文件。
//!        每两秒追加一行：帧数、每帧的 GPU 耗时（均值与最大）、三角网批与枚数、路径批、模糊枚数。
//!        GPU 耗时取时间戳查询夹住的一帧：render 前打一个、Present 前打一个，Present 后等结果，同 Metal 的 wait_until_completed，量时帧率会掉一点。
//!        模糊只记枚数：DirectX 逐枚取样，没有 Metal 的编组，行尾写 groups 0。不设 BEES_PERF 即一次环境读取之后零开销。
//! [PROTOCOL]: 变更时更新此头部，然后检查 AGENTS.md

use gpui::PrimitiveBatch;
use std::cell::RefCell;
use std::io::Write as _;
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::{
    Foundation::S_FALSE,
    Graphics::Direct3D11::{
        D3D11_QUERY_DATA_TIMESTAMP_DISJOINT, D3D11_QUERY_DESC, D3D11_QUERY_TIMESTAMP, D3D11_QUERY_TIMESTAMP_DISJOINT, ID3D11Device,
        ID3D11DeviceContext, ID3D11Query,
    },
};

#[derive(Default)]
struct Tally {
    frames: u32,
    mesh_batches: u32,
    meshes: u32,
    path_batches: u32,
    blurs: u32,
    max_mesh_batches: u32,
    this_mesh_batches: u32,
    gpu: Duration,
    gpu_max: Duration,
}

thread_local! {
    static STATE: RefCell<Option<(Instant, Tally)>> = const { RefCell::new(None) };
    static PATH: Option<std::path::PathBuf> = std::env::var_os("BEES_PERF").map(Into::into);
}

pub(super) fn on() -> bool {
    PATH.with(|p| p.is_some())
}

/// A/B：BEES_PERF_NOBLUR 在场即跳过全部 backdrop 模糊，量它们占多少
pub(super) fn skip_blur() -> bool {
    thread_local! { static SKIP: bool = std::env::var_os("BEES_PERF_NOBLUR").is_some(); }
    SKIP.with(|s| *s)
}

fn gpu(took: Duration) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let (_, t) = s.get_or_insert_with(|| (Instant::now(), Tally::default()));
        t.gpu += took;
        t.gpu_max = t.gpu_max.max(took);
    });
}

pub(super) fn batch(batch: &PrimitiveBatch) {
    if !on() {
        return;
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let (_, t) = s.get_or_insert_with(|| (Instant::now(), Tally::default()));
        match batch {
            PrimitiveBatch::Meshes(r) => {
                t.mesh_batches += 1;
                t.this_mesh_batches += 1;
                t.meshes += r.len() as u32;
            }
            PrimitiveBatch::Paths(_) => t.path_batches += 1,
            PrimitiveBatch::BackdropBlurs(r) => t.blurs += r.len() as u32,
            _ => {}
        }
    });
}

pub(super) fn frame() {
    let Some(path) = PATH.with(|p| p.clone()) else { return };
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let (start, t) = s.get_or_insert_with(|| (Instant::now(), Tally::default()));
        t.frames += 1;
        t.max_mesh_batches = t.max_mesh_batches.max(t.this_mesh_batches);
        t.this_mesh_batches = 0;
        let secs = start.elapsed().as_secs_f32();
        if secs >= 2.0 {
            let f = t.frames.max(1) as f32;
            // 与 Metal 的行同一组字段，读法相同；DirectX 没有模糊编组，groups 恒 0
            let line = format!(
                "gpu fps {:.1} · gpu {:.2}ms max {:.2}ms · mesh batches/frame {:.1} (max {}) · meshes/frame {:.1} · path batches/frame {:.1} · blurs/frame {:.1} in 0 groups · directx\n",
                t.frames as f32 / secs,
                t.gpu.as_secs_f32() * 1000.0 / f,
                t.gpu_max.as_secs_f32() * 1000.0,
                t.mesh_batches as f32 / f,
                t.max_mesh_batches,
                t.meshes as f32 / f,
                t.path_batches as f32 / f,
                t.blurs as f32 / f,
            );
            if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                let _ = file.write_all(line.as_bytes());
            }
            *s = Some((Instant::now(), Tally::default()));
        }
    });
}

/// 一帧的 GPU 计时：一对时间戳夹在一个 disjoint 查询里。只在 BEES_PERF 设了时建，每帧现建三个查询对象
pub(super) struct GpuTimer {
    disjoint: ID3D11Query,
    start: ID3D11Query,
    end: ID3D11Query,
}

impl GpuTimer {
    /// render 之前调：BEES_PERF 没设或查询建不成即 None
    pub(super) fn begin(device: &ID3D11Device, context: &ID3D11DeviceContext) -> Option<Self> {
        if !on() {
            return None;
        }
        let query = |kind| -> Option<ID3D11Query> {
            let desc = D3D11_QUERY_DESC { Query: kind, ..Default::default() };
            let mut out = None;
            unsafe { device.CreateQuery(&desc, Some(&mut out)) }.ok()?;
            out
        };
        let timer = Self { disjoint: query(D3D11_QUERY_TIMESTAMP_DISJOINT)?, start: query(D3D11_QUERY_TIMESTAMP)?, end: query(D3D11_QUERY_TIMESTAMP)? };
        unsafe {
            context.Begin(&timer.disjoint);
            context.End(&timer.start);
        }
        Some(timer)
    }

    /// Present 之前调：打下这一帧最后一个时间戳
    pub(super) fn end(&self, context: &ID3D11DeviceContext) {
        unsafe {
            context.End(&self.end);
            context.End(&self.disjoint);
        }
    }

    /// Present 之后调：等 GPU 交卷，把这一帧的 GPU 耗时记进账。时钟跳变（disjoint）的帧不记
    pub(super) fn wait(self, context: &ID3D11DeviceContext) {
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut disjoint = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
        if !poll(context, &self.disjoint, &mut disjoint as *mut _ as *mut std::ffi::c_void, std::mem::size_of_val(&disjoint), deadline)
            || disjoint.Disjoint.as_bool()
            || disjoint.Frequency == 0
        {
            return;
        }
        let (mut start, mut end) = (0u64, 0u64);
        if !poll(context, &self.start, &mut start as *mut u64 as *mut std::ffi::c_void, 8, deadline)
            || !poll(context, &self.end, &mut end as *mut u64 as *mut std::ffi::c_void, 8, deadline)
        {
            return;
        }
        let ticks = end.saturating_sub(start);
        gpu(Duration::from_secs_f64(ticks as f64 / disjoint.Frequency as f64));
    }
}

/// 自旋取查询结果：S_FALSE 是还没好；别的失败（设备丢失）或超过 deadline 即放弃
fn poll(context: &ID3D11DeviceContext, query: &ID3D11Query, data: *mut std::ffi::c_void, size: usize, deadline: Instant) -> bool {
    loop {
        // windows-rs 的 GetData 包成 Result，S_FALSE 也算 Ok，分不出「还没好」：经虚表直取 HRESULT
        let hr = unsafe { (Interface::vtable(context).GetData)(Interface::as_raw(context), Interface::as_raw(query), data, size as u32, 0) };
        if hr != S_FALSE {
            return hr.is_ok();
        }
        if Instant::now() > deadline {
            return false;
        }
        std::thread::yield_now();
    }
}
