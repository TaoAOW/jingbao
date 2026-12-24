//! 折水成桥：关卡账本与「一次请求如何结算」。
//!
//! 这个模块是任务书第 3.2 节的实现，**不知道 Bevy、不知道 Python**。
//! 它只认识两样外部东西：
//!
//! * [`Cells`] —— 一个能读能写格子的东西（测试里是内存数组，游戏里是真网格）；
//! * [`Actors`] —— 「这一格是不是被活体占着」（防把人封进冰里）。
//!
//! 结算过程严格遵守任务书的五条：
//!
//! 1. 一次只结算一个请求，手动和时钟走**同一条**路径；
//! 2. 检查顺序固定：范围 → 射程 → 源是水 → 冷量 → 目标为空 → 活体；
//! 3. **成功之前绝不先扣料**（先校验完，再一次写完）；
//! 4. 失败只更新诊断，不扣料、不推进 k、不翻 Q、不跳格；
//! 5. Q 在一拍开始时锁定，结束时按 `Q' = Q ⊕ (OK ∧ 反馈接通)` 写回。

use std::collections::VecDeque;

use crate::engine::{MaterialId, ID_VOID};

use super::math::{self, Vec2i};
use super::wire::Clock;

/// 每侧要取的样本数（也是每侧井里的水格数）。
pub const SAMPLES: i32 = 6;
/// 每岸井里的水格数。
pub const WATER_PER_BANK: i32 = 6;
/// 本关共享的冷量。
pub const COLD_TOTAL: i32 = 12;
/// 首版射程：源到目标的**切比雪夫**距离上限（格）。
pub const MAX_RANGE: i32 = 12;
/// 左井的 x（局部）。
pub const LEFT_WELL_X: i32 = -2;
/// 右井的 x（局部）。
pub const RIGHT_WELL_X: i32 = 15;
/// 井口第一格的 y（局部）。
pub const WELL_TOP_Y: i32 = 2;
/// 关卡日志保留条数。
pub const LOG_CAP: usize = 64;
/// 推荐练习世界的原点（任务书 2）。
pub const DEFAULT_ORIGIN: (i32, i32) = (72, 42);
/// 时钟环左上角（局部）。
pub const RING_X: i32 = 4;
/// 时钟环左上角（局部）。
pub const RING_Y: i32 = 5;
/// 时钟环边长（格）—— 6×6 空心矩形，共 20 个导体。
pub const RING_SIZE: i32 = 6;
/// 环上的缺口（局部）。
pub const RING_GAP: (i32, i32) = (6, 5);
/// 显式启动时放 HEAD 的格（局部）。
pub const RING_HEAD: (i32, i32) = (4, 5);
/// 显式启动时放 TAIL 的格（局部）。
pub const RING_TAIL: (i32, i32) = (4, 6);
/// 取样点（局部）。无负载探针：只是读这一格，不增添邻边。
pub const RING_PROBE: (i32, i32) = (9, 10);
/// 每几个物理子步走一个线拍。
pub const SUBSTEPS_PER_WIRE: u64 = 3;

/// 按原点造出本关的时钟（环、缺口、头尾、取样点都换成世界坐标）。
pub fn clock_for(origin: (i32, i32)) -> Clock {
    let w = |c: (i32, i32)| (origin.0 + c.0, origin.1 + c.1);
    Clock::ring(
        origin.0 + RING_X,
        origin.1 + RING_Y,
        RING_SIZE,
        w(RING_GAP),
        w(RING_HEAD),
        w(RING_TAIL),
        w(RING_PROBE),
        SUBSTEPS_PER_WIRE,
    )
}

/// 记录里的格坐标。
pub type Cell = (i32, i32);

/// 桥的两侧。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub const ALL: [Side; 2] = [Side::Left, Side::Right];

    pub fn index(self) -> usize {
        match self {
            Side::Left => 0,
            Side::Right => 1,
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Side::Left => "左",
            Side::Right => "右",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Side::Left => "L",
            Side::Right => "R",
        }
    }
}

/// 一次请求的结果码。日志、UI、验收 JSON 共用这一套名字。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultCode {
    Ok,
    /// 该侧没装印（镜像卡还没确认）。
    Unbound,
    /// 该侧已经取满。
    SideDone,
    /// 全桥已经完成。
    Complete,
    /// 源或目标落到世界外面。
    OutOfBounds,
    /// 超出射程。
    TooFar,
    /// 源格不是水。
    NoWater,
    /// 冷量不足。
    NoCold,
    /// 目标格不是空的。
    Occupied,
    /// 目标格里站着活体。
    ActorBlocked,
}

impl ResultCode {
    pub fn name(self) -> &'static str {
        match self {
            ResultCode::Ok => "OK",
            ResultCode::Unbound => "UNBOUND",
            ResultCode::SideDone => "SIDE_DONE",
            ResultCode::Complete => "COMPLETE",
            ResultCode::OutOfBounds => "OUT_OF_BOUNDS",
            ResultCode::TooFar => "TOO_FAR",
            ResultCode::NoWater => "NO_WATER",
            ResultCode::NoCold => "NO_COLD",
            ResultCode::Occupied => "OCCUPIED",
            ResultCode::ActorBlocked => "ACTOR_BLOCKED",
        }
    }

    pub fn ok(self) -> bool {
        self == ResultCode::Ok
    }

    /// 玩家看得懂的一句话（UI 用；不替代日志）。
    pub fn hint(self) -> &'static str {
        match self {
            ResultCode::Ok => "结冰成功",
            ResultCode::Unbound => "这一侧还没装印",
            ResultCode::SideDone => "这一侧已经取满",
            ResultCode::Complete => "全桥已完成",
            ResultCode::OutOfBounds => "落点在世界之外",
            ResultCode::TooFar => "超出射程",
            ResultCode::NoWater => "源格没有水",
            ResultCode::NoCold => "没有冷量了",
            ResultCode::Occupied => "落点不是空的",
            ResultCode::ActorBlocked => "落点站着人",
        }
    }
}

/// 请求的起因。手动和时钟走同一条结算路径，但日志要能区分。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// 玩家点了印（「试施」）。
    Manual,
    /// 脉线取样点送来的。
    Clock,
    /// 单步注入（只给测试/调试用，**不能冒充**真实时钟的验收）。
    Debug,
}

impl Cause {
    pub fn text(self) -> &'static str {
        match self {
            Cause::Manual => "手动",
            Cause::Clock => "时钟",
            Cause::Debug => "注入",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Cause::Manual => "manual",
            Cause::Clock => "clock",
            Cause::Debug => "debug",
        }
    }
}

/// 本关用到的元素 id。
#[derive(Clone, Copy, Debug)]
pub struct MatSet {
    pub water: MaterialId,
    pub ice: MaterialId,
    pub stone: MaterialId,
    pub wire: MaterialId,
    pub spark: MaterialId,
    pub tail: MaterialId,
}

impl MatSet {
    /// 从元素表按名字取。缺任何一个都返回 `Err(缺哪个)` —— 不静默当成空气，
    /// 因为「画了一座看不见的桥」比「报错」难查得多。
    pub fn resolve(mats: &crate::engine::MaterialRegistry) -> Result<Self, String> {
        let mut missing: Vec<String> = Vec::new();
        let mut need = |name: &str| -> MaterialId {
            let id = mats.id_or_void(name);
            if id == ID_VOID && name != "air" {
                missing.push(name.to_string());
            }
            id
        };
        let water = need("water");
        let ice = need("ice");
        let stone = need("stone");
        let wire = need("wire");
        let spark = need("spark");
        let tail = need("tail");
        if missing.is_empty() {
            Ok(Self {
                water,
                ice,
                stone,
                wire,
                spark,
                tail,
            })
        } else {
            Err(missing.join(", "))
        }
    }
}

/// 一个能读能写格子的东西。`None` = 世界外面。
pub trait Cells {
    fn get(&self, x: i32, y: i32) -> Option<MaterialId>;
    fn set(&mut self, x: i32, y: i32, id: MaterialId);
}

/// 「这一格是不是被活体占着」。
pub trait Actors {
    fn blocks(&self, x: i32, y: i32) -> bool;
}

/// 没有活体（无窗口测试用）。
pub struct NoActors;

impl Actors for NoActors {
    fn blocks(&self, _x: i32, _y: i32) -> bool {
        false
    }
}

/// 内存网格：无窗口测试与验收数据用。
pub struct MemGrid {
    pub w: i32,
    pub h: i32,
    pub cells: Vec<MaterialId>,
}

impl MemGrid {
    pub fn new(w: i32, h: i32) -> Self {
        Self {
            w: w.max(1),
            h: h.max(1),
            cells: vec![ID_VOID; (w.max(1) * h.max(1)) as usize],
        }
    }

    pub fn fill_rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, id: MaterialId) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                self.set(x, y, id);
            }
        }
    }

    pub fn count(&self, id: MaterialId) -> usize {
        self.cells.iter().filter(|c| **c == id).count()
    }
}

impl Cells for MemGrid {
    fn get(&self, x: i32, y: i32) -> Option<MaterialId> {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return None;
        }
        Some(self.cells[(y * self.w + x) as usize])
    }

    fn set(&mut self, x: i32, y: i32, id: MaterialId) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        self.cells[(y * self.w + x) as usize] = id;
    }
}

/// 一次请求的**几何计划**。预览和真实提交拿到的是同一个值。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub side: Side,
    /// 本次取第几个样本（0..5）。
    pub k: i32,
    pub source: Cell,
    pub target: Cell,
}

/// 一次请求的记录（日志 + 逐拍验收共用）。
#[derive(Clone, Copy, Debug)]
pub struct RequestRecord {
    pub seq: u64,
    pub cause: Cause,
    pub substep: u64,
    pub wire_step: u64,
    pub q_before: bool,
    pub q_after: bool,
    pub side: Side,
    pub source: Cell,
    pub target: Cell,
    pub result: ResultCode,
    pub water: i32,
    pub cold: i32,
    /// 两侧进度（左, 右），记录**结算之后**的值。
    pub k: [i32; 2],
}

impl RequestRecord {
    /// 逐拍记录的 CSV 列名。
    pub fn csv_columns() -> &'static str {
        "seq,cause,substep,wire_step,q_before,q_after,side,source_x,source_y,target_x,target_y,result,water,cold,k_left,k_right"
    }

    /// 逐拍 CSV 行。**坐标是局部的**（任务书 2：「UI、日志与测试数据都显示局部坐标」）。
    pub fn to_csv(&self, origin: (i32, i32)) -> String {
        format!(
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            self.seq,
            self.cause.tag(),
            self.substep,
            self.wire_step,
            u8::from(self.q_before),
            u8::from(self.q_after),
            self.side.tag(),
            self.source.0 - origin.0,
            self.source.1 - origin.1,
            self.target.0 - origin.0,
            self.target.1 - origin.1,
            self.result.name(),
            self.water,
            self.cold,
            self.k[0],
            self.k[1],
        )
    }
}

/// 预览结果：落点 + 现在提交会得到什么结果。**只读**。
#[derive(Clone, Copy, Debug)]
pub struct Preview {
    pub plan: Result<Plan, ResultCode>,
    pub result: ResultCode,
}

impl Preview {
    pub fn target(&self) -> Option<Cell> {
        self.plan.ok().map(|p| p.target)
    }
}

/// 关卡参数（决定地形与初始账）。
#[derive(Clone, Copy, Debug)]
pub struct LabParams {
    pub origin: (i32, i32),
    pub h: i32,
    pub cold: i32,
    pub feedback: bool,
    /// 中央岩石的闭区间 `((x0, y0), (x1, y1))`（局部坐标）。
    pub rock: ((i32, i32), (i32, i32)),
    /// 桥面候选区间（局部 x 闭区间）。
    pub span: (i32, i32),
    /// 开局是否已经装好镜像印。
    pub mirror_installed: bool,
    pub water_per_bank: i32,
}

impl Default for LabParams {
    fn default() -> Self {
        Self {
            origin: DEFAULT_ORIGIN,
            h: 0,
            cold: COLD_TOTAL,
            feedback: true,
            rock: ((5, -1), (8, 2)),
            span: math::BRIDGE_SPAN,
            mirror_installed: true,
            water_per_bank: WATER_PER_BANK,
        }
    }
}

/// 折水成桥的一局。
#[derive(Clone, Debug)]
pub struct Lab {
    pub params: LabParams,
    /// 图纸参数：拱高（0..3）。
    pub h: i32,
    /// 分路器状态 Q。
    pub q: bool,
    /// 反馈端是否接通。
    pub feedback: bool,
    /// 右岸镜像印是否已就位。
    pub mirror_installed: bool,
    /// 每岸剩余水格。
    pub water: [i32; 2],
    /// 剩余冷量。
    pub cold: i32,
    /// 已造的冰格数。
    pub ice: i32,
    /// 被测试夹具「暂扣」的水（外部账本，回填时冲销）。
    pub held: i32,
    held_at: std::collections::BTreeSet<Cell>,
    /// 每侧进度：下一个待取样本。
    pub k: [i32; 2],
    /// 是否已合龙。
    pub complete: bool,
    pub clock: Clock,
    pub log: VecDeque<RequestRecord>,
    pub seq: u64,
    pub last: Option<RequestRecord>,
    /// 初始冷量（守恒断言用）。
    pub cold_initial: i32,
    /// 初始每岸水格（守恒断言用）。
    pub water_initial: [i32; 2],
}

impl Lab {
    pub fn new(params: LabParams) -> Self {
        Self {
            params,
            h: params.h,
            q: false,
            feedback: params.feedback,
            mirror_installed: params.mirror_installed,
            water: [params.water_per_bank, params.water_per_bank],
            cold: params.cold,
            ice: 0,
            held: 0,
            held_at: Default::default(),
            k: [0, 0],
            complete: false,
            clock: clock_for(params.origin),
            log: VecDeque::new(),
            seq: 0,
            last: None,
            cold_initial: params.cold,
            water_initial: [params.water_per_bank, params.water_per_bank],
        }
    }

    /// 局部坐标 → 世界坐标。
    pub fn world(&self, p: Vec2i) -> Cell {
        (self.params.origin.0 + p.x, self.params.origin.1 + p.y)
    }

    /// 世界坐标 → 局部坐标。
    pub fn local(&self, c: Cell) -> Vec2i {
        Vec2i::new(c.0 - self.params.origin.0, c.1 - self.params.origin.1)
    }

    /// 左侧井口第 `k` 格的局部坐标。
    pub fn left_well_local(&self, k: i32) -> Vec2i {
        Vec2i::new(LEFT_WELL_X, WELL_TOP_Y + k)
    }

    /// 右侧井口第 `k` 格的局部坐标。
    pub fn right_well_local(&self, k: i32) -> Vec2i {
        Vec2i::new(RIGHT_WELL_X, WELL_TOP_Y + k)
    }

    /// 源格（世界坐标）。**这就是印绑定的井口库存位置。**
    pub fn source(&self, side: Side) -> Cell {
        let k = self.k[side.index()];
        match side {
            Side::Left => self.world(self.left_well_local(k)),
            Side::Right => self.world(self.right_well_local(k)),
        }
    }

    /// 平面点（局部）：`p = (0, k)`，两侧分别经基础卡 / 镜像卡。
    pub fn plane(&self, side: Side) -> Vec2i {
        let p = Vec2i::new(0, self.k[side.index()]);
        math::plane_point(p, side == Side::Right).unwrap_or(Vec2i::new(0, 0))
    }

    /// 平面点（指定 k）经拱形修正后的世界坐标。预览用，不依赖当前进度。
    pub fn target_for(&self, side: Side, k: i32) -> Result<Cell, ResultCode> {
        self.target_at_height(side, k, self.h)
    }

    /// 在不改动施工图的情况下试算另一条拱线。
    pub fn target_at_height(&self, side: Side, k: i32, h: i32) -> Result<Cell, ResultCode> {
        let p = Vec2i::new(0, k);
        let plane = math::plane_point(p, side == Side::Right).ok_or(ResultCode::OutOfBounds)?;
        let arch = math::arch_target(self.params.span.0, self.params.span.1, h, plane)
            .map_err(|_| ResultCode::OutOfBounds)?;
        Ok(self.world(arch))
    }

    /// 几何计划：这一步要取哪格的料、放到哪一格。
    ///
    /// **不查地形**（任务书：「必须先算真实落点，再查地形」）。
    pub fn plan(&self, side: Side) -> Result<Plan, ResultCode> {
        if self.complete {
            return Err(ResultCode::Complete);
        }
        if side == Side::Right && !self.mirror_installed {
            return Err(ResultCode::Unbound);
        }
        let k = self.k[side.index()];
        if k >= SAMPLES {
            return Err(ResultCode::SideDone);
        }
        Ok(Plan {
            side,
            k,
            source: self.source(side),
            target: self.target_for(side, k)?,
        })
    }

    /// 检查一个计划能否提交。顺序固定（任务书 3.2 第 2 条）。
    pub fn check(
        &self,
        cells: &impl Cells,
        mats: &MatSet,
        actors: &impl Actors,
        plan: &Plan,
    ) -> ResultCode {
        let src = cells.get(plan.source.0, plan.source.1);
        let dst = cells.get(plan.target.0, plan.target.1);
        if src.is_none() || dst.is_none() {
            return ResultCode::OutOfBounds;
        }
        let dx = (plan.target.0 - plan.source.0).abs();
        let dy = (plan.target.1 - plan.source.1).abs();
        if dx.max(dy) > MAX_RANGE {
            return ResultCode::TooFar;
        }
        if src != Some(mats.water) {
            return ResultCode::NoWater;
        }
        if self.cold <= 0 {
            return ResultCode::NoCold;
        }
        if dst != Some(ID_VOID) {
            return ResultCode::Occupied;
        }
        if actors.blocks(plan.target.0, plan.target.1) {
            return ResultCode::ActorBlocked;
        }
        ResultCode::Ok
    }

    /// 只读预览：玩家看到的就是「如果现在点下去会怎样」。
    ///
    /// 反复调用**不改变任何状态**（任务书 7：重复预览 1000 次，世界、库存、
    /// Q、随机状态都不变）。这一点由签名保证 —— 它拿的是 `&self`。
    pub fn preview(
        &self,
        side: Side,
        cells: &impl Cells,
        mats: &MatSet,
        actors: &impl Actors,
    ) -> Preview {
        match self.plan(side) {
            Err(code) => Preview {
                plan: Err(code),
                result: code,
            },
            Ok(plan) => {
                let result = self.check(cells, mats, actors, &plan);
                Preview {
                    plan: Ok(plan),
                    result,
                }
            }
        }
    }

    /// 提交一次请求。**成功之前不扣任何材料。**
    ///
    /// `edge` 是时钟拍送来的时刻（手动请求传 `None`）。
    pub fn request(
        &mut self,
        cells: &mut impl Cells,
        mats: &MatSet,
        actors: &impl Actors,
        side: Side,
        cause: Cause,
        edge: Option<super::wire::Edge>,
    ) -> RequestRecord {
        // 一拍开始时锁定旧 Q。
        let q_before = self.q;
        let seq = self.seq + 1;
        let source = self.source(side);

        let (result, target) = match self.plan(side) {
            Err(code) => (code, source),
            Ok(plan) => {
                let code = self.check(cells, mats, actors, &plan);
                if code.ok() {
                    cells.set(plan.source.0, plan.source.1, ID_VOID);
                    cells.set(plan.target.0, plan.target.1, mats.ice);
                    self.water[side.index()] -= 1;
                    self.cold -= 1;
                    self.ice += 1;
                    self.k[side.index()] += 1;
                }
                (code, plan.target)
            }
        };

        // 结束时按 GF(2) 规则更新 Q：新 Q 只给下一次请求读。
        if result.ok() {
            self.q ^= self.feedback;
        }
        let (substep, wire_step) = match edge {
            Some(e) => (e.substep, e.wire_step),
            None => (self.clock.substep, self.clock.wire_step),
        };
        let rec = RequestRecord {
            seq,
            cause,
            substep,
            wire_step,
            q_before,
            q_after: self.q,
            side,
            source,
            target,
            result,
            water: self.water[0] + self.water[1],
            cold: self.cold,
            k: self.k,
        };
        self.seq = seq;
        self.last = Some(rec);
        self.log.push_back(rec);
        while self.log.len() > LOG_CAP {
            self.log.pop_front();
        }

        if result.ok() {
            self.refresh_complete(cells, mats);
        }
        rec
    }

    /// 全桥 12 个目标格是否都真的成了冰。
    ///
    /// **不从计数推断**：任务书 3.2 第 4 条要求「若后续目标已被破坏，完成判定
    /// 应复核全桥占用并提示修复，不能因为计数满了就宣布成功」。
    pub fn refresh_complete(&mut self, cells: &impl Cells, mats: &MatSet) {
        if self.k[0] < SAMPLES || self.k[1] < SAMPLES {
            self.complete = false;
            return;
        }
        let mut all = true;
        'outer: for side in Side::ALL {
            for k in 0..SAMPLES {
                let Ok(cell) = self.target_for(side, k) else {
                    all = false;
                    break 'outer;
                };
                if cells.get(cell.0, cell.1) != Some(mats.ice) {
                    all = false;
                    break 'outer;
                }
            }
        }
        self.complete = all;
        if all {
            self.clock.finish();
        }
    }

    /// 时钟来的一拍：按 Q 选边，再走同一个结算函数。
    pub fn clock_request(
        &mut self,
        cells: &mut impl Cells,
        mats: &MatSet,
        actors: &impl Actors,
        edge: super::wire::Edge,
    ) -> RequestRecord {
        let side = if self.q { Side::Right } else { Side::Left };
        let rec = self.request(cells, mats, actors, side, Cause::Clock, Some(edge));
        if self.complete {
            self.clock.finish();
        } else if matches!(rec.result, ResultCode::SideDone | ResultCode::Unbound) {
            // 该侧满了 / 没装印：停钟等玩家改接线，**不偷偷轮询另一侧**。
            self.clock.pause();
        }
        rec
    }

    /// 守恒断言：水 + 暂扣 + 冰 = 12，冷量 + 冰 = 12。
    pub fn ledger_balanced(&self) -> bool {
        let water = self.water[0] + self.water[1];
        let water0 = self.water_initial[0] + self.water_initial[1];
        water + self.held + self.ice == water0 && self.cold + self.ice == self.cold_initial
    }

    /// 本局汇总（验收 JSON / HUD 用）。
    pub fn summary(&self) -> LabSummary {
        // 日志只保留最近 64 拍，不能用来统计整局。
        let ok = self.ice;
        LabSummary {
            ok,
            ice: self.ice,
            water: self.water[0] + self.water[1],
            cold: self.cold,
            q: u8::from(self.q),
            k: self.k,
            complete: self.complete,
            requests: self.seq,
            clock_stop: self.clock.stop.map(|s| s.text()),
            requests_at: self.clock.requests_at.clone(),
            balanced: self.ledger_balanced(),
        }
    }

    /// 停钟原因（UI 用）。
    pub fn clock_stop_text(&self) -> &'static str {
        match self.clock.stop {
            Some(s) => s.text(),
            None => {
                if self.clock.running {
                    "运行中"
                } else {
                    "待启动"
                }
            }
        }
    }

    /// 测试夹具：暂扣某一井口格的水（断供用例）。
    ///
    /// 水**进了外部账本**（`held`），不是凭空消失 —— 回填时冲销。
    /// 返回 true 表示真的扣到了一格水。
    pub fn withdraw(&mut self, cells: &mut impl Cells, mats: &MatSet, cell: Cell) -> bool {
        if !(0..self.params.water_per_bank).any(|i| {
            cell == self.world(self.left_well_local(i))
                || cell == self.world(self.right_well_local(i))
        }) || cells.get(cell.0, cell.1) != Some(mats.water)
            || !self.held_at.insert(cell)
        {
            return false;
        }
        cells.set(cell.0, cell.1, ID_VOID);
        let side = if cell.0 >= self.params.origin.0 + 13 {
            1
        } else {
            0
        };
        self.water[side] -= 1;
        self.held += 1;
        true
    }

    /// 测试夹具：把暂扣的水放回同一格。
    pub fn restore(&mut self, cells: &mut impl Cells, mats: &MatSet, cell: Cell) -> bool {
        if cells.get(cell.0, cell.1) != Some(ID_VOID) || !self.held_at.remove(&cell) {
            return false;
        }
        cells.set(cell.0, cell.1, mats.water);
        let side = if cell.0 >= self.params.origin.0 + 13 {
            1
        } else {
            0
        };
        self.water[side] += 1;
        self.held -= 1;
        true
    }

    /// 重试：只重置本关实例的账与进度，**保留图纸与接线**
    /// （任务书 1：「保留图纸和接线」，05：「不得暗中挪动已铺的冰」）。
    pub fn retry(&mut self) {
        let params = self.params;
        let h = self.h;
        let mirror = self.mirror_installed;
        let feedback = self.feedback;
        let gap_filled = self.clock.filled;
        *self = Lab::new(params);
        self.h = h;
        self.mirror_installed = mirror;
        self.feedback = feedback;
        if gap_filled {
            self.clock.fill_gap();
        }
    }

    /// 外部触发停钟（例如玩家把环剪了）。
    pub fn stop_clock(&mut self, cell: Cell) {
        self.clock.break_at(cell);
    }
}

/// 汇总（验收 JSON / HUD 用）。
#[derive(Clone, Debug)]
pub struct LabSummary {
    pub ok: i32,
    pub ice: i32,
    pub water: i32,
    pub cold: i32,
    pub q: u8,
    pub k: [i32; 2],
    pub complete: bool,
    pub requests: u64,
    pub clock_stop: Option<&'static str>,
    pub requests_at: Vec<u64>,
    pub balanced: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matset() -> MatSet {
        MatSet {
            water: 2,
            ice: 3,
            stone: 1,
            wire: 4,
            spark: 5,
            tail: 6,
        }
    }

    fn params(h: i32) -> LabParams {
        LabParams {
            h,
            ..LabParams::default()
        }
    }

    /// 验收用的固定板：160×96、原点 (72,42)，按任务的初态铺一次。
    fn board(p: LabParams) -> (Lab, MemGrid, MatSet) {
        let mats = matset();
        let mut g = MemGrid::new(160, 96);
        let lab = Lab::new(p);
        crate::bridge::scene::build(&mut g, &mats, &lab.params);
        (lab, g, mats)
    }

    #[test]
    fn failures_do_not_erase_earlier_successes() {
        let (mut lab, mut g, m) = board(params(0));
        for _ in 0..LOG_CAP + 12 {
            let side = if lab.q { Side::Right } else { Side::Left };
            lab.request(&mut g, &m, &NoActors, side, Cause::Debug, None);
        }
        assert_eq!(lab.log.len(), LOG_CAP);
        assert_eq!(lab.summary().ok, 8);
        assert!(lab.ledger_balanced());
    }

    #[test]
    fn held_water_requires_original_well_cell() {
        let (mut lab, mut g, m) = board(params(2));
        let src = lab.source(Side::Right);
        assert!(lab.withdraw(&mut g, &m, src));
        assert!(!lab.restore(&mut g, &m, (-1, 0)));
        assert!(!lab.restore(&mut g, &m, lab.target_for(Side::Left, 0).unwrap()));
        assert_eq!(lab.held, 1);
        assert!(lab.restore(&mut g, &m, src));
        assert!(!lab.restore(&mut g, &m, src));
        assert!(lab.ledger_balanced());
    }

    #[test]
    fn try_another_height_without_changing_plan() {
        let (lab, _, _) = board(params(0));
        let flat = lab.target_for(Side::Left, 4).unwrap();
        let arch = lab.target_at_height(Side::Left, 4, 2).unwrap();
        assert_eq!((flat.0, flat.1 - 2), arch);
        assert_eq!(flat, lab.target_for(Side::Left, 4).unwrap());
    }

    #[test]
    fn plan_matches_affine_and_arch() {
        let (lab, _g, _m) = board(params(2));
        let p0 = lab.plan(Side::Left).unwrap();
        assert_eq!(p0.source, (70, 44), "左源 = O + (−2,2)");
        assert_eq!(p0.target, (73, 42), "左目标 = O + (1,0)");
        let p1 = lab.plan(Side::Right).unwrap();
        assert_eq!(p1.source, (87, 44));
        assert_eq!(p1.target, (84, 42), "右目标 = O + (12,0)");
    }

    /// 四档拱高：h=0/1 前 8 次成功后撞岩；h=2/3 全部通过。
    #[test]
    fn arch_cases_match_acceptance_data() {
        let expect = [
            (0, 8, ResultCode::Occupied, [4, 4]),
            (1, 8, ResultCode::Occupied, [4, 4]),
            (2, 12, ResultCode::Ok, [6, 6]),
            (3, 12, ResultCode::Ok, [6, 6]),
        ];
        for (h, ok_want, fail_want, k_want) in expect {
            let (mut lab, mut g, m) = board(params(h));
            let mut last = ResultCode::Ok;
            for _ in 0..12 {
                let side = if lab.q { Side::Right } else { Side::Left };
                last = lab
                    .request(&mut g, &m, &NoActors, side, Cause::Debug, None)
                    .result;
            }
            let s = lab.summary();
            assert_eq!(s.ok, ok_want, "h={h} 成功数");
            assert_eq!(s.k, k_want, "h={h} 进度");
            assert_eq!(last, fail_want, "h={h} 最后一次结果");
            assert_eq!(s.complete, ok_want == 12, "h={h} 合龙与否");
            assert_eq!(s.water, 12 - s.ok, "水账");
            assert_eq!(s.cold, 12 - s.ok, "冷量账");
            assert!(s.balanced, "守恒断言");
        }
    }

    /// h=2 的完整逐拍表（与 bridge-cases.json 的 trace_arch_2 对齐）。
    #[test]
    fn arch_two_trace_matches() {
        let (mut lab, mut g, m) = board(params(2));
        let want: [(i32, i32, i32, i32, u8); 12] = [
            (-2, 2, 1, 0, 1),
            (15, 2, 12, 0, 0),
            (-2, 3, 2, -1, 1),
            (15, 3, 11, -1, 0),
            (-2, 4, 3, -1, 1),
            (15, 4, 10, -1, 0),
            (-2, 5, 4, -2, 1),
            (15, 5, 9, -2, 0),
            (-2, 6, 5, -2, 1),
            (15, 6, 8, -2, 0),
            (-2, 7, 6, -2, 1),
            (15, 7, 7, -2, 0),
        ];
        for (i, (sx, sy, tx, ty, q)) in want.iter().enumerate() {
            let side = if lab.q { Side::Right } else { Side::Left };
            let rec = lab.request(&mut g, &m, &NoActors, side, Cause::Debug, None);
            assert_eq!(rec.seq, i as u64 + 1);
            assert_eq!(
                lab.local(rec.source),
                Vec2i::new(*sx, *sy),
                "第 {} 拍源格",
                i + 1
            );
            assert_eq!(
                lab.local(rec.target),
                Vec2i::new(*tx, *ty),
                "第 {} 拍目标格",
                i + 1
            );
            assert_eq!(u8::from(rec.q_after), *q, "第 {} 拍 Q", i + 1);
            assert_eq!(rec.cold, 11 - i as i32, "第 {} 拍冷量", i + 1);
        }
    }

    /// 反馈端拔掉：只向左送，左侧满了报 SIDE_DONE，**不偷偷轮询右侧**。
    #[test]
    fn feedback_disconnected_only_feeds_left() {
        let p = LabParams {
            feedback: false,
            ..params(2)
        };
        let (mut lab, mut g, m) = board(p);
        let mut last = ResultCode::Ok;
        for _ in 0..12 {
            let side = if lab.q { Side::Right } else { Side::Left };
            last = lab
                .request(&mut g, &m, &NoActors, side, Cause::Debug, None)
                .result;
        }
        let s = lab.summary();
        assert_eq!(s.ok, 6);
        assert_eq!(last, ResultCode::SideDone);
        assert_eq!(s.k, [6, 0]);
        assert_eq!(s.q, 0);
        assert_eq!(s.water, 6);
    }

    /// 抽走右井首滴：L:OK, R:NO_WATER, R:NO_WATER, R:OK，Q 走 1,1,1,0。
    #[test]
    fn missing_first_right_drop_trace() {
        let (mut lab, mut g, m) = board(params(2));
        let top = lab.world(lab.right_well_local(0));
        assert!(lab.withdraw(&mut g, &m, top), "第 1 拍前应能扣到右井首滴");

        let want = ["OK", "NO_WATER", "NO_WATER", "OK"];
        let mut q_after = Vec::new();
        for (i, want) in want.iter().enumerate() {
            if i == 3 {
                assert!(lab.restore(&mut g, &m, top), "第 4 拍前应能把水放回");
            }
            let side = if lab.q { Side::Right } else { Side::Left };
            let rec = lab.request(&mut g, &m, &NoActors, side, Cause::Debug, None);
            assert_eq!(rec.result.name(), *want, "第 {} 拍", i + 1);
            q_after.push(u8::from(rec.q_after));
        }
        assert_eq!(q_after, vec![1, 1, 1, 0]);
        let s = lab.summary();
        assert_eq!(s.ok, 2);
        assert_eq!(s.ice, 2);
        assert_eq!(s.water, 10);
        assert_eq!(s.k, [1, 1]);
        assert!(s.balanced, "暂扣 / 回填的账必须平衡");
    }

    /// 冷量为 0：明确 NO_COLD，不扣水不造冰。
    #[test]
    fn no_cold_is_explicit() {
        let p = LabParams {
            cold: 0,
            ..params(2)
        };
        let (mut lab, mut g, m) = board(p);
        let rec = lab.request(&mut g, &m, &NoActors, Side::Left, Cause::Debug, None);
        assert_eq!(rec.result, ResultCode::NoCold);
        let s = lab.summary();
        assert_eq!(s.ice, 0);
        assert_eq!(s.water, 12);
        assert_eq!(s.k, [0, 0]);
        assert_eq!(s.q, 0);
    }

    /// 降低岩石：h=1 也能全部通过（不允许把「只有 h=2 才过」写死）。
    #[test]
    fn lower_rock_lets_arch_one_pass() {
        let p = LabParams {
            h: 1,
            rock: ((5, 0), (8, 2)),
            ..params(1)
        };
        let (mut lab, mut g, m) = board(p);
        for _ in 0..12 {
            let side = if lab.q { Side::Right } else { Side::Left };
            lab.request(&mut g, &m, &NoActors, side, Cause::Debug, None);
        }
        let s = lab.summary();
        assert_eq!(s.ok, 12);
        assert!(s.complete);
    }

    /// 预览必须只读：重复 1000 次，账与网格一个字节都不变。
    #[test]
    fn preview_is_read_only() {
        let (lab, g, m) = board(params(2));
        let before = (lab.water, lab.cold, lab.k, lab.q, lab.ice);
        let cells_before = g.cells.clone();
        for _ in 0..1000 {
            let pv = lab.preview(Side::Left, &g, &m, &NoActors);
            assert_eq!(pv.result, ResultCode::Ok);
            assert_eq!(pv.target(), Some((73, 42)));
        }
        assert_eq!((lab.water, lab.cold, lab.k, lab.q, lab.ice), before);
        assert_eq!(g.cells, cells_before);
    }

    /// 预览与真实提交必须落在**同一格**（同一个函数算出来的）。
    #[test]
    fn preview_target_equals_commit_target() {
        let (mut lab, mut g, m) = board(params(2));
        let pv = lab.preview(Side::Left, &g, &m, &NoActors);
        let rec = lab.request(&mut g, &m, &NoActors, Side::Left, Cause::Manual, None);
        assert_eq!(pv.target(), Some(rec.target));
    }

    /// 活体挡在落点上：拒绝，且不扣料。
    #[test]
    fn actor_blocks_settlement() {
        struct One(Cell);
        impl Actors for One {
            fn blocks(&self, x: i32, y: i32) -> bool {
                x == self.0 .0 && y == self.0 .1
            }
        }
        let (mut lab, mut g, m) = board(params(2));
        let target = lab.plan(Side::Left).unwrap().target;
        let rec = lab.request(&mut g, &m, &One(target), Side::Left, Cause::Manual, None);
        assert_eq!(rec.result, ResultCode::ActorBlocked);
        assert_eq!(lab.ice, 0);
        assert_eq!(lab.water, [6, 6]);
        assert_eq!(lab.cold, 12);
    }

    /// 重试：账回到初态，图纸（h）与接线（缺口已补）保留。
    #[test]
    fn retry_keeps_blueprint_and_wiring() {
        let (mut lab, mut g, m) = board(params(2));
        lab.clock.fill_gap();
        lab.request(&mut g, &m, &NoActors, Side::Left, Cause::Manual, None);
        assert_eq!(lab.ice, 1);
        lab.retry();
        assert_eq!(lab.ice, 0);
        assert_eq!(lab.water, [6, 6]);
        assert_eq!(lab.k, [0, 0]);
        assert_eq!(lab.h, 2, "图纸保留");
        assert!(lab.clock.filled, "接线保留");
    }
}
