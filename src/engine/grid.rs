//! 像素网格（元胞自动机的「世界」）。
//!
//! 数据结构上就是几条平铺数组，`y * w + x` 线性索引：
//!
//! | 数组     | 类型            | 作用                                     |
//! |----------|-----------------|------------------------------------------|
//! | `cells`  | `Vec<MaterialId>` | 每格是什么元素（0 = 空气）             |
//! | `life`   | `Vec<u16>`        | 剩余寿命 / 燃烧倒计时                  |
//! | `stamp`  | `Vec<u32>`        | 本 tick 是否已被处理过（防一次更新里搬两次） |
//! | `noise`  | `Vec<i8>`         | 每格固定的明暗噪点，做出 Noita 的颗粒感 |
//!
//! 真正让性能站得住的是 **分块活跃度**：网格切成 16×16 的 chunk，
//! 只有「上一 tick 有东西动过」的 chunk 才会被遍历。既然沙堆静止之后
//! 不产生任何写入，它所在的 chunk 就会自动休眠——这正是 Noita 那类
//! 全屏像素模拟能跑满帧的关键。

use super::material::{MaterialDef, MaterialId, ID_VOID};

/// chunk 边长（格）。
pub const CHUNK: usize = 16;

#[derive(Debug)]
pub struct Grid {
    pub w: usize,
    pub h: usize,

    pub cells: Vec<MaterialId>,
    pub life: Vec<u16>,
    pub stamp: Vec<u32>,
    pub noise: Vec<i8>,

    /// 单调递增的步数，用作 `stamp` 的时间戳。
    pub tick: u32,

    pub chunks_x: usize,
    pub chunks_y: usize,
    /// 本 tick 要模拟的 chunk。
    active: Vec<bool>,
    /// 本 tick 被写入过的 chunk（下一 tick 的 `active`）。
    dirty: Vec<bool>,
    /// 物理唤醒和画面变化分开记录。寿命倒计时无需重算光照。
    revision: u64,
    changed: Vec<u64>,
    empty: usize,
}

impl Grid {
    pub fn new(w: usize, h: usize) -> Self {
        let w = w.max(CHUNK);
        let h = h.max(CHUNK);
        let n = w * h;
        let mut noise = vec![0i8; n];
        for y in 0..h {
            for x in 0..w {
                noise[y * w + x] = (hash2(x as u32, y as u32) & 0xFF) as u8 as i8;
            }
        }
        let chunks_x = w.div_ceil(CHUNK);
        let chunks_y = h.div_ceil(CHUNK);
        let mut grid = Self {
            w,
            h,
            cells: vec![ID_VOID; n],
            life: vec![0; n],
            stamp: vec![0; n],
            noise,
            tick: 0,
            chunks_x,
            chunks_y,
            active: vec![true; chunks_x * chunks_y],
            dirty: vec![false; chunks_x * chunks_y],
            revision: 0,
            changed: vec![0; chunks_x * chunks_y],
            empty: n,
        };
        grid.mark_all_active();
        grid
    }

    #[inline(always)]
    pub fn in_bounds(&self, x: isize, y: isize) -> bool {
        x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h
    }

    #[inline(always)]
    pub fn idx(&self, x: usize, y: usize) -> usize {
        y * self.w + x
    }

    #[inline(always)]
    pub fn get(&self, x: usize, y: usize) -> MaterialId {
        self.cells[y * self.w + x]
    }

    // ------------------------------------------------------------------
    // 活跃度
    // ------------------------------------------------------------------

    #[inline(always)]
    fn changed_index(&mut self, i: usize) {
        let x = i % self.w;
        let y = i / self.w;
        let c = (y / CHUNK) * self.chunks_x + (x / CHUNK);
        self.dirty[c] = true;
        self.changed[c] = self.revision;
    }

    #[inline(always)]
    pub fn mark_xy(&mut self, x: usize, y: usize) {
        let c = (y / CHUNK) * self.chunks_x + (x / CHUNK);
        self.dirty[c] = true;
    }

    /// 唤醒整张网（初始化、清屏、热重载后调用）。
    pub fn mark_all_active(&mut self) {
        self.revision += 1;
        self.changed.fill(self.revision);
        self.active.iter_mut().for_each(|b| *b = true);
        self.dirty.iter_mut().for_each(|b| *b = true);
    }

    /// 每 tick 开头调用：把上一 tick 的 `dirty` 提升为 `active`，并**外扩一圈**。
    ///
    /// # halo（外扩）为什么是必须的 —— 这是本项目踩过最深的一个坑
    ///
    /// 活跃度系统的基本假设是「没有写入的 chunk，里面不可能有东西能动」。
    /// 这个假设在 chunk **内部**成立（整块都被扫过了），但**跨 chunk 边界时不成立**：
    ///
    /// 设格子 `(x, y)` 位于某个 chunk 的**最上面一行**，它刚刚变成真空。
    /// 本该掉进这个空洞的那一格在 `(x, y - 1)`，属于**上方那个 chunk**。
    /// 如果上方 chunk 上一 tick 恰好没有任何写入，它已经休眠了 ——
    /// 于是那格水**永远**不会被扫描到，就永久悬空在那里；
    /// 水面也就此冻结成阶梯状，再也找不平。
    ///
    /// 症状非常隐蔽：世界看起来「安静下来了」，但形态是错的。
    /// 之前的表现是「一池水冻成 21 格高低差的阶梯 + 十几个悬空水格」，
    /// 而活跃 chunk 数（5/40）还显示一切正常。
    ///
    /// 修法：`active = dirty ∪ dilate(dirty, 1 chunk)`。
    /// 代价是每 tick 遍历 375 个 chunk（约 3000 次位运算），相对 9 万个格子的
    /// 实际模拟完全可忽略。
    ///
    /// 半径 1 个 chunk = 16 格，必须大于「一次移动能跨过的最大距离」。
    /// 最大的那个是液体的 `dispersion`（横向滑行），所以 `dispersion`
    /// 被限制在 15 以内 —— 见 `script/bindings.rs` 的 `define_element`。
    pub fn begin_step(&mut self) {
        self.tick = self.tick.wrapping_add(1);
        if self.tick == 0 {
            // 0 是未处理的初始戳，回绕时旧戳也要清掉。
            self.stamp.fill(0);
            self.tick = 1;
        }

        // 从 dirty 直接膨胀到 active，无需再合并或交换。
        self.active.fill(false);
        let (cols, rows) = (self.chunks_x, self.chunks_y);
        for (cy, row) in self.dirty.chunks_exact(cols).enumerate() {
            for (cx, &dirty) in row.iter().enumerate() {
                if !dirty {
                    continue;
                }
                let left = cx.saturating_sub(1);
                let right = (cx + 2).min(cols);
                for ny in cy.saturating_sub(1)..(cy + 2).min(rows) {
                    let base = ny * cols;
                    self.active[base + left..base + right].fill(true);
                }
            }
        }
        self.dirty.fill(false);
    }

    #[inline(always)]
    pub fn is_active(&self, cx: usize, cy: usize) -> bool {
        self.active[cy * self.chunks_x + cx]
    }

    pub fn active_chunk_count(&self) -> usize {
        self.active.iter().filter(|b| **b).count()
    }

    /// 从世界顶部到 bottom（不含）的列区间最近一次材质变化。
    /// 天光依赖视野上方的遮挡，不能只查屏内。版本跨物理步保留。
    pub fn light_revision(&self, left: i32, right: i32, bottom: i32) -> u64 {
        let start = left.clamp(0, self.w as i32) as usize / CHUNK;
        let end = (right.clamp(0, self.w as i32) as usize).div_ceil(CHUNK);
        let rows = (bottom.clamp(0, self.h as i32) as usize).div_ceil(CHUNK);
        self.changed
            .chunks_exact(self.chunks_x)
            .take(rows)
            .flat_map(|row| &row[start..end])
            .copied()
            .max()
            .unwrap_or(0)
    }

    pub fn chunk_count(&self) -> usize {
        self.chunks_x * self.chunks_y
    }

    // ------------------------------------------------------------------
    // 写入
    // ------------------------------------------------------------------

    /// 写入一格。若元素换了，按新元素的 `lifetime` 重置寿命。
    #[inline]
    pub fn set(&mut self, defs: &[MaterialDef], x: usize, y: usize, id: MaterialId) {
        let i = y * self.w + x;
        if self.cells[i] != id {
            self.empty -= usize::from(self.cells[i] == ID_VOID);
            self.empty += usize::from(id == ID_VOID);
            self.revision += 1;
            self.changed[(y / CHUNK) * self.chunks_x + x / CHUNK] = self.revision;
            self.cells[i] = id;
            self.life[i] = defs.get(id as usize).map(|d| d.lifetime).unwrap_or(0);
        }
        self.mark_xy(x, y);
    }

    /// 强制设定寿命（脚本想手动控制火/烟烧多久时用）。
    #[inline]
    #[allow(dead_code)]
    pub fn set_life(&mut self, x: usize, y: usize, life: u16) {
        let i = y * self.w + x;
        self.life[i] = life;
        self.mark_xy(x, y);
    }

    /// 只唤醒，不改内容（例如寿命倒计时进行中）。
    #[inline]
    pub fn touch(&mut self, x: usize, y: usize) {
        self.mark_xy(x, y);
    }

    /// 交换两格。真空也在格子里，所以「移动」和「交换」是同一个操作。
    #[inline]
    pub fn swap_cells(&mut self, i: usize, j: usize) {
        if i == j {
            return;
        }
        self.cells.swap(i, j);
        self.life.swap(i, j);
        self.stamp[i] = self.tick;
        self.stamp[j] = self.tick;
        self.revision += 1;
        self.changed_index(i);
        self.changed_index(j);
    }

    // ------------------------------------------------------------------
    // 批量绘制（笔刷 / Python 脚本）
    // ------------------------------------------------------------------

    pub fn paint_circle(
        &mut self,
        defs: &[MaterialDef],
        cx: i32,
        cy: i32,
        radius: i32,
        id: MaterialId,
    ) -> usize {
        let r2 = radius * radius;
        let mut painted = 0;
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx * dx + dy * dy > r2 {
                    continue;
                }
                let x = cx + dx;
                let y = cy + dy;
                if !self.in_bounds(x as isize, y as isize) {
                    continue;
                }
                self.set(defs, x as usize, y as usize, id);
                painted += 1;
            }
        }
        painted
    }

    pub fn fill_rect(
        &mut self,
        defs: &[MaterialDef],
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        id: MaterialId,
    ) -> usize {
        let (xa, xb) = (x0.min(x1), x0.max(x1));
        let (ya, yb) = (y0.min(y1), y0.max(y1));
        let mut painted = 0;
        for y in ya.max(0)..=yb.min(self.h as i32 - 1) {
            for x in xa.max(0)..=xb.min(self.w as i32 - 1) {
                self.set(defs, x as usize, y as usize, id);
                painted += 1;
            }
        }
        painted
    }

    pub fn clear(&mut self) {
        self.empty = self.cells.len();
        self.cells.iter_mut().for_each(|c| *c = ID_VOID);
        self.life.iter_mut().for_each(|l| *l = 0);
        self.mark_all_active();
    }

    pub fn count(&self, id: MaterialId) -> usize {
        if id == ID_VOID {
            return self.empty;
        }
        self.cells.iter().filter(|c| **c == id).count()
    }

    /// 从旧网格映射到新注册表（热重载用），保持画面内容。
    pub fn remap(&mut self, map: &[MaterialId]) {
        self.empty = 0;
        for c in self.cells.iter_mut() {
            *c = map.get(*c as usize).copied().unwrap_or(ID_VOID);
            self.empty += usize::from(*c == ID_VOID);
        }
        self.mark_all_active();
    }
}

/// 格子级哈希：同一个 (x, y) 永远得到同一个噪点，所以纹理是「贴」在
/// 空间上的，粒子移动时不会闪。
#[inline]
fn hash2(x: u32, y: u32) -> u32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2545_F491);
    h ^= h >> 13;
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_count_tracks_overwrites_swaps_reload_and_clear() {
        let defs = vec![MaterialDef::default(); 3];
        let mut g = Grid::new(37, 19);
        g.set(&defs, 0, 0, 1);
        g.set(&defs, 0, 0, 2);
        g.set(&defs, 1, 0, 1);
        g.swap_cells(1, 32);
        assert_eq!(g.count(ID_VOID), 37 * 19 - 2);
        g.remap(&[0, 1]);
        assert_eq!(g.count(ID_VOID), 37 * 19 - 1);
        g.clear();
        assert_eq!(g.count(ID_VOID), 37 * 19);
    }

    #[test]
    fn halo_clips_partial_chunks_and_sleeps() {
        let mut g = Grid::new(49, 33);
        g.begin_step();
        g.touch(48, 32);
        g.begin_step();
        assert_eq!(g.active_chunk_count(), 4);
        assert!(g.is_active(2, 1) && g.is_active(3, 2));
        g.begin_step();
        assert_eq!(g.active_chunk_count(), 0);
        g.touch(17, 17);
        g.begin_step();
        assert_eq!(g.active_chunk_count(), 9);
    }
}
