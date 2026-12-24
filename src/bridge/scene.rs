//! 练习场：把「折水成桥」的地形铺进网格。
//!
//! 这里只做三件事：铺地形、给角色找落脚点、把真实网格包成 [`Cells`]。
//! 它**不推进时钟、不结算请求** —— 那些在 `lab` / `wire` / `run` 里。
//!
//! 拓扑（局部坐标，x 向右、y 向下，任务书 2）：
//!
//! ```text
//!        x=-2        0   1        5..8        12  13         15
//!   y=-9                    [主角 4×9 站在左岸]
//!   y=-2                    (印座覆盖层)
//!   y=-1                      ▓▓▓▓▓▓▓▓  ← 中央岩石
//!   y= 0   ▓▓▓░░░░░░░░░░░▓▓▓▓▓▓▓▓░░░░▓▓▓   桥面候选 x=1..12
//!   y= 2   井水(左)                              井水(右)
//!   y= 5    ┌────────┐   ← 6×6 空心银线环，缺口 (6,5)
//!   y=10    └───●────┘   ← ● 取样点 (9,10)
//!   y=16   ▓▓▓▓▓▓▓▓▓▓▓▓▓   ← 下方接人平台
//! ```

use crate::engine::{Grid, MaterialDef, MaterialId};

use super::lab::{Cells, LabParams, MatSet, Side, RING_GAP, RING_SIZE, RING_X, RING_Y};
use super::wire;

/// 两岸石头往上下各铺多少格（够围住井和接人平台）。
const BANK_X_MIN: i32 = -26;
const BANK_X_MAX: i32 = 40;
const BANK_Y_MAX: i32 = 26;
/// 井深（格）。
const WELL_DEPTH: i32 = 6;
/// 下方接人平台的高度（局部 y）。
const CATCH_Y: i32 = 16;
/// 主角出生点（局部，精灵左上角；身体 4×9，脚刚好落在 y=−1）。
pub const HERO_SPAWN_LOCAL: (i32, i32) = (-8, -9);

/// 印座在覆盖层上的位置（局部）。**不占桥面、不占人物净空**。
pub fn seat_local(side: Side) -> (i32, i32) {
    match side {
        Side::Left => (0, -2),
        Side::Right => (13, -2),
    }
}

/// 铺一局的地形。**纯写入**：不认识时钟、不认识账本。
pub fn build(cells: &mut impl Cells, mats: &MatSet, p: &LabParams) {
    let (ox, oy) = p.origin;

    // ---- 两岸石头（x ≤ 0 与 x ≥ 13，y ≥ 0）----
    for lx in BANK_X_MIN..=BANK_X_MAX {
        if lx > 0 && lx < 13 {
            continue;
        }
        for ly in 0..=BANK_Y_MAX {
            cells.set(ox + lx, oy + ly, mats.stone);
        }
    }

    // ---- 两口水井：单格宽水柱，四周石头，从顶向下依次取走 ----
    for i in 0..WELL_DEPTH {
        cells.set(ox - 2, oy + 2 + i, mats.water);
        cells.set(ox + 15, oy + 2 + i, mats.water);
    }

    // ---- 中央岩石 ----
    let ((rx0, ry0), (rx1, ry1)) = p.rock;
    for x in rx0..=rx1 {
        for y in ry0..=ry1 {
            cells.set(ox + x, oy + y, mats.stone);
        }
    }

    // ---- 时钟环：6×6 空心银线，缺口 (6,5) 空着 ----
    let gap = (ox + RING_GAP.0, oy + RING_GAP.1);
    for c in wire::ring_cells(ox + RING_X, oy + RING_Y, RING_SIZE, gap) {
        cells.set(c.0, c.1, mats.wire);
    }
    // 缺口本来就是空的；这里显式写一次，避免别的地形把它填上。
    cells.set(gap.0, gap.1, crate::engine::ID_VOID);

    // ---- 下方接人平台（掉下去有地方落，不至于一路穿到世界底）----
    for lx in 1..=12 {
        cells.set(ox + lx, oy + CATCH_Y, mats.stone);
    }
}

/// 主角出生点（世界坐标，精灵左上角）。
pub fn hero_spawn(p: &LabParams) -> (f32, f32) {
    (
        (p.origin.0 + HERO_SPAWN_LOCAL.0) as f32,
        (p.origin.1 + HERO_SPAWN_LOCAL.1) as f32,
    )
}

/// 把真实网格包成 [`Cells`]。
///
/// 写一律走 `Grid::set` —— 寿命、分区唤醒、空格计数、光照版本这些语义
/// 只有 `set` 会维护（任务书 3.2 第 3 条：「写入走 `Grid::set`」）。
pub struct LiveGrid<'a> {
    pub grid: &'a mut Grid,
    pub defs: &'a [MaterialDef],
}

impl Cells for LiveGrid<'_> {
    fn get(&self, x: i32, y: i32) -> Option<MaterialId> {
        if !self.grid.in_bounds(x as isize, y as isize) {
            return None;
        }
        Some(self.grid.get(x as usize, y as usize))
    }

    fn set(&mut self, x: i32, y: i32, id: MaterialId) {
        if !self.grid.in_bounds(x as isize, y as isize) {
            return;
        }
        self.grid.set(self.defs, x as usize, y as usize, id);
    }
}

/// 只读包装：给预览 / 覆盖层用（它们**不许**写世界）。
///
/// `set` 是空实现而不是 `unimplemented!()`：真正要挡住的不是「误调用」，
/// 而是「拿着 `&mut Grid` 就能顺手改一格」。类型上不给可变网格，
/// 预览改世界这件事就发生不了。
pub struct ReadGrid<'a> {
    pub grid: &'a Grid,
}

impl Cells for ReadGrid<'_> {
    fn get(&self, x: i32, y: i32) -> Option<MaterialId> {
        if !self.grid.in_bounds(x as isize, y as isize) {
            return None;
        }
        Some(self.grid.get(x as usize, y as usize))
    }

    fn set(&mut self, _x: i32, _y: i32, _id: MaterialId) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::wire::{ring_cells, Clock};

    fn mats() -> MatSet {
        MatSet {
            water: 2,
            ice: 3,
            stone: 1,
            wire: 4,
            spark: 5,
            tail: 6,
        }
    }

    #[test]
    fn terrain_has_banks_wells_rock_ring_and_platform() {
        let m = mats();
        let p = LabParams::default();
        let mut g = crate::bridge::lab::MemGrid::new(160, 96);
        build(&mut g, &m, &p);
        let at = |lx: i32, ly: i32| g.get(p.origin.0 + lx, p.origin.1 + ly);
        let empty = Some(crate::engine::ID_VOID);

        assert_eq!(at(0, 0), Some(m.stone), "左桥头是地面");
        assert_eq!(at(13, 0), Some(m.stone), "右桥头是地面");
        assert_eq!(at(3, 0), empty, "桥面候选区（x=3）是空的");
        assert_eq!(at(-2, 2), Some(m.water), "左井首滴");
        assert_eq!(at(-2, 7), Some(m.water), "左井末格");
        assert_eq!(at(-2, 8), Some(m.stone), "井底是石头，不是无底洞");
        assert_eq!(at(15, 2), Some(m.water), "右井首滴");
        assert_eq!(at(6, 0), Some(m.stone), "中央岩石从 y=−1 一直占到 y=2");
        assert_eq!(at(6, -1), Some(m.stone), "中央岩石顶");
        assert_eq!(at(6, 3), empty, "岩石只到 y=2");
        assert_eq!(at(6, 16), Some(m.stone), "接人平台");
        assert_eq!(at(RING_GAP.0, RING_GAP.1), empty, "缺口是空的");
        assert_eq!(ring_count(&g, &m, &p), 19, "未接通时 19 个导体");
        use super::super::lab::{RING_HEAD, RING_TAIL};
        assert_eq!(at(RING_HEAD.0, RING_HEAD.1), Some(m.wire));
        assert_eq!(at(RING_TAIL.0, RING_TAIL.1), Some(m.wire));
    }

    fn ring_count(g: &crate::bridge::lab::MemGrid, m: &MatSet, p: &LabParams) -> usize {
        let mut n = 0;
        let cells = ring_cells(
            p.origin.0 + RING_X,
            p.origin.1 + RING_Y,
            RING_SIZE,
            (p.origin.0 + RING_GAP.0, p.origin.1 + RING_GAP.1),
        );
        for c in cells {
            let v = g.get(c.0, c.1);
            if v == Some(m.wire) || v == Some(m.spark) || v == Some(m.tail) {
                n += 1;
            }
        }
        n
    }

    /// 铺出来的导体位置必须和 `Lab` 的时钟**完全一致**（否则时钟在一条
    /// 不存在的线上跑，而画面上看不出任何异常）。
    #[test]
    fn clock_cells_match_painted_wire() {
        let m = mats();
        let p = LabParams::default();
        let mut g = crate::bridge::lab::MemGrid::new(160, 96);
        build(&mut g, &m, &p);

        let clock = Clock::default_ring(); // 局部坐标版，只用来对形状
        let painted = ring_cells(
            p.origin.0 + RING_X,
            p.origin.1 + RING_Y,
            RING_SIZE,
            (p.origin.0 + RING_GAP.0, p.origin.1 + RING_GAP.1),
        );
        assert_eq!(painted.len(), clock.rules.cells.len());
        for c in &painted {
            let got = g.get(c.0, c.1);
            assert_eq!(got, Some(m.wire));
        }
    }

    #[test]
    fn hero_spawn_is_open_and_above_ground() {
        let m = mats();
        let p = LabParams::default();
        let mut g = crate::bridge::lab::MemGrid::new(160, 96);
        build(&mut g, &m, &p);
        let (sx, sy) = (HERO_SPAWN_LOCAL.0, HERO_SPAWN_LOCAL.1);
        for dy in 0..9 {
            for dx in 0..4 {
                let c = g.get(p.origin.0 + sx + dx, p.origin.1 + sy + dy);
                assert_eq!(
                    c,
                    Some(crate::engine::ID_VOID),
                    "出生点 ({dx},{dy}) 必须是空气"
                );
            }
        }
        assert_eq!(
            g.get(p.origin.0 + sx + 1, p.origin.1 + sy + 9),
            Some(m.stone),
            "脚下一格是地面"
        );
    }
}
