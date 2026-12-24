//! 脉线时钟：四邻投票规则 + 一个会数拍的控制器。
//!
//! 规则与 `scripts/logicworks.py` 的 `step()` **同义**（任务书 3.1：「电路只读取
//! 四邻，与现有 `logicworks.step` 同义」）：
//!
//! ```text
//! 候选   = 光点四邻里、属于这条线、且当前是静线的格（每格记一票）
//! 新光点 = 票数落在该格阈值内的候选      wire: [1,2]
//! 光点   → 余烬；余烬 → 静线（即不写进新状态）
//! ```
//!
//! 为什么权威时钟放在 Rust：任务书 3 / 第 6 节两条硬要求 ——
//! 「时钟必须按每个**物理子步**推进」「不能靠丢帧补算库存」。
//! Python 的 `on_tick` 在子步循环之外，一旦掉帧就会漏拍；Rust 在子步循环里，
//! 帧率只影响画面，不影响第 N 拍落在第几个子步。
//!
//! 为什么用 `BTreeMap` / `BTreeSet` 而不是哈希表：状态推进必须**可复现**。
//! 哈希迭代顺序随进程的随机种子变化，而这里的每一步都要能逐拍比对。

use std::collections::{BTreeMap, BTreeSet};

/// 格坐标（局部或世界，由调用方决定；本模块只做相对关系）。
pub type Cell = (i32, i32);

/// 静线。
pub const WIRE: u8 = 0;
/// 光点（跑在最前面的那个）。
pub const HEAD: u8 = 1;
/// 余烬（点刚走过的痕，一个线拍后自己变回静线）。
pub const TAIL: u8 = 2;

/// 四邻。
pub const NB4: [Cell; 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

/// 这块板上的导体与门型。
///
/// `kinds` 只记非静线的格（静线是默认值，不占地方），与 `logicworks.Chip` 一致。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WireRules {
    pub cells: BTreeSet<Cell>,
    /// 格 → 阈值型别。本关只有 `wire`，表照样留着，将来接门不用改结构。
    pub kinds: BTreeMap<Cell, u8>,
}

impl WireRules {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_cells(cells: impl IntoIterator<Item = Cell>) -> Self {
        Self {
            cells: cells.into_iter().collect(),
            kinds: BTreeMap::new(),
        }
    }

    pub fn add(&mut self, c: Cell) {
        self.cells.insert(c);
    }

    pub fn remove(&mut self, c: Cell) {
        self.cells.remove(&c);
    }

    /// 某格的阈值 `(lo, hi)`。未知门型退回静线阈值 —— 与 Python 侧的
    /// `THRESH.get(kinds.get(p, "wire"), (1, 2))` 同义。
    fn threshold(&self, c: Cell) -> (usize, usize) {
        match self.kinds.get(&c).copied().unwrap_or(0) {
            1 => (2, 2), // and
            2 => (1, 1), // xor
            _ => (1, 2), // wire
        }
    }
}

/// 推进一个线拍。**纯函数**：不改入参，不认识世界。
pub fn step(rules: &WireRules, state: &BTreeMap<Cell, u8>) -> BTreeMap<Cell, u8> {
    let heads: Vec<Cell> = state
        .iter()
        .filter(|(_, s)| **s == HEAD)
        .map(|(c, _)| *c)
        .collect();

    let mut cand: BTreeMap<Cell, usize> = BTreeMap::new();
    for h in &heads {
        for (dx, dy) in NB4 {
            let nb = (h.0 + dx, h.1 + dy);
            if !rules.cells.contains(&nb) {
                continue;
            }
            // 只有**静线**才可能被点亮：光点和余烬都不投票也不受票。
            if state.get(&nb).copied().unwrap_or(WIRE) != WIRE {
                continue;
            }
            *cand.entry(nb).or_insert(0) += 1;
        }
    }

    let mut next = BTreeMap::new();
    // 规则 1：光点一律变成余烬（先留一拍的痕，再灭）。
    for h in heads {
        next.insert(h, TAIL);
    }
    // 规则 3：票数落在自己的阈值里才亮。
    for (p, cnt) in cand {
        let (lo, hi) = rules.threshold(p);
        if lo <= cnt && cnt <= hi {
            next.insert(p, HEAD);
        }
    }
    // 规则 2：上一拍的余烬变回静线 —— 也就是「不写进 next」。
    next
}

/// 在 `p` 点着第一个光点，**并在它身后那一格留余烬**。
///
/// 这一步不能省：只放一个光点、身后不留余烬，它两边都会被点亮（各看到 1 票），
/// 原地分裂成两个反向的电子，跑半圈迎头撞掉。`scripts/logicworks.py` 的
/// `seed()` 文档里记着同一条坑。
pub fn seed(rules: &WireRules, head: Cell, behind: Cell) -> Option<BTreeMap<Cell, u8>> {
    if !rules.cells.contains(&head) || !rules.cells.contains(&behind) {
        return None;
    }
    let mut state = BTreeMap::new();
    state.insert(head, HEAD);
    state.insert(behind, TAIL);
    Some(state)
}

/// 时钟为什么停。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    /// 还没补缺口就按了启动。
    NotWired,
    /// 线被剪断（有导体格消失）。
    Broken,
    /// 全桥完成。
    Complete,
    /// 玩家暂停。
    Paused,
}

impl StopReason {
    pub fn text(self) -> &'static str {
        match self {
            StopReason::NotWired => "环有缺口，未接通",
            StopReason::Broken => "线被剪断",
            StopReason::Complete => "全桥完成",
            StopReason::Paused => "已暂停",
        }
    }
}

/// 取样点产生的一次上升沿。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    /// 第几个物理子步。
    pub substep: u64,
    /// 第几个线拍。
    pub wire_step: u64,
    /// 这是第几次请求（从 1 开始）。
    pub request: u64,
}

/// 一块 6×6 的空心银线环，左上 `(x0, y0)`，缺口在顶边 `gap_dx` 处。
///
/// 周长 = 4·6 − 4 = **20 个导体**。缺口拿走一个，未接通时是 19 个。
pub fn ring_cells(x0: i32, y0: i32, size: i32, gap: Cell) -> BTreeSet<Cell> {
    let mut out = BTreeSet::new();
    let x1 = x0 + size - 1;
    let y1 = y0 + size - 1;
    for x in x0..=x1 {
        out.insert((x, y0));
        out.insert((x, y1));
    }
    for y in y0..=y1 {
        out.insert((x0, y));
        out.insert((x1, y));
    }
    out.remove(&gap);
    out
}

/// 从 HEAD 出发、按「先沿上边向右」的顺序绕一圈的**完整**格序列（含缺口格）。
///
/// 只用于测试与调试显示；运行时推进用的是 [`step`] 的四邻规则，不是这个序列。
pub fn ring_order(x0: i32, y0: i32, size: i32) -> Vec<Cell> {
    let x1 = x0 + size - 1;
    let y1 = y0 + size - 1;
    let mut path = Vec::new();
    for x in x0..=x1 {
        path.push((x, y0));
    }
    for y in (y0 + 1)..=y1 {
        path.push((x1, y));
    }
    for x in ((x0)..x1).rev() {
        path.push((x, y1));
    }
    for y in ((y0 + 1)..y1).rev() {
        path.push((x0, y));
    }
    path
}

/// 绕一圈顺序里、去掉缺口之后的格序列。
pub fn ring_path(x0: i32, y0: i32, size: i32, gap: Cell) -> Vec<Cell> {
    let mut path = ring_order(x0, y0, size);
    path.retain(|c| *c != gap);
    path
}

/// 脉线时钟。**权威计时在 Rust**，按物理子步推进。
#[derive(Clone, Debug)]
pub struct Clock {
    pub rules: WireRules,
    /// 缺口格（未接通时它不在 `rules.cells` 里）。
    pub gap: Cell,
    pub filled: bool,
    pub head: Cell,
    pub tail: Cell,
    pub probe: Cell,
    pub state: BTreeMap<Cell, u8>,
    pub running: bool,
    /// 本关累计物理子步（启动即从 0 开始）。
    pub substep: u64,
    /// 本关累计线拍。
    pub wire_step: u64,
    /// 每几个物理子步走一个线拍。
    pub substeps_per_wire: u64,
    /// 上一次取样点是否亮（用于取上升沿）。
    probe_lit: bool,
    /// 已经发出过的请求时刻（物理子步），用于验收与逐拍记录。
    pub requests_at: Vec<u64>,
    pub stop: Option<StopReason>,
}

impl Clock {
    /// 本关的固定板：`x=4..9, y=5..10` 的空心环，缺口 `(6,5)`，
    /// HEAD `(4,5)`、TAIL `(4,6)`、取样点 `(9,10)`。
    pub fn default_ring() -> Self {
        Self::ring(4, 5, 6, (6, 5), (4, 5), (4, 6), (9, 10), 3)
    }

    pub fn ring(
        x0: i32,
        y0: i32,
        size: i32,
        gap: Cell,
        head: Cell,
        tail: Cell,
        probe: Cell,
        substeps_per_wire: u64,
    ) -> Self {
        let cells = ring_cells(x0, y0, size, gap);
        Self {
            rules: WireRules::with_cells(cells),
            gap,
            filled: false,
            head,
            tail,
            probe,
            state: BTreeMap::new(),
            running: false,
            substep: 0,
            wire_step: 0,
            substeps_per_wire: substeps_per_wire.max(1),
            probe_lit: false,
            requests_at: Vec::new(),
            stop: None,
        }
    }

    /// 可以启动了吗（缺口已补 + 头尾都在线上）。
    pub fn wired(&self) -> bool {
        self.filled
            && self.rules.cells.contains(&self.head)
            && self.rules.cells.contains(&self.tail)
            && self.rules.cells.contains(&self.probe)
    }

    /// 补上缺口。**不自动启动**（任务书：教学场只允许显式补线和显式启动）。
    pub fn fill_gap(&mut self) -> bool {
        if self.filled {
            return false;
        }
        self.rules.add(self.gap);
        self.filled = true;
        true
    }

    /// 显式启动一次。未接通会返回 `Err(NotWired)`。
    ///
    /// 启动总是从**初始相位**走（substep / wire_step 归零），所以「重新接通并
    /// 启动后从初始相位走，不能补发过去的请求」是结构上成立的，不靠额外标记。
    pub fn start(&mut self) -> Result<(), StopReason> {
        if !self.wired() {
            self.stop = Some(StopReason::NotWired);
            return Err(StopReason::NotWired);
        }
        self.substep = 0;
        self.wire_step = 0;
        self.requests_at.clear();
        self.state = seed(&self.rules, self.head, self.tail).unwrap_or_default();
        self.probe_lit = self.state.get(&self.probe) == Some(&HEAD);
        self.running = true;
        self.stop = None;
        Ok(())
    }

    /// 暂停保留相位。拆线、重新铺图后才重新播种。
    pub fn resume_or_start(&mut self) -> Result<(), StopReason> {
        if matches!(self.stop, Some(StopReason::Paused)) && self.wired() {
            self.running = true;
            self.stop = None;
            Ok(())
        } else {
            self.start()
        }
    }

    pub fn pause(&mut self) {
        if self.running {
            self.running = false;
            self.stop = Some(StopReason::Paused);
        }
    }

    /// 剪断一格（线被破坏 / 玩家拆线）。立刻停钟并清掉光点，但**保留**
    /// 到此刻为止的一切账（库存、两侧进度、Q）。
    pub fn break_at(&mut self, c: Cell) -> bool {
        if !self.rules.cells.contains(&c) {
            return false;
        }
        self.rules.remove(c);
        if c == self.gap {
            self.filled = false;
        }
        self.running = false;
        self.state.clear();
        self.probe_lit = false;
        self.stop = Some(StopReason::Broken);
        true
    }

    /// 推进**一个物理子步**。返回本子步取样点产生的上升沿（最多一个）。
    pub fn advance(&mut self) -> Option<Edge> {
        if !self.running {
            return None;
        }
        self.substep += 1;
        if self.substep % self.substeps_per_wire != 0 {
            return None;
        }
        self.wire_step += 1;
        self.state = step(&self.rules, &self.state);
        let lit = self.state.get(&self.probe) == Some(&HEAD);
        let edge = lit && !self.probe_lit;
        self.probe_lit = lit;
        if edge {
            self.requests_at.push(self.substep);
            Some(Edge {
                substep: self.substep,
                wire_step: self.wire_step,
                request: self.requests_at.len() as u64,
            })
        } else {
            None
        }
    }

    /// 全桥完成时调用：停钟（不剪线）。
    pub fn finish(&mut self) {
        self.running = false;
        self.stop = Some(StopReason::Complete);
    }

    /// 取样点在最近一拍是否亮着（给 UI 画「信号到没到」）。
    pub fn probe_on(&self) -> bool {
        self.state.get(&self.probe) == Some(&HEAD)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_preserves_phase_but_cut_restarts() {
        let mut c = Clock::default_ring();
        c.fill_gap();
        c.start().unwrap();
        for _ in 0..29 {
            assert!(c.advance().is_none());
        }
        c.pause();
        for _ in 0..40 {
            assert!(c.advance().is_none());
        }
        c.resume_or_start().unwrap();
        assert_eq!(c.advance().unwrap().substep, 30);
        c.break_at(c.gap);
        c.fill_gap();
        c.resume_or_start().unwrap();
        assert_eq!(c.substep, 0);
        assert!(c.requests_at.is_empty());
    }

    #[test]
    fn ring_has_twenty_conductors_and_one_gap() {
        let all = ring_cells(4, 5, 6, (6, 5));
        assert_eq!(all.len(), 19, "6×6 空心环 20 导体，缺口拿走一个");

        let path = ring_path(4, 5, 6, (6, 5));
        assert_eq!(path.len(), 19);
        assert_eq!(path[0], (4, 5), "从左桥头一侧的上边起点开始");
        assert_eq!(*path.last().unwrap(), (4, 6), "绕一圈回到 TAIL 位置");

        let mut c = Clock::default_ring();
        assert!(!c.wired());
        assert!(c.fill_gap());
        assert_eq!(c.rules.cells.len(), 20);
        assert!(c.wired());
    }

    /// 种子之后它必须**单向**跑：head 每拍沿环形路径前进一格，绝不原地分裂。
    ///
    /// 用**含缺口格**的完整顺序比对（缺口补上之后它就是一个完整的 20 格环）。
    #[test]
    fn seeded_ring_runs_one_way() {
        let mut c = Clock::default_ring();
        assert_eq!(ring_order(4, 5, 6).len(), 20);
        assert_eq!(
            ring_order(4, 5, 6)[10],
            (9, 10),
            "取样点是第 11 格（下标 10）"
        );
        c.fill_gap();
        c.start().unwrap();
        let path = ring_order(4, 5, 6);
        for k in 0..20 {
            assert_eq!(
                c.state.get(&path[k]).copied(),
                Some(HEAD),
                "第 {k} 拍的光点应在环形路径第 {k} 格"
            );
            assert_eq!(
                c.state.values().filter(|s| **s == HEAD).count(),
                1,
                "任何时刻都只能有一个光点（分裂会让整条环空掉）"
            );
            c.advance();
            c.advance();
            c.advance();
        }
    }

    /// 取样点上升沿：线拍 10、30、50…，对应物理子步 30、90、150…
    ///
    /// 第 12 次自动请求必须落在 **第 690 个物理子步**（任务书 5·A3）。
    #[test]
    fn probe_edges_land_on_expected_substeps() {
        let mut c = Clock::default_ring();
        c.fill_gap();
        c.start().unwrap();
        let mut edges = Vec::new();
        for _ in 0..900 {
            if let Some(e) = c.advance() {
                edges.push(e.substep);
            }
            if edges.len() == 12 {
                break;
            }
        }
        let want: Vec<u64> = (0..12).map(|i| 30 + i * 60).collect();
        assert_eq!(edges, want);
        assert_eq!(*edges.last().unwrap(), 690);
    }

    /// 缺口没补就启动 → 明确报错，不偷偷跑。
    #[test]
    fn start_without_gap_is_rejected() {
        let mut c = Clock::default_ring();
        assert_eq!(c.start(), Err(StopReason::NotWired));
        assert!(!c.running);
        assert!(c.state.is_empty());
    }

    /// 剪断立刻停钟、清光点，且不补发。
    #[test]
    fn breaking_stops_and_clears() {
        let mut c = Clock::default_ring();
        c.fill_gap();
        c.start().unwrap();
        for _ in 0..40 {
            c.advance();
        }
        assert!(c.running);
        assert!(c.break_at((8, 5)));
        assert!(!c.running);
        assert_eq!(c.stop, Some(StopReason::Broken));
        assert!(c.state.is_empty());
        assert_eq!(c.advance(), None);
    }

    /// 重新接通并启动后从初始相位走（不保留旧相位）。
    #[test]
    fn restart_resets_phase() {
        let mut c = Clock::default_ring();
        c.fill_gap();
        c.start().unwrap();
        for _ in 0..200 {
            c.advance();
        }
        let first_run = c.substep;
        assert!(first_run > 0);
        c.pause();
        c.start().unwrap();
        assert_eq!(c.substep, 0);
        assert_eq!(c.wire_step, 0);
        assert!(c.requests_at.is_empty());
        assert_eq!(c.state.get(&c.head), Some(&HEAD));
        assert_eq!(c.state.get(&c.tail), Some(&TAIL));
    }
}
