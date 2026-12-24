//! Python 脚本宿主。
//!
//! 职责有四块：
//!
//! 1. **初始化解释器** —— 设置 `PYTHONHOME` / `PATH`，然后启动 CPython。
//! 2. **自动加载** —— 递归扫描 `scripts/` 下所有 `.py` 并按路径排序执行，
//!    执行过程中脚本通过内置模块 `jingbao` 把元素、反应、钩子注册回 Rust。
//! 3. **装配** —— 把收集到的「名字」解析成运行期的 id，编译出反应查找表。
//! 4. **回调** —— 在预算内调用脚本的 `behavior` / `on_tick` / `on_paint` 钩子。
//!
//! 设计上刻意做了「两阶段解析」：脚本里可以正序、逆序任意引用别的元素，
//! 因为 `lifetime_into`、反应的两端都先存名字，等全部加载完再统一解析成 id。

pub mod bindings;

use bevy::prelude::*;
use pyo3::exceptions::{PyIOError, PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyModule;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::engine::sim::{BehaviorSlot, PyReaction, PyRequest, ReactionTable, SimpleReaction};
use crate::engine::{MaterialId, MaterialRegistry, SharedWorld};
use crate::audio::Audio;
use crate::ui::UiModel;

// ---------------------------------------------------------------------------
// 解释器准备
// ---------------------------------------------------------------------------

/// 由 `build.rs` 从 `PYO3_PYTHON` 推导、并烧进二进制的解释器根目录。
pub const PYTHON_HOME: Option<&str> = option_env!("JINGBAO_PYTHON_HOME");
#[allow(dead_code)]
pub const PYTHON_EXE: Option<&str> = option_env!("JINGBAO_PYTHON_EXE");

/// 启动 Python 之前必须做完的三件事。
///
/// 最容易踩的坑是 `PYTHONHOME`：只把 `python314.dll` 放到 exe 旁边，
/// CPython 会以 exe 所在目录作为 `prefix`，去那里找 `Lib/encodings`，
/// 找不到就直接 `Fatal Python error` 把进程打死。所以这里必须显式给出根目录。
pub fn prepare_python() {
    if std::env::var_os("PYTHONHOME").is_none() {
        if let Some(home) = PYTHON_HOME {
            std::env::set_var("PYTHONHOME", home);
        }
    }
    if let Some(home) = PYTHON_HOME {
        prepend_to_path(home);
    }
    // Windows 控制台默认 GBK，脚本里写中文日志会抛 UnicodeEncodeError
    if std::env::var_os("PYTHONUTF8").is_none() {
        std::env::set_var("PYTHONUTF8", "1");
    }
    if std::env::var_os("PYTHONIOENCODING").is_none() {
        std::env::set_var("PYTHONIOENCODING", "utf-8");
    }
    // 不要往 scripts/ 里写 __pycache__：
    // 这个项目的工作区可能放在 exFAT 之类没有日志的文件系统上，散落的 .pyc
    // 既没用又会随源码不同步（改了 .py 却加载到旧 .pyc 是最难查的一类怪事）。
    if std::env::var_os("PYTHONDONTWRITEBYTECODE").is_none() {
        std::env::set_var("PYTHONDONTWRITEBYTECODE", "1");
    }
    // auto-initialize 特性会让这一步幂等；重复调用无副作用
    Python::initialize();
}

fn prepend_to_path(dir: &str) {
    const KEY: &str = "PATH";
    let old = std::env::var(KEY).unwrap_or_default();
    if old
        .split(';')
        .any(|p| p.trim_end_matches('\\').eq_ignore_ascii_case(dir.trim_end_matches('\\')))
    {
        return;
    }
    std::env::set_var(KEY, format!("{dir};{old}"));
}

/// 找到 `scripts/` 目录。
///
/// 依次尝试：环境变量 `JINGBAO_SCRIPTS` → 从 exe 逐级向上找 → 当前工作目录。
/// 逐级向上这一步是为了让 `cargo run`（exe 在 `target/debug/`）也能直接跑。
pub fn locate_scripts_dir() -> PathBuf {
    if let Ok(p) = std::env::var("JINGBAO_SCRIPTS") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent().map(Path::to_path_buf);
        while let Some(d) = cur {
            let cand = d.join("scripts");
            if cand.is_dir() {
                return cand;
            }
            cur = d.parent().map(Path::to_path_buf);
        }
    }
    PathBuf::from("scripts")
}

// ---------------------------------------------------------------------------
// 配置
// ---------------------------------------------------------------------------

/// 由 `scripts/config.py` 通过 `jingbao.set_config(...)` 提供的引擎参数。
#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub title: String,
    pub grid_w: usize,
    pub grid_h: usize,
    /// 每个像素在屏幕上占多少物理像素（决定窗口大小）。
    pub cell_px: u32,
    /// 模拟频率（Hz）。
    pub sim_hz: f64,
    pub seed: u64,
    /// 每个模拟 tick 连续推进几步。
    pub steps_per_tick: u32,
    /// 每隔几个 tick 跑一次反应扫描。
    pub reaction_interval: u32,
    /// 每个 tick 最多攒多少个 Python 回调请求。
    pub max_requests_per_step: usize,
    /// 每帧留给 Python 回调的总时间预算（毫秒）。
    ///
    /// 只管**每帧都会跑**的钩子（`on_tick` / `on_paint` / `on_key` /
    /// `on_ui` / `on_spell`）—— 那些必须限时，否则脚本卡一下游戏就卡。
    pub python_budget_ms: f64,
    /// 留给 `on_start` 的预算（毫秒）。**故意大得多。**
    ///
    /// `on_start` 一辈子只跑一次（除了按 `N` 重建地形），没有「每帧都要花」
    /// 这个问题，所以没有理由按帧的量级去卡它。用同一个 2.5 ms 卡出来的
    /// 症状非常难查：
    ///
    /// ```text
    /// on_start 钩子：成功 3 个，报错 0 个     ← 注册了 5 个
    /// ```
    ///
    /// 排在后面的回调**整条不执行、也不报错**。挂在上面的初始化就等于没做，
    /// 表现为「音效没了」「AI 面板空白」而日志里一个错都没有。
    ///
    /// 仍然给一个上限（而不是无限）：某个脚本死循环时，宁可少跑几个钩子，
    /// 也不能让启动永远卡住。
    pub startup_budget_ms: f64,
    pub brush_radius: i32,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            title: "晶胞 / Jingbao — Rust kernel + Python glue".into(),
            grid_w: 400,
            grid_h: 225,
            cell_px: 3,
            sim_hz: 60.0,
            seed: 0x5EED_1234,
            steps_per_tick: 1,
            reaction_interval: 2,
            max_requests_per_step: 512,
            python_budget_ms: 3.0,
            startup_budget_ms: 10_000.0,
            brush_radius: 6,
        }
    }
}

// ---------------------------------------------------------------------------
// 加载期的中间状态（全部以「名字」形式保存，装配时再解析）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct RawReaction {
    name: String,
    a: String,
    b: String,
    into_a: Option<String>,
    into_b: Option<String>,
    chance: f32,
}

pub struct RawPyReaction {
    name: String,
    a: String,
    b: String,
    func: Py<PyAny>,
    chance: f32,
}

pub struct RawBehavior {
    material: String,
    func: Py<PyAny>,
    interval: u32,
}

/// 脚本声明的精灵类型（`sprite(name=..., atlas=...)`）。
pub struct RawSprite {
    name: String,
    atlas: String,
    fps: f32,
    gravity: f32,
    walk: f32,
    jump: f32,
    size_w: f32,
    size_h: f32,
    ai: String,
    hp: f32,
    damage: f32,
    team: String,
    /// 迈台阶高度 = 身高 × 这个比例（0..1）。
    step: f32,
}

/// 脚本挂的精灵行为（`@sprite_behavior("slime")`）。
pub struct RawSpriteBehavior {
    sprite: String,
    func: Py<PyAny>,
    interval: u32,
}

#[derive(Default)]
pub struct Hooks {
    pub on_start: Vec<Py<PyAny>>,
    pub on_tick: Vec<Py<PyAny>>,
    pub on_paint: Vec<Py<PyAny>>,
    pub on_key: Vec<Py<PyAny>>,
    /// 脚本 UI 的控件事件：`func(world, uid, value)`。
    pub on_ui: Vec<Py<PyAny>>,
}

impl Hooks {
    fn push(&mut self, kind: &str, func: Py<PyAny>) -> PyResult<()> {
        let slot = match kind {
            "start" | "on_start" => &mut self.on_start,
            "tick" | "on_tick" => &mut self.on_tick,
            "paint" | "on_paint" => &mut self.on_paint,
            "key" | "on_key" => &mut self.on_key,
            "ui" | "on_ui" => &mut self.on_ui,
            other => {
                return Err(PyValueError::new_err(format!(
                    "未知的钩子类型 {other:?}；可用：start / tick / paint / key / ui"
                )))
            }
        };
        slot.push(func);
        Ok(())
    }
}

pub struct LoadState {
    pub mats: MaterialRegistry,
    pub simple: Vec<RawReaction>,
    pub pyro: Vec<RawPyReaction>,
    pub behaviors: Vec<RawBehavior>,
    /// 精灵类型与精灵行为。图集本身在 Rust 侧读（见 `sprite::atlas`）。
    pub sprites: Vec<RawSprite>,
    pub sprite_behaviors: Vec<RawSpriteBehavior>,
    /// 图集（`scripts/sprites/*.txt`）：内核在加载期直接读，天然可热重载。
    pub sprite_atlases: Vec<crate::sprite::Atlas>,
    pub hooks: Hooks,
    pub config: EngineConfig,
    /// 加载期收集的音效（WAV 字节）与 UI 面板声明。
    pub audio: Audio,
    pub ui: UiModel,
    /// 记录装配过程中被跳过的问题，加载完成后统一汇报。
    pub warnings: Vec<String>,
    /// `scripts/elements/*.txt`（ASCII 元素）的文件数。
    pub element_files: usize,
    /// 外观表（`scripts/palette/look.txt`）。`None` = 没写或写坏了，
    /// 渲染层退回内置的中性外观（见 `crate::look::Look::default`）。
    pub look: Option<crate::look::Look>,
}

impl LoadState {
    fn new() -> Self {
        Self {
            mats: MaterialRegistry::new(),
            simple: Vec::new(),
            pyro: Vec::new(),
            behaviors: Vec::new(),
            sprites: Vec::new(),
            sprite_behaviors: Vec::new(),
            sprite_atlases: Vec::new(),
            hooks: Hooks::default(),
            config: EngineConfig::default(),
            audio: Audio::new(),
            ui: UiModel::default(),
            warnings: Vec::new(),
            element_files: 0,
            look: None,
        }
    }
}

thread_local! {
    /// 加载期上下文。用 thread_local + `RefCell` 而不是全局可变静态：
    /// 没有 `unsafe`，而且天然只对「正在执行脚本的那个线程」可见。
    static LOAD: RefCell<Option<LoadState>> = const { RefCell::new(None) };
}

/// 供 `bindings` 里的 pyfunction 访问加载期状态。
///
/// 只有 `define_*`（元素 / 反应 / 行为 / 音效 / UI 面板）走这条路。
/// 它们在**脚本加载期**被调用 —— 也就是模块顶层。如果谁把它们写进
/// `on_start` / `on_tick` 这类钩子里，就会撞上这条报错。
pub fn with_load<R>(f: impl FnOnce(&mut LoadState) -> PyResult<R>) -> PyResult<R> {
    LOAD.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let state = borrow.as_mut().ok_or_else(|| {
            PyRuntimeError::new_err(
                "资产声明（define_element / define_reaction / define_sound / \
                 define_panel）只能在**脚本加载期**调用，也就是写在模块顶层。\n\
                 钩子（on_start / on_tick / on_paint / on_key / on_ui）里已经不再收资产了 —— \
                 那里应该用 play() / ui.set() / w.spawn() 这类运行时接口。",
            )
        })?;
        f(state)
    })
}

// ---------------------------------------------------------------------------
// 运行时
// ---------------------------------------------------------------------------

#[allow(dead_code)] // interval 只在装配时用来生成 BehaviorSlot
pub struct PyBehavior {
    pub func: Py<PyAny>,
    pub interval: u32,
}

/// 一个元素在热循环里的「行为档位」——注意这里只有元数据，没有 Python 对象，
/// 保证模拟线程不会因为查字典而变慢。
#[derive(Resource)]
pub struct Scripts(pub ScriptRuntime);

pub struct ScriptRuntime {
    pub dir: PathBuf,
    pub files: Vec<PathBuf>,
    /// 来自 `scripts/config.py` 的引擎参数。
    pub config: EngineConfig,
    /// 脚本声明的元素表，热重载时用来把旧 id 映射到新 id。
    pub mats: MaterialRegistry,
    pub reactions: ReactionTable,
    pub behaviors: HashMap<MaterialId, PyBehavior>,
    pub slots: Vec<BehaviorSlot>,
    /// 精灵资产：图集（Rust 读的 txt）+ 类型 + 行为。
    pub sprite_atlases: Vec<crate::sprite::Atlas>,
    pub sprite_defs: Vec<crate::sprite::SpriteDef>,
    pub sprite_behaviors: HashMap<String, PyBehavior>,
    /// 脚本合成好的音效（WAV 字节）。
    pub audio: Audio,
    /// 脚本声明的 UI 面板。
    pub ui: UiModel,
    pub hooks: Hooks,
    pub warnings: Vec<String>,
    /// `scripts/elements/*.txt`（ASCII 元素）的文件数。
    pub element_files: usize,
    /// 外观表里 `active` 指的那一套。`None` 表示加载失败（已记进 warnings）。
    pub look: Option<crate::look::Look>,
}

impl ScriptRuntime {
    pub fn behavior_count(&self) -> usize {
        self.behaviors.len()
    }

    pub fn hook_count(&self) -> usize {
        self.hooks.on_start.len()
            + self.hooks.on_tick.len()
            + self.hooks.on_paint.len()
            + self.hooks.on_key.len()
            + self.hooks.on_ui.len()
    }
}

// ---------------------------------------------------------------------------
// 加载
// ---------------------------------------------------------------------------

/// 执行 `scripts/` 下的全部脚本，装出一个可运行的 [`ScriptRuntime`]。
///
/// `grid_size` 用来在热重载时判断世界尺寸有没有变。
pub fn bootstrap(dir: &Path) -> Result<ScriptRuntime, String> {
    if !dir.is_dir() {
        return Err(format!("脚本目录不存在：{}", dir.display()));
    }

    Python::attach(|py| {
        LOAD.with(|cell| *cell.borrow_mut() = Some(LoadState::new()));
        // 外观表（scripts/palette/look.txt）：纯数据，和元素一样在加载期读。
        // 读不到 / 写坏了只告警，渲染层退回内置的中性外观 ——
        // 一份坏资产不该让整个游戏起不来。
        LOAD.with(|cell| {
            if let Some(st) = cell.borrow_mut().as_mut() {
                match crate::look::load(&dir.join("palette")) {
                    Ok(l) => st.look = Some(l),
                    Err(e) => st
                        .warnings
                        .push(format!("[外观] {e} —— 退回内置的中性外观")),
                }
            }
        });
        // 先装 ASCII 元素（scripts/elements/*.txt，纯数据），再执行 Python 脚本。
        // Python 侧仍可用 define_element 覆盖同名元素（保留 id），
        // 所以「txt 为主、代码兜底」不会互相打架。
        load_element_files(dir);
        load_sprite_atlases(dir);
        let outcome = load_all(py, dir);
        let state = LOAD.with(|cell| cell.borrow_mut().take());

        match (outcome, state) {
            (Ok(()), Some(st)) => finish(py, st, dir).map_err(|e| {
                e.print(py);
                format!("装配脚本失败：{e}")
            }),
            (Err(e), _) => {
                e.print(py);
                Err(format!("加载脚本失败：{e}"))
            }
            (Ok(()), None) => Err("内部错误：加载状态丢失".into()),
        }
    })
}

/// 加载 `scripts/elements/*.txt` 里的 ASCII 元素定义，注册进加载期的元素表。
///
/// 编码规范见 `docs/ASCII元素规范.md`。坏行**只告警、不终止**整个加载——
/// 一个元素写错不该让游戏起不来；但告警里带文件名和行号，一眼能定位。
fn load_element_files(dir: &Path) {
    let files = collect_element_files(dir);
    let mut count = 0usize;
    for f in &files {
        let text = match std::fs::read_to_string(f) {
            Ok(t) => t,
            Err(e) => {
                push_load_warning(format!("读元素文件 {} 失败：{e}", f.display()));
                continue;
            }
        };
        count += 1;
        for (i, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            match crate::element_ascii::parse_line(line) {
                Ok(spec) => LOAD.with(|cell| {
                    let mut borrow = cell.borrow_mut();
                    if let Some(st) = borrow.as_mut() {
                        st.mats.insert(to_material_def(spec));
                    }
                }),
                Err(e) => push_load_warning(format!("{}:{} — {e}", f.display(), i + 1)),
            }
        }
    }
    LOAD.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if let Some(st) = borrow.as_mut() {
            st.element_files = count;
        }
    });
}

/// 加载 `scripts/sprites/*.txt` 里的 ASCII 图集。
///
/// **每次 `bootstrap` 都重读**，所以改图集 → F5 → 立刻生效；
/// 解析逻辑在 Rust（`sprite::atlas`），不会被 Python 的模块缓存挡住。
fn load_sprite_atlases(dir: &Path) {
    let sprites_dir = dir.join("sprites");
    let Ok(entries) = std::fs::read_dir(&sprites_dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "txt").unwrap_or(false))
        .collect();
    files.sort();
    let mut loaded: Vec<crate::sprite::Atlas> = Vec::new();
    for f in files {
        let name = f
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("?")
            .to_string();
        let text = match std::fs::read_to_string(&f) {
            Ok(t) => t,
            Err(e) => {
                push_load_warning(format!("读图集 {} 失败：{e}", f.display()));
                continue;
            }
        };
        match crate::sprite::atlas::parse(&f.display().to_string(), &text) {
            Ok(mut a) => {
                a.name = name;
                loaded.push(a);
            }
            Err(e) => {
                push_load_warning(format!("[图集] {e}"));
            }
        }
    }
    LOAD.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if let Some(st) = borrow.as_mut() {
            st.sprite_atlases = loaded;
        }
    });
}

/// `scripts/elements/` 下的 `.txt` 元素文件，按文件名字典序（决定加载顺序）。
pub fn collect_element_files(dir: &Path) -> Vec<PathBuf> {
    let elem_dir = dir.join("elements");
    let Ok(entries) = std::fs::read_dir(&elem_dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "txt").unwrap_or(false))
        .collect();
    files.sort();
    files
}

fn push_load_warning(msg: String) {
    LOAD.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if let Some(st) = borrow.as_mut() {
            st.warnings.push(msg);
        }
    });
}

/// 把 ASCII 解码结果转成内核元素定义。
///
/// 数值档的夹取与 `bindings::define_element`（Python 路径）**完全一致**，
/// 保证「txt 写的元素」和「py 写的元素」行为没有差别。
fn to_material_def(spec: crate::element_ascii::ElementSpec) -> crate::engine::material::MaterialDef {
    use crate::engine::material::{MaterialDef, MatterState};
    let mut def = MaterialDef::default();
    def.name = spec.name;
    def.color = spec.color;
    def.color_variance = spec.color_variance;
    def.state = MatterState::parse(&spec.state);
    def.density = spec.density;
    def.fall_speed = spec.fall_speed.clamp(1, 15);
    def.move_chance = spec.move_chance.clamp(0.0, 1.0);
    def.slide = spec.slide.clamp(0.0, 1.0);
    def.dispersion = spec.dispersion.min(15);
    def.lifetime = spec.lifetime;
    // 名字留到两阶段解析：finish() 里 resolve_references() 统一处理
    def.lifetime_into = spec.lifetime_into;
    def.flammability = spec.flammability.clamp(0.0, 1.0);
    def.acid_resist = spec.acid_resist.clamp(0.0, 1.0);
    def.hardness = spec.hardness.clamp(0.0, 1.0);
    def.conductive = spec.conductive;
    def.glow = spec.glow.clamp(0.0, 1.0);
    def.tags = spec.tags;
    def
}

fn load_all(py: Python<'_>, dir: &Path) -> PyResult<()> {
    // 把 scripts/ 放进 sys.path，脚本就能 `import` 自己的辅助模块
    let sys = PyModule::import(py, "sys")?;
    sys.getattr("path")?
        .call_method1("insert", (0, dir.to_string_lossy().to_string()))?;

    // 别往 scripts/ 里写 __pycache__。
    //
    // 这里必须直接设解释器标志，不能只靠 PYO3/CPython 的初始化环境变量 ——
    // PyO3 的初始化路径不会把 PYTHONDONTWRITEBYTECODE 带进来。
    //
    // 为什么在意：工作区可能放在 exFAT 之类没日志的文件系统上，散落的 .pyc
    // 既没用，又会出现「改了 .py 却加载到旧 .pyc」这种最难查的怪事；
    // 而且 scripts/ 是给人看、给人改的目录，不该混进编译产物。
    sys.setattr("dont_write_bytecode", true)?;

    // 内置模块 jingbao：脚本与内核之间的唯一接口
    install_builtin_module(py)?;

    let mut files = collect_py_files(dir);
    files.sort_by_key(|p| load_order(dir, p));
    if files.is_empty() {
        return Err(PyValueError::new_err(format!(
            "{} 下没有任何 .py 文件",
            dir.display()
        )));
    }
    for f in &files {
        exec_file(py, dir, f)?;
    }
    Ok(())
}

fn install_builtin_module(py: Python<'_>) -> PyResult<()> {
    let module = PyModule::new(py, "jingbao")?;
    bindings::init_module(&module)?;
    py.import("sys")?
        .getattr("modules")?
        .set_item("jingbao", &module)?;
    Ok(())
}

fn collect_py_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if p.file_name().map(|n| n == "__pycache__").unwrap_or(false) {
                    continue;
                }
                stack.push(p);
            } else if p.extension().map(|x| x == "py").unwrap_or(false) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// 排序键：`engine.py` 最先（它是 Python 侧 SDK），`config.py` 其次
/// （它决定世界尺寸），其余按相对路径字典序。
///
/// 「字典序」这一点是有意的：只要文件名用 `10_`、`20_` 这样的数字前缀，
/// 加载顺序就完全由文件名控制，不需要额外的注册表。
fn load_order(dir: &Path, p: &Path) -> (u8, String) {
    let rel = p.strip_prefix(dir).unwrap_or(p);
    let rel = rel.to_string_lossy().replace('\\', "/");
    match rel.as_str() {
        "engine.py" => (0, String::new()),
        "config.py" => (1, String::new()),
        _ => (2, rel),
    }
}

fn exec_file(py: Python<'_>, dir: &Path, path: &Path) -> PyResult<()> {
    let code = std::fs::read_to_string(path)
        .map_err(|e| PyIOError::new_err(format!("读取 {} 失败：{e}", path.display())))?;
    let code_c = CString::new(code)
        .map_err(|_| PyValueError::new_err(format!("{} 含 NUL 字节", path.display())))?;
    let file_s = path.to_string_lossy().to_string();
    let file_c = CString::new(file_s.as_bytes().to_vec())
        .map_err(|_| PyValueError::new_err("路径含 NUL 字节"))?;
    let name_c = CString::new(module_name(dir, path).into_bytes())
        .map_err(|_| PyValueError::new_err("模块名含 NUL 字节"))?;
    // PyImport_ExecCodeModuleEx：执行 + 注册到 sys.modules
    PyModule::from_code(py, code_c.as_c_str(), file_c.as_c_str(), name_c.as_c_str())?;
    Ok(())
}

/// 决定这个脚本文件在 `sys.modules` 里叫什么名字。
///
/// 规则只有两条，但每条都有具体理由：
///
/// 1. **`scripts/` 根目录下的 `.py` 用文件名当模块名**（`engine.py` → `engine`，
///    `pixelart.py` → `pixelart`）。
///    因为这些是**辅助模块**，别的脚本要用 `from engine import powder`、
///    `from pixelart import parse` 引用它们。若给它们起个 `jb_xxx` 这样的名字，
///    `import engine` 会找不到已加载的模块，于是**把 SDK 再执行一遍** ——
///    内存里就会出现两份 `Element` 类，热重载时表现尤其诡异。
///
/// 2. **子目录下的 `.py` 用一个不会撞名的合成名**（`elements/10_stone.py` →
///    `jb_elements_10_stone`）。因为它们是**被自动执行的配置脚本**，
///    不是拿来 import 的；文件名里的数字前缀也保证不了是合法标识符。
///
/// 顺带一提，`scripts/sprites/*.txt` 那些图集根本不参与这个流程 ——
/// 它们是被 `pixelart.py` 主动读的**数据文件**，不是模块。
fn module_name(dir: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(dir).unwrap_or(path);
    let rel = rel.to_string_lossy().replace('\\', "/");

    // config.py 故意不叫 "config"：那个名字太容易和标准库/第三方撞上
    if rel == "config.py" {
        return "jingbao_config".to_string();
    }

    let top_level = !rel.contains('/');
    let stem = rel.trim_end_matches(".py");
    if top_level && is_py_identifier(stem) {
        return stem.to_string();
    }

    let sanitized: String = stem
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    format!("jb_{sanitized}")
}

/// 是不是一个合法的 Python 标识符（ASCII 版足够：脚本名都是英文）。
fn is_py_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// 把加载期收集到的「名字」解析成运行期 id，并编译反应查找表。
fn finish(_py: Python<'_>, st: LoadState, dir: &Path) -> PyResult<ScriptRuntime> {
    let LoadState {
        mut mats,
        simple,
        pyro,
        behaviors,
        sprites,
        sprite_behaviors,
        sprite_atlases,
        hooks,
        config,
        audio,
        ui,
        mut warnings,
        element_files,
        look,
    } = st;

    mats.resolve_references();

    // ---- 行为回调 → 档位表 ----
    let mut slots = vec![BehaviorSlot::default(); mats.len()];
    let mut behavior_map: HashMap<MaterialId, PyBehavior> = HashMap::new();
    for raw in behaviors {
        let Some(id) = mats.id(&raw.material) else {
            warnings.push(format!("行为回调引用了不存在的元素 {:?}", raw.material));
            continue;
        };
        let interval = raw.interval.max(1);
        if let Some(def) = mats.def_mut(id) {
            def.has_behavior = true;
            def.behavior_interval = interval;
        }
        if let Some(slot) = slots.get_mut(id as usize) {
            slot.has = true;
            slot.interval = interval;
        }
        behavior_map.insert(
            id,
            PyBehavior {
                func: raw.func,
                interval,
            },
        );
    }

    // ---- 反应规则 → 编译成 id ----
    let mut simple_out = Vec::new();
    for r in simple {
        let (Some(a), Some(b)) = (mats.id(&r.a), mats.id(&r.b)) else {
            warnings.push(format!(
                "反应 {:?} 引用了不存在的元素（{} + {}）",
                r.name, r.a, r.b
            ));
            continue;
        };
        let into_a = r.into_a.as_deref().map(|n| mats.id_or_void(n));
        let into_b = r.into_b.as_deref().map(|n| mats.id_or_void(n));
        if into_a.is_none() && into_b.is_none() {
            warnings.push(format!("反应 {:?} 没有产物，已忽略", r.name));
            continue;
        }
        simple_out.push(SimpleReaction {
            name: r.name,
            a,
            b,
            into_a,
            into_b,
            chance: r.chance.clamp(0.0, 1.0),
        });
    }

    let mut pyro_out = Vec::new();
    for r in pyro {
        let (Some(a), Some(b)) = (mats.id(&r.a), mats.id(&r.b)) else {
            warnings.push(format!(
                "Python 反应 {:?} 引用了不存在的元素（{} + {}）",
                r.name, r.a, r.b
            ));
            continue;
        };
        pyro_out.push(PyReaction {
            name: r.name,
            a,
            b,
            func: r.func,
            chance: r.chance.clamp(0.0, 1.0),
        });
    }

    let material_count = mats.len();
    let reactions = ReactionTable::new(simple_out, pyro_out, material_count);

    // ---- 精灵：类型 → 实例可生成；行为 → 按类型名索引 ----
    let mut sprite_defs = Vec::new();
    for raw in sprites {
        if !sprite_atlases.iter().any(|a| a.name == raw.atlas) {
            warnings.push(format!(
                "精灵 {:?} 引用了不存在的图集 {:?}（应放在 scripts/sprites/{}.txt）",
                raw.name, raw.atlas, raw.atlas
            ));
            continue;
        }
        let def = crate::sprite::SpriteDef {
            name: raw.name,
            atlas: raw.atlas,
            fps: raw.fps,
            gravity: raw.gravity,
            walk: raw.walk,
            jump: raw.jump,
            size: (raw.size_w, raw.size_h),
            step: raw.step,
            ai: crate::sprite::Ai::parse(&raw.ai),
            hp: raw.hp,
            damage: raw.damage,
            team: crate::sprite::Team::parse(&raw.team),
        };
        // 重名按「后声明的覆盖先声明的」处理（和元素表一致）。
        //
        // 为什么必须有这一步：脚本目录是无序收集的，两个文件都声明 `hero` 时，
        // 如果只是往 Vec 里追加，`SpriteWorld::def()` 会拿到**先加载的那个**，
        // 后声明的阵营/血量全部静默失效（这次就踩到了：mobs/ 的 hero 覆盖了
        // sprites/ 的 hero，玩家永远不是 player 阵营）。
        if let Some(pos) = sprite_defs
            .iter()
            .position(|d: &crate::sprite::SpriteDef| d.name == def.name)
        {
            sprite_defs[pos] = def;
        } else {
            sprite_defs.push(def);
        }
    }
    let mut sprite_behavior_map: HashMap<String, PyBehavior> = HashMap::new();
    for raw in sprite_behaviors {
        if !sprite_defs.iter().any(|d| d.name == raw.sprite) {
            warnings.push(format!("精灵行为引用了不存在的精灵 {:?}", raw.sprite));
            continue;
        }
        sprite_behavior_map.insert(
            raw.sprite,
            PyBehavior {
                func: raw.func,
                interval: raw.interval.max(1),
            },
        );
    }

    Ok(ScriptRuntime {
        dir: dir.to_path_buf(),
        files: collect_py_files(dir),
        config,
        mats,
        reactions,
        behaviors: behavior_map,
        slots,
        sprite_atlases,
        sprite_defs,
        sprite_behaviors: sprite_behavior_map,
        audio,
        ui,
        hooks,
        warnings,
        element_files,
        look,
    })
}

// ---------------------------------------------------------------------------
// 回调执行（带时间预算）
// ---------------------------------------------------------------------------

/// 时间预算闸门。超预算就停止调用 Python，把剩余帧时间还给渲染。
pub struct Budget {
    deadline: Instant,
}

impl Budget {
    pub fn new(ms: f64) -> Self {
        Self {
            deadline: Instant::now() + Duration::from_secs_f64((ms / 1000.0).max(0.0)),
        }
    }
    #[inline]
    pub fn ok(&self) -> bool {
        Instant::now() < self.deadline
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CallbackOutcome {
    pub called: usize,
    pub errors: usize,
    pub skipped: usize,
}

/// 处理 Rust 在模拟中发现的 Python 回调请求。
///
/// 注意执行顺序：**Rust 侧已经完全退出对世界数据的借用（锁已释放）**，
/// 才进入这里。因此 Python 可以随意读写世界，不会死锁，也不会别名冲突。
pub fn run_requests(
    rt: &ScriptRuntime,
    world: &SharedWorld,
    reqs: &[PyRequest],
    budget_ms: f64,
) -> CallbackOutcome {
    let mut out = CallbackOutcome::default();
    if reqs.is_empty() {
        return out;
    }

    Python::attach(|py| {
        let Ok(pyworld) = bindings::make_world(py, world) else {
            out.errors += 1;
            return;
        };
        let budget = Budget::new(budget_ms);

        for (i, req) in reqs.iter().enumerate() {
            if !budget.ok() {
                out.skipped = reqs.len() - i;
                break;
            }
            let result = match req {
                PyRequest::Behavior { mat, x, y } => match rt.behaviors.get(mat) {
                    Some(b) => b
                        .func
                        .call1(py, (pyworld.clone_ref(py), *x, *y))
                        .map(|_| ()),
                    None => continue,
                },
                PyRequest::Reaction { idx, ax, ay, bx, by } => {
                    match rt.reactions.pyro.get(*idx as usize) {
                        Some(r) => r
                            .func
                            .call1(py, (pyworld.clone_ref(py), *ax, *ay, *bx, *by))
                            .map(|_| ()),
                        None => continue,
                    }
                }
            };
            match result {
                Ok(()) => out.called += 1,
                Err(e) => {
                    out.errors += 1;
                    e.print(py);
                }
            }
        }
    });

    out
}

/// 跑精灵行为：`def f(world, sprite_id)`。
///
/// 和元素行为共用同一个时间预算闸门（超预算就跳过本帧剩下的调用），
/// 所以一个写死循环的精灵脚本不会把主循环拖死。
pub fn run_sprite_behaviors(
    rt: &ScriptRuntime,
    world: &SharedWorld,
    calls: &[(String, u32)],
    budget_ms: f64,
) -> CallbackOutcome {
    let mut out = CallbackOutcome::default();
    if calls.is_empty() || rt.sprite_behaviors.is_empty() {
        return out;
    }
    Python::attach(|py| {
        let Ok(pyworld) = bindings::make_world(py, world) else {
            out.errors += 1;
            return;
        };
        let budget = Budget::new(budget_ms);
        for (i, (name, id)) in calls.iter().enumerate() {
            if !budget.ok() {
                out.skipped = calls.len() - i;
                break;
            }
            let Some(b) = rt.sprite_behaviors.get(name) else {
                continue;
            };
            match b.func.call1(py, (pyworld.clone_ref(py), *id)) {
                Ok(_) => out.called += 1,
                Err(e) => {
                    out.errors += 1;
                    e.print(py);
                }
            }
        }
    });
    out
}

/// 每 tick 一次的全局钩子：`def tick(world, tick, dt)`。
pub fn run_on_tick(
    rt: &ScriptRuntime,
    world: &SharedWorld,
    tick: u64,
    dt: f32,
    budget_ms: f64,
) -> CallbackOutcome {
    run_hook_list(&rt.hooks.on_tick, world, budget_ms, |f, py, w| {
        f.call1(py, (w, tick, dt)).map(|_| ())
    })
}

pub fn run_on_start(rt: &ScriptRuntime, world: &SharedWorld, budget_ms: f64) -> CallbackOutcome {
    run_hook_list(&rt.hooks.on_start, world, budget_ms, |f, py, w| {
        f.call1(py, (w,)).map(|_| ())
    })
}

pub fn run_on_paint(
    rt: &ScriptRuntime,
    world: &SharedWorld,
    x: i32,
    y: i32,
    radius: i32,
    mat: MaterialId,
    budget_ms: f64,
) -> CallbackOutcome {
    run_hook_list(&rt.hooks.on_paint, world, budget_ms, |f, py, w| {
        f.call1(py, (w, x, y, radius, mat)).map(|_| ())
    })
}

pub fn run_on_key(
    rt: &ScriptRuntime,
    world: &SharedWorld,
    key: &str,
    budget_ms: f64,
) -> CallbackOutcome {
    let key = key.to_string();
    run_hook_list(&rt.hooks.on_key, world, budget_ms, move |f, py, w| {
        f.call1(py, (w, key.clone())).map(|_| ())
    })
}

/// 脚本 UI 的控件被点击时调用：`func(world, uid, value)`。
pub fn run_on_ui(
    rt: &ScriptRuntime,
    world: &SharedWorld,
    uid: &str,
    value: f32,
    budget_ms: f64,
) -> CallbackOutcome {
    let uid = uid.to_string();
    run_hook_list(&rt.hooks.on_ui, world, budget_ms, move |f, py, w| {
        f.call1(py, (w, uid.clone(), value)).map(|_| ())
    })
}

fn run_hook_list<F>(
    hooks: &[Py<PyAny>],
    world: &SharedWorld,
    budget_ms: f64,
    call: F,
) -> CallbackOutcome
where
    F: Fn(&Py<PyAny>, Python<'_>, Py<bindings::PyWorld>) -> PyResult<()>,
{
    let mut out = CallbackOutcome::default();
    if hooks.is_empty() {
        return out;
    }
    Python::attach(|py| {
        let Ok(pyworld) = bindings::make_world(py, world) else {
            out.errors += 1;
            return;
        };
        let budget = Budget::new(budget_ms);
        for (i, f) in hooks.iter().enumerate() {
            if !budget.ok() {
                out.skipped = hooks.len() - i;
                break;
            }
            match call(f, py, pyworld.clone_ref(py)) {
                Ok(()) => out.called += 1,
                Err(e) => {
                    out.errors += 1;
                    e.print(py);
                }
            }
        }
    });
    out
}

/// 把 `LoadState::config` 里的值转成人话，启动日志用。
pub fn describe_config(cfg: &EngineConfig) -> String {
    format!(
        "世界 {}×{}（{} 格/像素）· 模拟 {} Hz · 每 tick {} 步 · 每 {} tick 扫一次反应",
        cfg.grid_w, cfg.grid_h, cfg.cell_px, cfg.sim_hz, cfg.steps_per_tick, cfg.reaction_interval
    )
}
