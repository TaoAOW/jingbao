//! 引擎内核：网格 + 元素表 + 元胞模拟。
//!
//! 内核完全不知道 Python 的存在——Python 只在「启动时装配」和「少量回调」
//! 这两个时刻介入。这条边界是本项目最重要的设计约束。

pub mod grid;
pub mod material;
pub mod sim;

use bevy::prelude::*;
use std::sync::{Arc, Mutex, MutexGuard};

pub use grid::Grid;
pub use material::{MaterialDef, MaterialId, MaterialRegistry, MatterState, ID_VOID};
pub use sim::StepStats;

use crate::audio::Audio;
use crate::ui::UiModel;

/// 脚本要求内核做的一件事。
///
/// # 为什么要有这个队列
///
/// 「清空世界」「暂停」「换笔刷半径」「选中某个元素」这些状态活在 **Bevy 资源**
/// 里（`SimCtl` / `Brush` / `Selection`），而脚本只能碰 `World`。
///
/// 让脚本直接拿到 Bevy 资源是最坏的选择：两边会互相持有、生命周期纠缠、
/// 还会把「内核」和「游戏外壳」焊死。所以这里只开一条**单向命令通道**：
/// 脚本往里排一条意图，`main.rs` 在下一帧统一执行。
///
/// 好处是显而易见的：
/// * 脚本永远改不到非法状态（半径会被夹、选择会检查元素是否存在）；
/// * 命令在固定的时机、以固定的顺序生效，不会在模拟中途把状态改坏；
/// * 想在 Rust 侧记录 / 回放 / 撤销这些操作，只要看这一个队列。
#[derive(Clone, Debug, PartialEq)]
pub enum WorldRequest {
    /// 清空并重跑 `on_start`（重建初始地形）。
    RebuildTerrain,
    SetPaused(bool),
    SetBrushRadius(f32),
    /// 把元素选择切到这个名字。不存在就忽略并打日志。
    SelectMaterial(String),
    /// 开关脚本 UI 面板（等价于按 `Esc`）。
    SetUiOpen(bool),
    /// 停掉**全部**正在响的声音（含循环的背景音乐）。
    ///
    /// 给「声音总开关」用：只停掉有编号的那一次播放（`stop`）管不住
    /// 热重载后丢掉了编号的循环音乐，所以需要一条能清场的命令。
    StopAllSounds,
    /// **脚本请求热重载自己**（等价于按 `F5`）。
    ///
    /// 存在的理由：脚本要「生成一段新脚本来描述新东西」时，写完文件必须让内核
    /// 重新加载才能生效 —— 而脚本自己没法重启加载流程，只能排个请求给内核。
    /// 这一条把「AI 造元素」那个闭环的最后一环接上了。
    ///
    /// 注意它是**异步**的：请求排队后，本帧稍晚才真正重载，重载完脚本的
    /// 模块级状态会全部重置。触发重载的那段逻辑不能把收尾信息存在模块变量里。
    ReloadScripts,
}

/// 脚本能读的「按住」按键，**顺序即位号**。
///
/// 为什么只开放这几个：`Tab/E/Q` 是选元素、`[` `]` 是笔刷、`X/C/N/R/F5` 是工具键，
/// 它们都有主了。这里只放「方向 / 跳跃 / 加速」这一组，正好是一个角色要用的全集。
///
/// `src/input.rs` 的 `SCRIPT_KEYCODES` 必须与这里**逐个同序**，否则按 A 会读到 D。
pub const SCRIPT_KEYS: [&str; 10] = [
    "KeyW",
    "KeyA",
    "KeyS",
    "KeyD",
    "Space",
    "ShiftLeft",
    "ArrowLeft",
    "ArrowRight",
    "ArrowUp",
    "ArrowDown",
];

/// 按住的键（位掩码）。由 `input::keyboard` 每帧写一次，脚本用 `w.key_down()` 读。
///
/// 为什么不做成「按键事件队列」：角色移动要的是**持续状态**（按住左键一直往左走），
/// 而 `on_key` 只在按下那一刻回调一次。事件队列能表达「按下」，表达不了「按住」。
#[derive(Clone, Copy, Default, Debug)]
pub struct Keys(pub u32);

impl Keys {
    /// 键名 → 位号。不认识的名字返回 `None`（脚本写错键名时不静默当成 false）。
    pub fn bit(name: &str) -> Option<u32> {
        SCRIPT_KEYS.iter().position(|k| *k == name).map(|i| i as u32)
    }

    #[inline]
    pub fn down(self, name: &str) -> bool {
        match Self::bit(name) {
            Some(b) => self.0 & (1 << b) != 0,
            None => false,
        }
    }
}

/// 网格 + 元素表 + 音频 + UI。
///
/// 全部塞进同一个结构，是为了让「脚本同时改格子和播声音」「点个按钮顺带画几格」
/// 这类跨界操作只需要加**一次**锁，也不会出现几份数据互相看不见的问题。
pub struct World {
    pub grid: Grid,
    pub mats: MaterialRegistry,
    pub audio: Audio,
    pub ui: UiModel,
    /// 精灵：图集 + 实例 + 物理 + 行为（纯视觉之外唯一有状态的一层）。
    pub sprites: crate::sprite::SpriteWorld,
    /// 法术特效（火球 / 天雷 / 雪崩）。
    pub spells: crate::spell::SpellWorld,
    /// 脚本排给内核的命令，由 `main.rs` 每帧取走执行。
    pub requests: Vec<WorldRequest>,
    /// 当前按住的键（见 [`Keys`]）。
    pub keys: Keys,
    /// 光标在世界网格里的位置（`None` = 光标在窗口外 / 还没进来过）。
    ///
    /// 为什么让内核记、让脚本读：施法需要「指哪打哪」——准星跟着鼠标、
    /// 预制件要预览落点、咒要认鼠标边上的那个人。而 Python 侧唯一的输入
    /// 通道是 `on_paint`（只在按下鼠标时响），拿不到「现在光标在哪」。
    ///
    /// 由 `input::mouse_paint` 每帧写一次（在所有 early-return **之前**写，
    /// 否则 UI 打开 / 没按鼠标时准星会卡在最后一次落笔的地方）。
    pub cursor: Option<(f32, f32)>,
    /// 脚本想显示在 HUD 底部的一行状态。脚本每 tick 覆盖写，空串 = 不显示。
    ///
    /// 存在理由：HUD 是唯一**默认可见**的文字层（脚本面板要按 Esc 才出来），
    /// 而「有几座阵、墨还剩多少、净化了多少格」这类读数必须一直看得见，
    /// 否则玩家不知道自己在干什么。
    pub hud: String,
}

impl World {
    /// 清空整个网格，返回**清掉了多少格**（非空格的数目，不是总面积）。
    ///
    /// 放在这里而不是让调用方自己 `grid.clear()`，是因为「清空」这个词在两个
    /// 地方都要用（按 C、脚本调 `w.clear_all()`），而统计口径只该有一处。
    pub fn clear_all(&mut self) -> usize {
        let before = self.grid.w * self.grid.h - self.grid.count(ID_VOID);
        self.grid.clear();
        before
    }
}

/// 全局共享的世界句柄。
///
/// **为什么是 `Arc<Mutex<..>>` 而不是普通的 Bevy `Resource`？**
///
/// 因为同一份数据既要给 Bevy 系统用，又要给 Python 脚本用。用锁而不是裸指针，
/// 换来的是：没有一行 `unsafe`，也不会出现「Rust 拿着 `&mut` 的时候 Python
/// 又改了同一格」这种经典嵌入式脚本 bug。代价只是每次访问一次无竞争的加锁。
///
/// 使用纪律只有一条：**持锁期间不要调用 Python**。
/// 所以流程被刻意拆成「加锁跑完模拟 → 解锁 → 再把请求交给 Python」，
/// 两边各自加锁，不会死锁。
#[derive(Resource, Clone)]
pub struct SharedWorld(pub Arc<Mutex<World>>);

impl SharedWorld {
    pub fn new(grid_w: usize, grid_h: usize) -> Self {
        Self(Arc::new(Mutex::new(World {
            grid: Grid::new(grid_w, grid_h),
            mats: MaterialRegistry::new(),
            audio: Audio::new(),
            ui: UiModel::default(),
            sprites: crate::sprite::SpriteWorld::new(),
            spells: crate::spell::SpellWorld::default(),
            requests: Vec::new(),
            keys: Keys::default(),
            cursor: None,
            hud: String::new(),
        })))
    }

    /// 加锁。互斥锁中毒时直接取回内部数据——沙盘挂掉不该让整个程序陪葬。
    pub fn lock(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}
