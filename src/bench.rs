//! 使用当前地图和材质的无窗口 CPU 基准。固定步数、镜头和动画时间，便于比较结果。
use crate::engine::{sim, SharedWorld};
use crate::light::LightField;
use crate::look::Look;
use crate::render::{paint_cells, GlowBuf, Viewport};
use crate::script::{bindings, ScriptRuntime};
use pyo3::prelude::*;
use std::time::Instant;

fn measure(name: &str, samples: usize, mut f: impl FnMut(usize)) {
    let mut times = Vec::with_capacity(samples);
    for i in 0..samples {
        let t = Instant::now();
        f(i);
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_unstable_by(f64::total_cmp);
    println!(
        "{name:18} n={samples:3} mean={:.3} median={:.3} p95={:.3} max={:.3} ms",
        times.iter().sum::<f64>() / samples as f64,
        times[samples / 2],
        times[(samples * 95).div_ceil(100) - 1],
        times[samples - 1]
    );
}

fn checksum(bytes: impl Iterator<Item = u8>) -> u64 {
    bytes.fold(0xcbf29ce484222325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    })
}

pub fn run(rt: &ScriptRuntime, look: &Look) -> PyResult<()> {
    let cfg = &rt.config;
    let world = SharedWorld::new(cfg.grid_w, cfg.grid_h);
    world.lock().mats = rt.mats.clone();
    println!(
        "CPU benchmark {}x{} seed={} look={}",
        cfg.grid_w, cfg.grid_h, cfg.seed, look.name
    );
    // 走和 terrain_tick 相同的分片路径。读文件和启动解释器不计时。
    Python::attach(|py| -> PyResult<()> {
        let terrain = py.import("terraingen")?;
        let rows = terrain.call_method0("load")?.get_item(0)?;
        if rows.is_none() || rows.len()? != cfg.grid_h || rows.get_item(0)?.len()? != cfg.grid_w {
            return Err(pyo3::exceptions::PyValueError::new_err(
                "地图与世界尺寸不符",
            ));
        }
        let w = bindings::make_world(py, &world)?;
        let t = Instant::now();
        let mut peak = 0.0_f64;
        for y in (0..cfg.grid_h).step_by(6) {
            let start = Instant::now();
            terrain.call_method1("paint_rows", (&w, &rows, y, (y + 5).min(cfg.grid_h - 1)))?;
            peak = peak.max(start.elapsed().as_secs_f64() * 1000.0);
        }
        println!(
            "terrain total={:.3} peak={peak:.3} ms",
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(())
    })?;
    let mut guard = world.lock();
    let grid = &mut guard.grid;
    let defs = rt.mats.defs();
    let mut ctl = crate::SimCtl::new(cfg.seed, 1, cfg.reaction_interval);
    let mut requests = Vec::new();
    let mut step = |_| {
        requests.clear();
        let reactions = ctl.should_run_reactions();
        let s = sim::step(
            grid,
            defs,
            &rt.reactions,
            &rt.slots,
            &mut ctl.rng,
            &mut requests,
            cfg.max_requests_per_step,
            reactions,
        );
        ctl.tick += 1;
        ctl.moved_total += s.moved;
        ctl.reacted_total += s.reacted;
    };
    measure("sim first", 20, &mut step);
    measure("sim next", 120, &mut step);
    println!(
        "grid={:016x} moved={} reacted={}",
        checksum(
            grid.cells
                .iter()
                .chain(&grid.life)
                .flat_map(|v| v.to_le_bytes())
        ),
        ctl.moved_total,
        ctl.reacted_total
    );
    let mut light = LightField::default();
    let mut glow = GlowBuf::default();
    let mut view = Viewport::default();
    let mut data = vec![0; view.w * view.h * 4];
    let center = grid.w.saturating_sub(view.w) / 2;
    let mut paint = |x: usize, y: usize| {
        view.x = x as f32;
        view.y = y as f32;
        paint_cells(
            grid, defs, look, &view, &mut data, &mut glow, &mut light, 1.25, y as i32,
        );
        std::hint::black_box(&data);
    };
    paint(center, 64);
    measure("fixed surface", 60, |_| paint(center, 64));
    measure("pan surface", 60, |i| paint(center + i + 1, 64));
    measure("pan cave", 60, |i| paint(center + i, grid.h / 2));
    println!("frame={:016x}", checksum(data.into_iter()));
    Ok(())
}
