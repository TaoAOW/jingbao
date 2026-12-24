//! 光照：**光能不能到**，以及**光从哪来**。
//!
//! # 为什么要单独一层
//!
//! 明暗里有一项是全局量。只看四个邻居算不出来 —— 它分不清「洞口边上」
//! 和「洞底深处」，所以洞穴内部会一片死黑。这一层算的就是这个全局量，分成两份：
//!
//! | 分量 | 怎么来 | 特征 |
//! |---|---|---|
//! | **漫射** | 从「露出天空的空气格」出发，沿洞道渗进去 | 各处都有，没有方向，洞越深越弱 |
//! | **直射** | 沿太阳方向扫一遍，被石头挡住就落在影子里 | 有方向、有影子、影子有长度 |
//!
//! 两份合成一个 `lit ∈ 0..1`，乘进渲染的明暗里。于是「洞口亮、越深越暗、
//! 洞底黑、柱子在地上拖出长影子、发光物照亮周围、水下暗」都是这套的副产品，
//! 不需要为哪种情况单独写特例。
//!
//! # 为什么可以在 60 Hz 里跑
//!
//! 全图 3200×640 = 205 万格，每帧算一遍不现实。但光**只在两种时候会变**：
//! 视野动了，或者地形被改了。所以 [`LightField::sync`] 只在两种情况下重建，
//! 其余帧一次都不做 —— 静止的世界里这一层是**零成本**的。
//!
//! 重建只覆盖「视野 + 四周各一圈余量」（余量 = 光能走的最大格数），
//! 所以成本只和窗口大小有关，与世界大小无关。
//!
//! 这和「分块活跃度让静止的沙堆睡着」是同一个思路：**没有变化就不要重算**。
//! 雨世界是在加载前把「光能不能到」烘成一张图；我们的地形每帧可毁，
//! 烘不了，但可以做到「只在变的时候算」，效果上等价。
//!
//! # 两个分量的算法
//!
//! **漫射**：带权 BFS（按强度分桶，从最亮的桶往下处理 —— Dijkstra 的整型版）。
//! 种子 = 露天空气 `满强度 × bounce`、发光元素 `glow × 满强度`；
//! 每走一格按**进入的材质**扣强度：空气 1、气体 1、液体 `water_dim`、固体挡住。
//!
//! **直射**：见 [`LightField::direct_pass`] —— 沿着光线顺序扫一遍，
//! 每格继承上游，被挡住就归零、之后每格慢慢恢复。这是雨世界
//! 「把剪影沿光方向平移若干次取并集」的 O(1)/格 版本。

use crate::engine::{Grid, MaterialDef, MatterState, ID_VOID};
use crate::look::Look;

/// 光强的量化档数。
///
/// 越大越平滑，但桶也就越多。64 档在「一格扣 1 档」的规则下等于
/// **光最多能走 64 格**，对 3 像素一格的放大来说是合适的手电筒半径。
pub const LEVELS: u8 = 64;

/// 光的行走方向（四邻域）。
const DIRS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

/// 视野大小的光照缓冲。
///
/// 缓冲比视野大一圈（`m` = [`LEVELS`]）：视野外的那圈用来接收「从画面外
/// 流进来的光」和「画面外的石头投下的影子」，否则镜头一移，
/// 画面边缘的光就会突然断掉。
#[derive(Default)]
pub struct LightField {
    /// 缓冲尺寸（格）。
    bw: usize,
    bh: usize,
    /// 缓冲左上角在世界里的坐标。
    bx: i32,
    by: i32,
    /// 视野在缓冲里的偏移（= 余量）。
    m: usize,
    /// 光强，`bw × bh`，0..=LEVELS。空气和固体都有值（固体在最后一遍补）。
    level: Vec<u8>,
    /// 直射光（太阳的影子），和 `level` 同尺寸，重建时复用。
    shadow: Vec<u8>,
    /// 衰减按格预解码，漫射和直射共用。255 表示不透光或世界外。
    cost: Vec<u8>,
    revision: u64,
    /// 分桶队列（复用，避免每次重建都分配 65 个 Vec）。
    buckets: Vec<Vec<u32>>,
    /// 上一帧的计数器，用来限流（见 [`LightField::sync`]）。
    frame: u32,
    /// 上次重建时的视野矩形，用于判等。
    rect: (i32, i32, usize, usize),
    /// 缓冲是否可用（第一次 `sync` 之前是 false）。
    valid: bool,
}

impl LightField {
    /// 视野变化 / 地形变化时重建，其余时候什么都不做。
    ///
    /// 限流到每 4 帧最多重建一次：光比地形慢半拍（60 ms）肉眼看不出来，
    /// 但省下来的是每秒十几次的整窗扫描。
    ///
    /// 版本号在物理休眠后仍保留，限流期间的最后一笔也一定会被看见。
    pub fn sync(
        &mut self,
        grid: &Grid,
        defs: &[MaterialDef],
        look: &Look,
        ox: i32,
        oy: i32,
        vw: usize,
        vh: usize,
    ) {
        self.frame = self.frame.wrapping_add(1);
        let rect = (ox, oy, vw, vh);
        let rect_changed = !self.valid || rect != self.rect;
        if !rect_changed {
            if self.frame % 4 != 0 {
                return;
            }
            let m = LEVELS as i32;
            if self.revision == grid.light_revision(ox - m, ox + vw as i32 + m, oy + vh as i32 + m)
            {
                return;
            }
        }
        self.rebuild(grid, defs, look, ox, oy, vw, vh);
    }

    /// 强制重建（无头预览每帧都调它 —— 预览只渲染几帧，没有限流的必要）。
    pub fn rebuild(
        &mut self,
        grid: &Grid,
        defs: &[MaterialDef],
        look: &Look,
        ox: i32,
        oy: i32,
        vw: usize,
        vh: usize,
    ) {
        let m = LEVELS as usize;
        let (bw, bh) = (vw + 2 * m, vh + 2 * m);
        if self.bw != bw || self.bh != bh || self.level.len() != bw * bh {
            self.bw = bw;
            self.bh = bh;
            self.level = vec![0; bw * bh];
            self.shadow = vec![0; bw * bh];
            self.buckets = vec![Vec::new(); LEVELS as usize + 1];
        } else {
            self.level.iter_mut().for_each(|v| *v = 0);
            self.buckets.iter_mut().for_each(|b| b.clear());
        }
        self.m = m;
        self.bx = ox - m as i32;
        self.by = oy - m as i32;
        self.cost.resize(bw * bh, u8::MAX);
        self.cost.fill(u8::MAX);
        self.rect = (ox, oy, vw, vh);
        self.revision = grid.light_revision(self.bx, self.bx + bw as i32, self.by + bh as i32);

        let gw = grid.w as i32;
        let gh = grid.h as i32;
        let cells: &[u16] = &grid.cells;

        // ---- 每列的地表高度（第一个非空气的 y）----
        //
        // 只对缓冲覆盖到的列扫，而且是从世界顶往下扫到「非空气」为止 ——
        // 露天的列扫一格就停，所以真实成本远小于 列数 × 世界高。
        let mut surf = vec![gh; bw];
        for (i, s) in surf.iter_mut().enumerate() {
            let x = self.bx + i as i32;
            if x < 0 || x >= gw {
                continue;
            }
            for y in 0..gh {
                if grid.cells[y as usize * grid.w + x as usize] != ID_VOID {
                    *s = y;
                    break;
                }
            }
        }

        // ---- 种子 ----
        //
        // 露天的空气格 = 天光照到，强度是 `满强度 × bounce`：方向光打开时
        // 天光本身要打个折（剩下的由直射光补），否则影子会被漫射光填平、
        // 根本看不见。发光元素**不打折** —— 它自己是光源，和太阳没关系。
        let sun_on = (look.sun_x != 0 || look.sun_y != 0) && look.sun_len > 0;
        let sky_seed = if sun_on {
            ((look.bounce.clamp(0.0, 1.0) * LEVELS as f32) as u8).max(1)
        } else {
            LEVELS
        };
        // 先裁到世界内部，再逐行遍历，避免在每一格上做除法和四次边界判断。
        let x0 = (-self.bx).clamp(0, bw as i32) as usize;
        let x1 = (gw - self.bx).clamp(0, bw as i32) as usize;
        let y0 = (-self.by).clamp(0, bh as i32) as usize;
        let y1 = (gh - self.by).clamp(0, bh as i32) as usize;
        for iy in y0..y1 {
            let y = self.by + iy as i32;
            let row = y as usize * grid.w;
            for ix in x0..x1 {
                let j = iy * bw + ix;
                let id = cells[row + (self.bx + ix as i32) as usize];
                self.cost[j] = cost_of(id, defs, look).unwrap_or(u8::MAX);
                let seed = if id == ID_VOID {
                    if y >= surf[ix] {
                        continue;
                    }
                    sky_seed
                } else {
                    let Some(d) = defs.get(id as usize) else {
                        continue;
                    };
                    if d.glow <= 0.0 {
                        continue;
                    }
                    ((d.glow * LEVELS as f32) as u8).clamp(1, LEVELS)
                };
                self.level[j] = seed;
                self.buckets[seed as usize].push(j as u32);
            }
        }

        // ---- 漫射：带权 BFS（按桶从亮到暗）----
        for l in (1..=LEVELS).rev() {
            loop {
                let Some(j) = self.buckets[l as usize].pop() else {
                    break;
                };
                let j = j as usize;
                // 同一个格子可能被更亮的路径更新过，桶里的旧条目直接丢掉。
                if self.level[j] != l {
                    continue;
                }
                let ix = j % bw;
                let iy = j / bw;
                for (dx, dy) in DIRS {
                    let nx = (ix as i32 + dx) as usize;
                    let ny = (iy as i32 + dy) as usize;
                    if nx >= bw || ny >= bh {
                        continue;
                    }
                    let nj = ny * bw + nx;
                    if self.level[nj] >= l {
                        continue;
                    }
                    let nl = l.saturating_sub(self.cost[nj]);
                    if nl > self.level[nj] {
                        self.level[nj] = nl;
                        if nl > 0 {
                            self.buckets[nl as usize].push(nj as u32);
                        }
                    }
                }
            }
        }

        // ---- 直射：太阳的影子 ----
        if sun_on {
            self.direct_pass(look, &surf, bw, bh, gw, gh);
            for j in 0..bw * bh {
                if self.shadow[j] > self.level[j] {
                    self.level[j] = self.shadow[j];
                }
            }
        }

        // ---- 给固体补光（必须最后做）----
        //
        // 固体挡光、不参与传播，但**它自己要被照亮**，否则地面永远是「0 光照」。
        // 规则：优先取**正上方**那一格的光 —— 光从天上来，地面被影子挡住时
        // 正是靠这一条才看得见影子。上邻居不是空气（侧壁、悬空底部）才退回左右/下。
        //
        // 以前用的是「四个邻居取最大」，那会把影子直接抹掉：
        // 地面在柱子影子里，但它左右两格是亮的，取最大就又亮了。
        for iy in y0..y1 {
            let row = (self.by + iy as i32) as usize * grid.w;
            for ix in x0..x1 {
                let j = iy * bw + ix;
                if self.cost[j] != u8::MAX {
                    continue;
                }
                let k = row + (self.bx + ix as i32) as usize;
                let mut lit = 0;
                if iy > y0 && cells[k - grid.w] == ID_VOID {
                    lit = self.level[j - bw];
                } else {
                    if ix > x0 && cells[k - 1] == ID_VOID {
                        lit = self.level[j - 1];
                    }
                    if ix + 1 < x1 && cells[k + 1] == ID_VOID {
                        lit = lit.max(self.level[j + 1]);
                    }
                    if iy + 1 < y1 && cells[k + grid.w] == ID_VOID {
                        lit = lit.max(self.level[j + bw]);
                    }
                }
                self.level[j] = lit;
            }
        }

        // 重建完就是可用的 —— `sync()` 之外也会有人直接调 `rebuild()`
        //（无头预览、自检），漏了这一句它们读到的会是「全亮」。
        self.valid = true;
    }

    /// 直射光：沿太阳方向扫一遍，把剪影「拖」成影子。
    ///
    /// 雨世界那一步是「把剪影沿光方向平移若干次取并集，再和本层剪影求交」，
    /// 离线做 —— 平移 N 次要扫 N 遍整图。这里有个便宜一个数量级的等价写法：
    ///
    /// > **按光线传播的顺序扫一遍缓冲，每格只继承它「上游」那一格的结果。**
    ///
    /// 因为上游一定先被处理过，沿光线递推 N 步就等于平移 N 次取并集，
    /// 每格 O(1)，整张缓冲只扫一遍 —— 长影子几乎不要钱。
    ///
    /// 结果写进 `self.shadow`：`LEVELS` = 晒到，0 = 影子最黑。影子每前进一格
    /// 恢复 `drop` 档，所以长度 ≈ 64 ÷ 每格恢复量，约等于 `sun_len`。
    fn direct_pass(&mut self, look: &Look, surf: &[i32], bw: usize, bh: usize, gw: i32, gh: i32) {
        // `sun_x/sun_y` 是「朝太阳看」的方向，光线朝反方向走。
        let (rx, ry) = (-(look.sun_x as i32), -(look.sun_y as i32));
        let drop = (LEVELS / look.sun_len.max(1)).max(1);
        for yi in 0..bh {
            let iy = if ry >= 0 { yi } else { bh - 1 - yi };
            for xi in 0..bw {
                let ix = if rx >= 0 { xi } else { bw - 1 - xi };
                let j = iy * bw + ix;
                let y = self.by + iy as i32;
                if self.cost[j] == u8::MAX {
                    self.shadow[j] = 0;
                    continue;
                }
                let ux = ix as i32 - rx;
                let uy = iy as i32 - ry;
                // 上游出界（出缓冲 / 出世界）时没有数据可继承：
                // 退回「按列判断是不是露天」的近似。这一圈在视野之外，看不见。
                //
                // **三个方向都要判**。只判上方的话，视野贴着世界左边缘时
                // 最左一列会去继承「世界外」的 0，于是在晴空里长出一条
                // 假的斜影 —— 这正是第一版的表现。
                let wux = self.bx + ux;
                let wuy = self.by + uy;
                let out = ux < 0
                    || uy < 0
                    || ux >= bw as i32
                    || uy >= bh as i32
                    || wux < 0
                    || wuy < 0
                    || wux >= gw
                    || wuy >= gh;
                if out {
                    self.shadow[j] = if (y as usize) < surf[ix] as usize {
                        LEVELS
                    } else {
                        0
                    };
                    continue;
                }
                // 否则继承上游，并按每格 `drop` 慢慢恢复（影子有长度，不是无限长）。
                // 注意：索引要用**缓冲坐标** `ux/uy`，不是世界坐标 ——
                // 世界可以比缓冲大得多，拿世界坐标去索引会静默读到别的格子。
                let up = self.shadow[uy as usize * bw + ux as usize] as u32;
                self.shadow[j] = (up + drop as u32).min(LEVELS as u32) as u8;
            }
        }
    }

    /// 视野内某格（视野坐标）的光强，0..=LEVELS。
    pub fn at(&self, vx: usize, vy: usize) -> u8 {
        if !self.valid {
            return LEVELS;
        }
        let i = (vy + self.m).min(self.bh - 1);
        let j = (vx + self.m).min(self.bw - 1);
        self.level[i * self.bw + j]
    }

    /// 视野内某格的光照比例，0.0 ~ 1.0。
    pub fn lit(&self, vx: usize, vy: usize) -> f32 {
        self.at(vx, vy) as f32 / LEVELS as f32
    }
}

/// 光进入这一格要付多少「强度」；`None` = 挡光。
#[inline]
fn cost_of(id: crate::engine::MaterialId, defs: &[MaterialDef], look: &Look) -> Option<u8> {
    if id == ID_VOID {
        return Some(1);
    }
    let def = defs.get(id as usize)?;
    match def.state {
        MatterState::Empty => Some(1),
        MatterState::Gas => Some(1),
        MatterState::Liquid => Some(look.water_dim.clamp(1, 8)),
        // 固体不传光。真的想让它透光（比如玻璃/冰），那要在元素上加一个
        // 「透光」字段 —— 现在没有，所以不假装它能。
        MatterState::Solid | MatterState::Powder => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::material::{MaterialDef, MaterialRegistry, MatterState};

    fn registry() -> MaterialRegistry {
        let mut reg = MaterialRegistry::new();
        let mut stone = MaterialDef::default();
        stone.name = "stone".into();
        stone.state = MatterState::Solid;
        reg.insert(stone);
        let mut water = MaterialDef::default();
        water.name = "water".into();
        water.state = MatterState::Liquid;
        reg.insert(water);
        reg
    }

    #[test]
    fn sync_keeps_last_edit_after_sleep_and_ignores_distant_changes() {
        let reg = registry();
        let defs = reg.defs();
        let stone = reg.id_or_void("stone");
        let look = Look {
            sun_len: 0,
            ..Look::default()
        };
        let mut field = LightField::default();
        let mut grid = Grid::new(480, 240);
        field.sync(&grid, defs, &look, 80, 100, 40, 40);
        let old = field.revision;
        grid.set(defs, 400, 110, stone);
        grid.touch(85, 120);
        for _ in 0..3 {
            field.sync(&grid, defs, &look, 80, 100, 40, 40);
        }
        assert_eq!(field.revision, old);
        // 遮挡在光场上边界之外，仍然影响露天判定。
        grid.fill_rect(defs, 0, 3, 479, 3, stone);
        grid.begin_step();
        grid.begin_step();
        for _ in 0..4 {
            field.sync(&grid, defs, &look, 80, 100, 40, 40);
        }
        assert_eq!(field.at(10, 10), 0);
        grid.clear();
        for _ in 0..4 {
            field.sync(&grid, defs, &look, 80, 100, 40, 40);
        }
        assert_eq!(field.at(10, 10), LEVELS);
    }

    /// 把光场画成 ASCII（`--nocapture` 才看得到）。
    ///
    /// 光场是一整片数字，出了问题（影子方向反了、出现竖直接缝、某一片突然全黑）
    /// 盯着渲染图很难定位。画成字符，一眼就能分清是算法的问题还是渲染的问题。
    #[test]
    fn dump_ascii() {
        let reg = registry();
        let defs = reg.defs();
        let s = reg.id_or_void("stone");

        let (w, h) = (120usize, 80usize);
        let mut g = Grid::new(w, h);
        for y in 50..h {
            for x in 0..w {
                g.set(defs, x, y, s);
            }
        }
        for y in 10..50 {
            for x in 60..64 {
                g.set(defs, x, y, s);
            }
        }
        let look = Look::default();
        let mut lf = LightField::default();
        lf.rebuild(&g, defs, &look, 0, 0, w, h);
        let chars = " .:-=+*#%@";
        for vy in (0..h).step_by(2) {
            let row: String = (0..w)
                .map(|vx| {
                    let c = (lf.lit(vx, vy) * 9.0).round() as usize;
                    chars.chars().nth(c.min(9)).unwrap_or('?')
                })
                .collect();
            println!("{vy:>3} {row}");
        }
    }

    /// 一次重建的真实成本（`--nocapture` 才看得到）。
    ///
    /// 这个数很重要：它是「挖洞时」的上限 —— 静止的世界里 `sync()` 一次都
    /// 不会重建，所以平均成本是 0；只有正在改地形、且每隔 4 帧，才付这一次。
    #[test]
    fn bench_rebuild() {
        let reg = registry();
        let defs = reg.defs();
        let s = reg.id_or_void("stone");
        let liq = reg.id_or_void("water");

        let mut g = Grid::new(3200, 640);
        for y in 0..640usize {
            for x in 0..3200usize {
                let id = if y < 160 {
                    ID_VOID
                } else if (x / 9 + y / 7) % 5 == 0 {
                    ID_VOID
                } else if (x * 7 + y * 13) % 97 == 0 {
                    liq
                } else {
                    s
                };
                g.set(defs, x, y, id);
            }
        }
        g.mark_all_active();

        let look = Look::default();
        let mut lf = LightField::default();
        lf.rebuild(&g, defs, &look, 1400, 200, 400, 225);
        let t = std::time::Instant::now();
        const N: u32 = 20;
        for _ in 0..N {
            lf.rebuild(&g, defs, &look, 1400, 200, 400, 225);
        }
        let ms = t.elapsed().as_secs_f64() * 1000.0 / N as f64;
        println!("light rebuild: {ms:.2} ms per call (400x225 view, 3200x640 world)");
        assert!(ms < 16.0, "one rebuild must fit in a frame: {ms:.2} ms");
    }
}
