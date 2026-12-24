//! 元胞自动机核心：运动规则 + 反应规则。
//!
//! # 为什么热循环必须留在 Rust
//!
//! 400×225 的网格有 9 万格，60 Hz 下就是每秒 540 万次「要不要动」的判断。
//! 这个量级只可能用编译型语言 + 平铺数组来做。
//!
//! 所以整体分工是这样的：
//!
//! * **元素「是什么」** —— 用 Python 写（颜色、密度、物态、可燃度……）；
//! * **元素「怎么动」** —— 由 Rust 按物态执行内置规则，参数来自 Python；
//! * **元素「怎么反应」** —— Python 声明成规则表，Rust 编译成按材质索引的
//!   查找表在热循环里跑；
//! * **真正需要一段代码的例外逻辑** —— Python 回调，但**限量调用**。
//!
//! 这样 Python 提供了完整的表达力，却不出现在每秒几百万次的内循环里。

use pyo3::prelude::*;
use pyo3::types::PyAny;

use super::grid::{Grid, CHUNK};
use super::material::{MaterialDef, MaterialId, MatterState, ID_VOID};
use crate::rng::Rng;

// ---------------------------------------------------------------------------
// 反应规则
// ---------------------------------------------------------------------------

/// 纯数据反应：A 与 B 相邻时，A 格变成 `into_a`，B 格变成 `into_b`。
///
/// 这类规则全部在 Rust 里执行，**没有任何 Python 调用开销**，
/// 所以「沙子被酸溶解」「火点燃木头」这种高频规则都应该写成这种。
#[derive(Debug, Clone)]
#[allow(dead_code)] // name 只用于报错和调试输出
pub struct SimpleReaction {
    pub name: String,
    pub a: MaterialId,
    pub b: MaterialId,
    pub into_a: Option<MaterialId>,
    pub into_b: Option<MaterialId>,
    pub chance: f32,
}

/// 需要一段代码才能决定的反应：Rust 负责**发现**（A 与 B 相邻），
/// Python 负责**裁决**（返回是否真的发生、以及变成什么）。
#[derive(Debug)]
#[allow(dead_code)] // name 只用于报错和调试输出
pub struct PyReaction {
    pub name: String,
    pub a: MaterialId,
    pub b: MaterialId,
    pub func: Py<PyAny>,
    pub chance: f32,
}

/// 反应表 + 按材质建的反向索引。
///
/// 关键在于 `simple_index[id]`：只有**声明过反应**的材质才会有非空列表，
/// 其余格子一次比较就被跳过，所以整表反应几乎不花时间。
#[derive(Default)]
pub struct ReactionTable {
    pub simple: Vec<SimpleReaction>,
    pub pyro: Vec<PyReaction>,
    simple_index: Vec<Vec<(MaterialId, u32)>>,
    pyro_index: Vec<Vec<(MaterialId, u32)>>,
    /// 常见的无反应邻居可一次位测试跳过。id 超过 63 时允许碰撞，仍用完整 id 核对。
    partners: Vec<u64>,
}

impl ReactionTable {
    /// 由「名字已解析成 id」的规则列表造表，并建立反向索引。
    pub fn new(simple: Vec<SimpleReaction>, pyro: Vec<PyReaction>, material_count: usize) -> Self {
        let mut table = Self {
            simple,
            pyro,
            simple_index: Vec::new(),
            pyro_index: Vec::new(),
            partners: Vec::new(),
        };
        table.build(material_count);
        table
    }

    pub fn build(&mut self, material_count: usize) {
        self.simple_index = vec![Vec::new(); material_count];
        self.pyro_index = vec![Vec::new(); material_count];
        self.partners = vec![0; material_count];
        for (i, r) in self.simple.iter().enumerate() {
            for m in [r.a, r.b] {
                if let Some(slot) = self.simple_index.get_mut(m as usize) {
                    slot.push((if m == r.a { r.b } else { r.a }, i as u32));
                }
            }
        }
        for (i, r) in self.pyro.iter().enumerate() {
            for m in [r.a, r.b] {
                if let Some(slot) = self.pyro_index.get_mut(m as usize) {
                    slot.push((if m == r.a { r.b } else { r.a }, i as u32));
                }
            }
        }
        for (idx, bits) in self.partners.iter_mut().enumerate() {
            for &(partner, _) in self.simple_index[idx].iter().chain(&self.pyro_index[idx]) {
                *bits |= 1u64 << (partner & 63);
            }
        }
    }

    pub fn total(&self) -> usize {
        self.simple.len() + self.pyro.len()
    }
}

/// 每个元素的 Python 行为回调「档位」。
#[derive(Debug, Clone, Copy, Default)]
pub struct BehaviorSlot {
    pub has: bool,
    /// 每多少 tick 触发一次。
    pub interval: u32,
}

/// Rust 交给 Python 处理的请求（攒一批，统一在持有 GIL 时执行）。
#[derive(Debug, Clone, Copy)]
pub enum PyRequest {
    /// 某元素的格子触发了它的 `behavior` 回调。
    Behavior { mat: MaterialId, x: u16, y: u16 },
    /// 某条 Python 反应被「发现」了，交给脚本裁决。
    Reaction {
        idx: u32,
        ax: u16,
        ay: u16,
        bx: u16,
        by: u16,
    },
}

/// 一次 `step` 的统计信息，用于 HUD。
#[derive(Debug, Default, Clone, Copy)]
pub struct StepStats {
    pub moved: u64,
    pub reacted: u64,
    pub active_chunks: usize,
    pub behavior_requests: usize,
    pub reaction_requests: usize,
}

// ---------------------------------------------------------------------------
// 主循环
// ---------------------------------------------------------------------------

const NEIGHBORS: [(isize, isize); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

struct Stepper<'a> {
    g: &'a mut Grid,
    mats: &'a [MaterialDef],
    rt: &'a ReactionTable,
    behaviors: &'a [BehaviorSlot],
    rng: &'a mut Rng,
    reqs: &'a mut Vec<PyRequest>,
    max_requests: usize,
    w: usize,
    h: usize,
    moved: u64,
    reacted: u64,
}

/// 推进一个 tick。
///
/// `max_requests` 限制本 tick 最多攒多少个 Python 回调请求——
/// 这是**防止脚本拖垮帧率的第一道闸**（第二道是按时间预算截断）。
pub fn step(
    grid: &mut Grid,
    mats: &[MaterialDef],
    rt: &ReactionTable,
    behaviors: &[BehaviorSlot],
    rng: &mut Rng,
    reqs: &mut Vec<PyRequest>,
    max_requests: usize,
    run_reactions: bool,
) -> StepStats {
    grid.begin_step();

    let w = grid.w;
    let h = grid.h;
    let mut s = Stepper {
        g: grid,
        mats,
        rt,
        behaviors,
        rng,
        reqs,
        max_requests,
        w,
        h,
        moved: 0,
        reacted: 0,
    };

    if run_reactions {
        s.reaction_pass();
    }
    s.movement_pass();

    let behavior_requests = s
        .reqs
        .iter()
        .filter(|r| matches!(r, PyRequest::Behavior { .. }))
        .count();
    let reaction_requests = s.reqs.len() - behavior_requests;

    StepStats {
        moved: s.moved,
        reacted: s.reacted,
        active_chunks: s.g.active_chunk_count(),
        behavior_requests,
        reaction_requests,
    }
}

impl Stepper<'_> {
    // ---------------------------------------------------------------
    // 查询辅助
    // ---------------------------------------------------------------

    #[inline(always)]
    fn at(&self, x: isize, y: isize) -> MaterialId {
        self.g.cells[y as usize * self.w + x as usize]
    }

    #[inline(always)]
    fn is_void(&self, x: isize, y: isize) -> bool {
        self.g.in_bounds(x, y) && self.at(x, y) == ID_VOID
    }

    /// 能否把 `mover` 挤进 `target` 所在的格子。
    ///
    /// 密度比较的方向随运动方向翻转，这样同一套规则同时表达了
    /// 「沙子沉入水中」和「油从水底浮上来」。
    #[inline]
    fn can_displace(&self, mover: MaterialId, target: MaterialId, dy: isize) -> bool {
        if target == ID_VOID {
            return true;
        }
        let td = &self.mats[target as usize];
        if !td.state.is_movable() {
            return false;
        }
        let md = &self.mats[mover as usize];
        const EPS: f32 = 0.001;
        if dy < 0 {
            md.density + EPS < td.density
        } else {
            md.density > td.density + EPS
        }
    }

    #[inline]
    fn try_move(&mut self, x: isize, y: isize, nx: isize, ny: isize) -> bool {
        if !self.g.in_bounds(nx, ny) {
            return false;
        }
        let i = y as usize * self.w + x as usize;
        let j = ny as usize * self.w + nx as usize;
        if i == j {
            return false;
        }
        let id = self.g.cells[i];
        if id == ID_VOID {
            return false;
        }
        let t = self.g.cells[j];
        if !self.can_displace(id, t, ny - y) {
            return false;
        }
        self.g.swap_cells(i, j);
        self.moved += 1;
        true
    }

    /// 浮力上浮：**只有「上方是更重的流体」时**才允许向上交换。
    ///
    /// # 为什么不能直接用 `try_move`
    ///
    /// `can_displace` 里有一条「目标是真空就直接放行」的快速出口 ——
    /// 那是给**下落**和**横向铺平**用的。如果浮力也走这条路，那么水面上
    /// 任何一格都能「靠浮力」向上跳进空气，下一 tick 又落回来，
    /// 形成**永不停歇的上下振荡**。
    ///
    /// 症状极具迷惑性：沙盘看起来在动、物理上「似乎合理」，但整池水会变成
    /// 周期 2 的垂直条纹，每 tick 固定几百次移动，活跃 chunk 数永远降不下去，
    /// 性能白烧。这个 bug 是靠 `--selftest` 里「静置 300 步应为 0 次移动」
    /// 那条断言抓出来的，肉眼盯截图完全看不出来。
    #[inline]
    fn try_buoyant_rise(&mut self, x: isize, y: isize, mover: MaterialId) -> bool {
        let ny = y - 1;
        if !self.g.in_bounds(x, ny) {
            return false;
        }
        let j = ny as usize * self.w + x as usize;
        let t = self.g.cells[j];
        if t == ID_VOID {
            return false; // 空气不是「更重的流体」
        }
        let td = &self.mats[t as usize];
        if !td.state.is_movable() {
            return false; // 固体挡路
        }
        let md = &self.mats[mover as usize];
        if md.density + 0.001 >= td.density {
            return false; // 不比上方重，就没有浮力可言
        }
        self.try_move(x, y, x, ny)
    }

    // ---------------------------------------------------------------
    // 反应
    // ---------------------------------------------------------------

    fn reaction_pass(&mut self) {
        let cys = self.g.chunks_y;
        let cxs = self.g.chunks_x;
        for cy in 0..cys {
            for cx in 0..cxs {
                if !self.g.is_active(cx, cy) {
                    continue;
                }
                let y0 = cy * CHUNK;
                let y1 = (y0 + CHUNK).min(self.h);
                let x0 = cx * CHUNK;
                let x1 = (x0 + CHUNK).min(self.w);
                for y in y0..y1 {
                    for x in x0..x1 {
                        self.react_cell(x, y);
                    }
                }
            }
        }
    }

    fn react_cell(&mut self, x: usize, y: usize) {
        let i = y * self.w + x;
        let id = self.g.cells[i];
        if id == ID_VOID {
            return;
        }
        let idx = id as usize;
        let Some(&partners) = self.rt.partners.get(idx) else {
            return;
        };
        if partners == 0 {
            return;
        }
        // 只借用只读反应表。保留声明顺序，同一对材质允许多条不同概率的规则。
        let rt = self.rt;

        // 随机起点，避免所有格子都优先检查右边那个邻居而产生的方向偏置
        let start = (self.rng.next_u32() & 3) as usize;
        for k in 0..4 {
            let (dx, dy) = NEIGHBORS[(start + k) & 3];
            let (nx, ny) = (x as isize + dx, y as isize + dy);
            if !self.g.in_bounds(nx, ny) {
                continue;
            }
            let j = ny as usize * self.w + nx as usize;
            let t = self.g.cells[j];
            if t == ID_VOID || partners & (1u64 << (t & 63)) == 0 {
                continue;
            }

            for &(partner, ridx) in &rt.simple_index[idx] {
                if partner != t {
                    continue;
                }
                let r = &self.rt.simple[ridx as usize];
                if !self.rng.chance(r.chance) {
                    continue;
                }
                // 关键：`into_a` 指的是「a 这一格」，不是「(x,y) 这一格」。
                // 扫描时 a 可能落在任一侧，所以必须先判断谁是谁。
                let i_is_a = self.g.cells[i] == r.a;
                let (ax, ay) = (x, y);
                let (bx, by) = (nx as usize, ny as usize);
                let mats = self.mats;
                if let Some(na) = r.into_a {
                    let (tx, ty) = if i_is_a { (ax, ay) } else { (bx, by) };
                    self.g.set(mats, tx, ty, na);
                }
                if let Some(nb) = r.into_b {
                    let (tx, ty) = if i_is_a { (bx, by) } else { (ax, ay) };
                    self.g.set(mats, tx, ty, nb);
                }
                self.g.stamp[i] = self.g.tick;
                self.g.stamp[j] = self.g.tick;
                self.reacted += 1;
                return;
            }

            for &(partner, ridx) in &rt.pyro_index[idx] {
                if partner != t {
                    continue;
                }
                let r = &self.rt.pyro[ridx as usize];
                if !self.rng.chance(r.chance) {
                    continue;
                }
                if self.reqs.len() < self.max_requests {
                    // 同样按 a/b 的规范顺序传参，脚本里不用猜哪边是哪边
                    let i_is_a = self.g.cells[i] == r.a;
                    let (ax, ay, bx, by) = if i_is_a {
                        (x, y, nx as usize, ny as usize)
                    } else {
                        (nx as usize, ny as usize, x, y)
                    };
                    self.reqs.push(PyRequest::Reaction {
                        idx: ridx,
                        ax: ax as u16,
                        ay: ay as u16,
                        bx: bx as u16,
                        by: by as u16,
                    });
                }
                return;
            }
        }
    }

    // ---------------------------------------------------------------
    // 运动
    // ---------------------------------------------------------------

    fn movement_pass(&mut self) {
        let cys = self.g.chunks_y;
        let cxs = self.g.chunks_x;
        // 自下而上扫 chunk 行：下落物不会在一个 tick 里被搬两次。
        for cy in (0..cys).rev() {
            for cx in 0..cxs {
                if !self.g.is_active(cx, cy) {
                    continue;
                }
                let y0 = cy * CHUNK;
                let y1 = (y0 + CHUNK).min(self.h);
                let x0 = cx * CHUNK;
                let x1 = (x0 + CHUNK).min(self.w);
                for y in (y0..y1).rev() {
                    // 逐行交替扫描方向，消除「整体往一边偏」的伪影
                    if (y & 1) == 0 {
                        for x in x0..x1 {
                            self.cell(x, y);
                        }
                    } else {
                        for x in (x0..x1).rev() {
                            self.cell(x, y);
                        }
                    }
                }
            }
        }
    }

    fn cell(&mut self, x: usize, y: usize) {
        let i = y * self.w + x;
        if self.g.stamp[i] == self.g.tick {
            return; // 本 tick 已经被搬过了
        }
        let id = self.g.cells[i];
        if id == ID_VOID {
            return;
        }

        let def = &self.mats[id as usize];

        // --- 寿命 / 自毁 ---
        if def.lifetime > 0 {
            let into = def.lifetime_into_id;
            if self.g.life[i] <= 1 {
                let mats = self.mats;
                self.g.set(mats, x, y, into);
                self.moved += 1;
                return;
            }
            self.g.life[i] -= 1;
            self.g.touch(x, y); // 保持 chunk 活着，否则倒计时会被冻住
        }

        // --- Python 行为回调 ---
        if let Some(slot) = self.behaviors.get(id as usize) {
            if slot.has {
                // 挂了行为回调的元素必须让它所在的 chunk 一直保持活跃，
                // 否则「自己不动」的元素（比如固体的病毒、植物）所在区块
                // 会在几帧后休眠，回调再也不会被触发。
                //
                // 代价是这个 chunk 永远醒着。所以别给「满地都是」的元素挂回调——
                // 这也是为什么高速路径是声明式参数而不是回调。
                self.g.touch(x, y);
                if slot.interval > 0 && self.g.tick % slot.interval == 0 {
                    if self.reqs.len() < self.max_requests {
                        self.reqs.push(PyRequest::Behavior {
                            mat: id,
                            x: x as u16,
                            y: y as u16,
                        });
                    }
                }
            }
        }

        match def.state {
            MatterState::Powder => self.powder(x, y, id),
            MatterState::Liquid => self.liquid(x, y, id),
            MatterState::Gas => self.gas(x, y, id),
            MatterState::Empty | MatterState::Solid => {}
        }
    }

    fn powder(&mut self, x: usize, y: usize, id: MaterialId) {
        let def = &self.mats[id as usize];
        let fall = def.fall_speed.max(1) as isize;
        let slide = def.slide;
        let chance = def.move_chance;
        if !self.rng.chance(chance) {
            return;
        }

        let (cx, mut cy) = (x as isize, y as isize);
        for _ in 0..fall {
            if self.try_move(cx, cy, cx, cy + 1) {
                cy += 1;
            } else {
                break;
            }
        }

        if self.rng.chance(slide) {
            let dir = self.rng.sign();
            if self.try_move(cx, cy, cx + dir, cy + 1) {
                return;
            }
            if self.try_move(cx, cy, cx - dir, cy + 1) {
                return;
            }
            // 注意：这里**故意不做**「横向挤一格」的兜底。
            // 曾经有这么一行，结果是沙粒会停在平顶上左右横跳、永远静不下来
            // （沙堆静止后活跃 chunk 数一直降不下去）。斜向两次都失败，
            // 说明它确实被卡住了，那就该老老实实待着。
        }
    }

    fn liquid(&mut self, x: usize, y: usize, id: MaterialId) {
        let def = &self.mats[id as usize];
        let fall = def.fall_speed.max(1) as isize;
        let dispersion = def.dispersion as isize;
        if !self.rng.chance(def.move_chance) {
            return;
        }

        let (cx, mut cy) = (x as isize, y as isize);
        for _ in 0..fall {
            if self.try_move(cx, cy, cx, cy + 1) {
                cy += 1;
            } else {
                break;
            }
        }

        let dir = self.rng.sign();
        if self.try_move(cx, cy, cx + dir, cy + 1) {
            return;
        }
        if self.try_move(cx, cy, cx - dir, cy + 1) {
            return;
        }

        // 横向铺平。分两种情况：
        //
        // * **dispersion 格内找得到落差** → 一路滑到底。这是「填坑 / 瀑布」行为，
        //   也是 `dispersion` 这个参数真正的意义（越大越「稀」）。
        // * **找不到落差** → 只挪一格。纯粹是为了把高处的液体往低处推、
        //   让液面慢慢找平。
        //
        // 为什么第二种只挪一格：水面上的「单格凸起」和「台阶边缘」在**局部
        // 完全同构**（脚下是水、旁边是空气、旁边脚下也是水），任何纯局部规则
        // 都区分不了二者。于是凸起必然会在表面上左右游走 —— 这是元胞液体的
        // 固有抖动，Noita / Powder Toy 那一类引擎同样存在。能做的只是把幅度
        // 压到最小：挪一格的话每 tick 只有 1 次移动，而不是一次跨 8 格横跳。
        //
        // （曾经的做法是「无条件滑到 dispersion 格远」，结果是整池水每 tick
        //   几百次移动、永远静不下来；另一个极端是「必须找到落差才动」，
        //   结果液面冻结成 14 格高的楔形。现在是两者的折中。）
        if dispersion > 0 {
            let mut tx = cx;
            let mut steps = 0;
            let mut found_drop = false;
            while steps < dispersion {
                let nx = tx + dir;
                if !self.is_void(nx, cy) {
                    break;
                }
                tx = nx;
                steps += 1;
                if self.is_void(tx, cy + 1) {
                    found_drop = true;
                    break;
                }
            }
            let target = if found_drop { tx } else { cx + dir };
            if target != cx && self.try_move(cx, cy, target, cy) {
                return;
            }
        }

        // 浮力：密度小于上方液体时向上挤（油浮出水面）。
        // 注意用的是 try_buoyant_rise 而不是 try_move —— 后者会把空气也当成
        // 可进入的目标，导致整池水上下振荡。详见该函数的注释。
        let _ = self.try_buoyant_rise(cx, cy, id);
    }

    fn gas(&mut self, x: usize, y: usize, id: MaterialId) {
        let def = &self.mats[id as usize];
        if !self.rng.chance(def.move_chance) {
            return;
        }
        let (cx, cy) = (x as isize, y as isize);
        let dir = self.rng.sign();

        if self.try_move(cx, cy, cx, cy - 1) {
            return;
        }
        if self.try_move(cx, cy, cx + dir, cy - 1) {
            return;
        }
        if self.try_move(cx, cy, cx - dir, cy - 1) {
            return;
        }
        let _ = self.try_move(cx, cy, cx + dir, cy);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ninth_rule_survives_and_mask_collisions_do_not_react() {
        let defs = vec![MaterialDef::default(); 67];
        let rules = (0..9)
            .map(|i| SimpleReaction {
                name: i.to_string(),
                a: 1,
                b: 66,
                into_a: Some(ID_VOID),
                into_b: None,
                chance: if i == 8 { 1.0 } else { 0.0 },
            })
            .collect();
        let rt = ReactionTable::new(rules, vec![], defs.len());
        let mut g = Grid::new(32, 16);
        g.set(&defs, 3, 3, 1);
        g.set(&defs, 4, 3, 2); // 2 和 66 共用位，不能误判
        g.set(&defs, 15, 4, 66);
        g.set(&defs, 16, 4, 1);
        let stats = step(
            &mut g,
            &defs,
            &rt,
            &[],
            &mut Rng::new(1),
            &mut vec![],
            0,
            true,
        );
        assert_eq!(stats.reacted, 1);
        assert_eq!(g.get(3, 3), 1);
        assert_eq!(g.get(16, 4), ID_VOID);
        assert_eq!(g.get(15, 4), 66);
    }
}
