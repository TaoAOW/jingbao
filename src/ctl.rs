//! 运行时控制状态（暂停、倍速、统计）。

use bevy::prelude::*;

use crate::engine::StepStats;
use crate::rng::Rng;

#[derive(Resource)]
pub struct SimCtl {
    pub paused: bool,
    /// 每个固定 tick 连续推进几步（倍速）。
    pub steps_per_tick: u32,
    /// 每隔几个 tick 扫一次反应。
    pub reaction_interval: u32,
    pub rng: Rng,
    pub tick: u64,
    pub stats: StepStats,
    /// 累计统计。反应是按 `reaction_interval` 隔 tick 扫的，
    /// 只看最近一步的瞬时值会经常读到 0，所以 HUD 显示累计量。
    pub moved_total: u64,
    pub reacted_total: u64,
    pub py_called: usize,
    pub py_skipped: usize,
    pub py_errors: usize,
    /// 单步平均耗时（微秒）。
    pub step_us: f64,
    pub reloads: u32,
}

impl SimCtl {
    pub fn new(seed: u64, steps_per_tick: u32, reaction_interval: u32) -> Self {
        Self {
            paused: false,
            steps_per_tick: steps_per_tick.max(1),
            reaction_interval: reaction_interval.max(1),
            rng: Rng::new(seed),
            tick: 0,
            stats: StepStats::default(),
            moved_total: 0,
            reacted_total: 0,
            py_called: 0,
            py_skipped: 0,
            py_errors: 0,
            step_us: 0.0,
            reloads: 0,
        }
    }

    #[inline]
    pub fn should_run_reactions(&self) -> bool {
        self.reaction_interval <= 1 || (self.tick % self.reaction_interval as u64) == 0
    }
}
