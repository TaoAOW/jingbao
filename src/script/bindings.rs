//! 暴露给 Python 的接口：内置模块 `jingbao` + `World` 对象。
//!
//! 这里是 **Rust 与 Python 之间唯一的接口面**。脚本能做的所有事情都在这个文件里，
//! 想知道「Python 侧到底有多大权限」，看这一个文件就够了。
//!
//! 两类东西：
//!
//! * **注册函数**（`define_element` / `define_reaction` / …）——只在启动和热重载时
//!   被调用，把数据交回内核；
//! * **`World` 对象**——在回调里被调用，读写网格。

use bevy::log::{debug, error, info, warn};
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyModule};

use crate::engine::material::{MaterialDef, MaterialId, MatterState, ID_VOID, NAME_VOID};
use crate::engine::{SharedWorld, World as EngineWorld, WorldRequest};
use crate::audio::SoundClip;
use crate::ui::WidgetKind as UiWidgetKind;
use std::sync::Arc;

use super::{with_load, EngineConfig, RawBehavior, RawPyReaction, RawReaction, RawSprite, RawSpriteBehavior};

// ---------------------------------------------------------------------------
// 模块装配
// ---------------------------------------------------------------------------

pub fn init_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__doc__", "晶胞内核（Rust 侧）暴露给 Python 的接口")?;
    m.add("VERSION", env!("CARGO_PKG_VERSION"))?;

    m.add_function(wrap_pyfunction!(define_element, m)?)?;
    m.add_function(wrap_pyfunction!(define_reaction, m)?)?;
    m.add_function(wrap_pyfunction!(define_py_reaction, m)?)?;
    m.add_function(wrap_pyfunction!(define_behavior, m)?)?;
    m.add_function(wrap_pyfunction!(define_sprite, m)?)?;
    m.add_function(wrap_pyfunction!(define_sprite_behavior, m)?)?;
    m.add_function(wrap_pyfunction!(set_config, m)?)?;
    m.add_function(wrap_pyfunction!(register_hook, m)?)?;
    m.add_function(wrap_pyfunction!(define_sound, m)?)?;
    m.add_function(wrap_pyfunction!(define_panel, m)?)?;
    m.add_function(wrap_pyfunction!(log, m)?)?;

    m.add_class::<PyUiWidget>()?;
    m.add_class::<PyWorld>()?;
    Ok(())
}

pub fn make_world(py: Python<'_>, world: &SharedWorld) -> PyResult<Py<PyWorld>> {
    Py::new(py, PyWorld { inner: world.clone() })
}

// ---------------------------------------------------------------------------
// 注册函数
// ---------------------------------------------------------------------------

/// 注册一个元素。返回它的 id（运行期索引）。
///
/// 一般不用直接调这个函数——`scripts/engine.py` 提供了更好用的 Python 包装。
#[pyfunction]
#[pyo3(signature = (
    name,
    color = (255, 0, 255),
    state = "solid",
    density = 1000.0,
    color_variance = 0,
    fall_speed = 1,
    move_chance = 1.0,
    slide = 0.6,
    dispersion = 0,
    lifetime = 0,
    lifetime_into = String::new(),
    flammability = 0.0,
    acid_resist = 0.0,
    hardness = 0.5,
    conductive = false,
    glow = 0.0,
    tags = None
))]
#[allow(clippy::too_many_arguments)]
fn define_element(
    name: String,
    color: (u8, u8, u8),
    state: &str,
    density: f32,
    color_variance: u8,
    fall_speed: u8,
    move_chance: f32,
    slide: f32,
    dispersion: u8,
    lifetime: u16,
    lifetime_into: String,
    flammability: f32,
    acid_resist: f32,
    hardness: f32,
    conductive: bool,
    glow: f32,
    tags: Option<Vec<String>>,
) -> PyResult<u16> {
    if name.trim().is_empty() {
        return Err(PyValueError::new_err("元素名不能为空"));
    }
    let state_kind = MatterState::parse(state);
    with_load(|st| {
        if st.mats.id(&name).is_some() {
            st.warnings
                .push(format!("元素 {name:?} 被重复定义，后者覆盖前者"));
        }
        let def = MaterialDef {
            name: name.clone(),
            color: [color.0, color.1, color.2],
            color_variance,
            state: state_kind,
            density,
            // 和 dispersion 同一个理由（见下面那段推导），只是方向不同：
            // dispersion 是「横向一次能跨过多少格」，fall_speed 是纵向的同一个量。
            // 两者都是「一个 tick 内单格的位移上限」，所以上限也必须一样。
            // 不夹的话，脚本写 fall_speed=200 会让每颗沙粒每 tick 扫 200 格，
            // 而且和已经夹住的 dispersion 形成不对称 —— 约束只在一半地方生效。
            fall_speed: fall_speed.clamp(1, 15),
            move_chance: move_chance.clamp(0.0, 1.0),
            slide: slide.clamp(0.0, 1.0),
            // 上限 15 是**硬约束**，不是随手取的数：
            // 分块活跃度的 halo 半径是 1 个 chunk（16 格），而液体的横向滑行是
            // 「一次移动能跨过的最大距离」= dispersion。超过 15 就会出现
            // 「跨越 halo 的变化没有唤醒目标 chunk」→ 沙盘局部永久冻结。
            // 详见 grid.rs 里 begin_step 的注释。
            dispersion: dispersion.min(15),
            lifetime,
            lifetime_into,
            flammability: flammability.clamp(0.0, 1.0),
            acid_resist: acid_resist.clamp(0.0, 1.0),
            hardness: hardness.clamp(0.0, 1.0),
            conductive,
            glow: glow.clamp(0.0, 1.0),
            tags: tags.unwrap_or_default(),
            ..Default::default()
        };
        Ok(st.mats.insert(def))
    })
}

/// 声明一条**纯数据**反应：`a` 与 `b` 相邻时，a 格变成 `into_a`，b 格变成 `into_b`。
///
/// 这类反应完全在 Rust 里执行，是表达「高频、规则简单」的化学的正确方式。
#[pyfunction]
#[pyo3(signature = (a, b, into_a = None, into_b = None, chance = 1.0, name = None))]
fn define_reaction(
    a: String,
    b: String,
    into_a: Option<String>,
    into_b: Option<String>,
    chance: f32,
    name: Option<String>,
) -> PyResult<()> {
    with_load(|st| {
        let label = name.unwrap_or_else(|| format!("{a} + {b}"));
        st.simple.push(RawReaction {
            name: label,
            a,
            b,
            into_a,
            into_b,
            chance,
        });
        Ok(())
    })
}

/// 声明一条**需要代码裁决**的反应。
///
/// Rust 只负责发现「`a` 和 `b` 挨着」，随后调用 `func(world, ax, ay, bx, by)`，
/// 由脚本自己决定要不要改、改成什么。
#[pyfunction]
#[pyo3(signature = (a, b, func, chance = 1.0, name = None))]
fn define_py_reaction(
    a: String,
    b: String,
    func: Py<PyAny>,
    chance: f32,
    name: Option<String>,
) -> PyResult<()> {
    with_load(|st| {
        let label = name.unwrap_or_else(|| format!("{a} + {b} (python)"));
        st.pyro.push(RawPyReaction {
            name: label,
            a,
            b,
            func,
            chance,
        });
        Ok(())
    })
}

/// 给某个元素挂一段 Python 行为：`func(world, x, y)`。
///
/// **慎用**。`interval` 控制触发频率，默认每个 tick 都触发；
/// 一个满屏的元素如果每格都回调，帧率会立刻塌掉。建议 `interval >= 4`，
/// 且只给「少数个例元素」挂行为。
#[pyfunction]
#[pyo3(signature = (material, func, interval = 1u32))]
fn define_behavior(material: String, func: Py<PyAny>, interval: u32) -> PyResult<()> {
    with_load(|st| {
        st.behaviors.push(RawBehavior {
            material,
            func,
            interval: interval.max(1),
        });
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// 精灵（图集在 Rust 侧读，这里只收「类型」与「行为」）
// ---------------------------------------------------------------------------

/// 声明一种精灵。
///
/// 对应 Python 侧的 `sprite(...)`。图集是 `scripts/sprites/<atlas>.txt`
/// （ASCII 字符画，不是 png），**由内核在加载期重新解析**，所以 F5 一定能生效。
#[pyfunction]
#[pyo3(signature = (name, atlas, fps = 0.0, gravity = 520.0, walk = 0.0,
                    jump = 0.0, size_w = 0.0, size_h = 0.0, ai = "none",
                    hp = 0.0, damage = 0.0, team = "neutral", step = 0.5))]
fn define_sprite(
    name: String,
    atlas: String,
    fps: f32,
    gravity: f32,
    walk: f32,
    jump: f32,
    size_w: f32,
    size_h: f32,
    ai: &str,
    hp: f32,
    damage: f32,
    team: &str,
    step: f32,
) -> PyResult<()> {
    with_load(|st| {
        st.sprites.push(RawSprite {
            name,
            atlas,
            fps,
            gravity,
            walk,
            jump,
            size_w,
            size_h,
            ai: ai.to_string(),
            hp: hp.max(0.0),
            damage: damage.max(0.0),
            team: team.to_string(),
            step: step.clamp(0.0, 1.0),
        });
        Ok(())
    })
}

/// 给某种精灵挂一个行为回调：`func(world, sprite_id)`，每 `interval` 个 tick 调一次。
///
/// 和元素行为（`@behavior`）是同一套时间预算闸门，超预算会跳过本帧剩余调用。
#[pyfunction]
#[pyo3(signature = (sprite, func, interval = 1u32))]
fn define_sprite_behavior(sprite: String, func: Py<PyAny>, interval: u32) -> PyResult<()> {
    with_load(|st| {
        st.sprite_behaviors.push(RawSpriteBehavior {
            sprite,
            func,
            interval: interval.max(1),
        });
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// 音频与 UI
// ---------------------------------------------------------------------------

/// 注册一个音效。
///
/// `wav` 是**完整的 WAV 文件字节**（RIFF 头 + PCM），由 `scripts/chiptune.py`
/// 从 ASCII 记谱合成出来。内核把它直接塞进 Bevy 的 `AudioSource { bytes }` ——
/// **不落盘、不解码、不依赖任何音频库**。
///
/// 和元素声明一样：内核不关心字节从哪来，只要能解码就行。
#[pyfunction]
#[pyo3(signature = (name, wav, duration = 0.0))]
fn define_sound(name: String, wav: Vec<u8>, duration: f32) -> PyResult<()> {
    if wav.len() < 44 {
        return Err(PyValueError::new_err(format!(
            "音效 {name:?} 的 WAV 只有 {} 字节，连文件头都不够",
            wav.len()
        )));
    }
    if &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err(PyValueError::new_err(format!(
            "音效 {name:?} 不是合法的 WAV（前 12 字节应为 RIFF....WAVE）"
        )));
    }
    with_load(|st| {
        st.audio.add(SoundClip {
            name,
            wav: Arc::from(wav.into_boxed_slice()),
            duration,
        });
        Ok(())
    })
}

/// 脚本 UI 的一个控件。由 `engine.py` 里的 `ui.button(...)` 之类构造，
/// 一般不用手动 new。
#[pyclass(name = "UiWidget", module = "jingbao")]
#[derive(Clone)]
pub struct PyUiWidget {
    #[pyo3(get, set)]
    pub kind: String,
    #[pyo3(get, set)]
    pub uid: String,
    #[pyo3(get, set)]
    pub text: String,
    #[pyo3(get, set)]
    pub value: f32,
    #[pyo3(get, set)]
    pub min: f32,
    #[pyo3(get, set)]
    pub max: f32,
    #[pyo3(get, set)]
    pub step: f32,
    #[pyo3(get, set)]
    pub notches: u32,
    #[pyo3(get, set)]
    pub options: Vec<String>,
}

#[pymethods]
impl PyUiWidget {
    #[new]
    #[pyo3(signature = (kind, uid, text = String::new(), value = 0.0,
                        min = 0.0, max = 1.0, step = 1.0, notches = 12,
                        options = None))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        kind: String,
        uid: String,
        text: String,
        value: f32,
        min: f32,
        max: f32,
        step: f32,
        notches: u32,
        options: Option<Vec<String>>,
    ) -> Self {
        Self {
            kind,
            uid,
            text,
            value,
            min,
            max,
            step,
            notches,
            options: options.unwrap_or_default(),
        }
    }

    fn __repr__(&self) -> String {
        format!("<UiWidget {} kind={} value={}>", self.uid, self.kind, self.value)
    }
}

/// 注册一个 UI 面板。`widgets` 是 `engine.ui.*` 造出来的控件列表。
#[pyfunction]
#[pyo3(signature = (id, title = String::new(), x = 12.0, y = 12.0, width = 240.0, widgets = None, always = None, shown = None))]
fn define_panel(
    py: Python<'_>,
    id: String,
    title: String,
    x: f32,
    y: f32,
    width: f32,
    widgets: Option<Vec<Py<PyUiWidget>>>,
    always: Option<bool>,
    shown: Option<bool>,
) -> PyResult<()> {
    let mut list = Vec::new();
    for w in widgets.unwrap_or_default() {
        let w = w.borrow(py);
        let Some(kind) = UiWidgetKind::parse(&w.kind) else {
            return Err(PyValueError::new_err(format!(
                "面板 {id:?} 里的控件 {:?} 类型 {:?} 不认识；\
                 可用：label / separator / button / toggle / stepper / slider / choice",
                w.uid, w.kind
            )));
        };
        if w.uid.trim().is_empty() {
            return Err(PyValueError::new_err(format!(
                "面板 {id:?} 里有控件没写 uid（action）；脚本靠它认领事件"
            )));
        }
        let mut wid = crate::ui::Widget::new(kind, w.uid.clone(), w.text.clone());
        wid.value = w.value;
        wid.min = w.min;
        wid.max = w.max;
        wid.step = w.step;
        wid.notches = w.notches.max(2);
        wid.options = w.options.clone();
        wid.value = wid.clamp_value(w.value);
        list.push(wid);
    }

    with_load(|st| {
        st.ui.add_panel(crate::ui::Panel {
            id,
            title,
            x,
            y,
            width,
            widgets: list,
            always: always.unwrap_or(false),
            shown: shown.unwrap_or(true),
        });
        Ok(())
    })
}

/// 注册全局钩子。`kind` ∈ {`start`, `tick`, `paint`, `key`, `ui`}。
#[pyfunction]
#[pyo3(signature = (kind, func))]
fn register_hook(kind: &str, func: Py<PyAny>) -> PyResult<()> {
    with_load(|st| st.hooks.push(kind, func))
}

/// 配置引擎参数，例如 `jingbao.set_config({"grid_w": 400, "sim_hz": 60})`。
#[pyfunction]
#[pyo3(signature = (values = None))]
fn set_config(values: Option<&Bound<'_, PyDict>>) -> PyResult<()> {
    let Some(dict) = values else {
        return Ok(());
    };
    with_load(|st| {
        for (k, v) in dict.iter() {
            let key: String = k.extract()?;
            apply_config(&mut st.config, &key, &v)?;
        }
        Ok(())
    })
}

fn apply_config(c: &mut EngineConfig, key: &str, v: &Bound<'_, PyAny>) -> PyResult<()> {
    match key {
        "title" => c.title = v.extract()?,
        "grid_w" => c.grid_w = v.extract::<usize>()?.clamp(64, 4096),
        "grid_h" => c.grid_h = v.extract::<usize>()?.clamp(64, 4096),
        "grid" => {
            let (w, h): (usize, usize) = v.extract()?;
            c.grid_w = w.clamp(64, 4096);
            c.grid_h = h.clamp(64, 4096);
        }
        "cell_px" => c.cell_px = v.extract::<u32>()?.clamp(1, 16),
        "sim_hz" => c.sim_hz = v.extract::<f64>()?.clamp(1.0, 480.0),
        "seed" => c.seed = v.extract::<u64>()?,
        "steps_per_tick" => c.steps_per_tick = v.extract::<u32>()?.clamp(1, 16),
        "reaction_interval" => c.reaction_interval = v.extract::<u32>()?.clamp(1, 60),
        "max_requests_per_step" => c.max_requests_per_step = v.extract::<usize>()?,
        "python_budget_ms" => c.python_budget_ms = v.extract::<f64>()?.clamp(0.0, 100.0),
        "startup_budget_ms" => c.startup_budget_ms = v.extract::<f64>()?.clamp(0.0, 600_000.0),
        "brush_radius" => c.brush_radius = v.extract::<i32>()?.clamp(1, 128),
        other => {
            return Err(PyValueError::new_err(format!(
                "未知配置项 {other:?}；可用项见 docs/架构原理与用法.md 的配置表"
            )))
        }
    }
    Ok(())
}

/// 从脚本往 Rust 日志里写一行。比 `print` 好在能进 Bevy 的日志体系。
#[pyfunction]
#[pyo3(signature = (message, level = "info"))]
fn log(message: &str, level: &str) {
    match level.to_ascii_lowercase().as_str() {
        "error" => error!("[脚本] {message}"),
        "warn" | "warning" => warn!("[脚本] {message}"),
        "debug" => debug!("[脚本] {message}"),
        _ => info!("[脚本] {message}"),
    }
}

// ---------------------------------------------------------------------------
// World 对象
// ---------------------------------------------------------------------------

/// Python 侧的世界句柄。
///
/// 它自己不持有数据，只是拿锁去访问共享的 [`EngineWorld`]。
/// 所以脚本改一格和 Rust 改一格，走的是同一条路径。
#[pyclass(name = "World", module = "jingbao")]
pub struct PyWorld {
    inner: SharedWorld,
}

#[inline]
fn resolve(w: &EngineWorld, what: &Bound<'_, PyAny>) -> PyResult<MaterialId> {
    if let Ok(s) = what.extract::<String>() {
        w.mats
            .id(&s)
            .ok_or_else(|| PyValueError::new_err(format!("未知元素：{s:?}")))
    } else if let Ok(i) = what.extract::<u16>() {
        check_id(w, i)?;
        Ok(i)
    } else {
        Err(PyTypeError::new_err("元素参数应为名字字符串或 id 整数"))
    }
}

/// 校验元素 id 在范围内。
///
/// **这不是防御性编程，是唯一的崩溃入口。** 元素 id 是脚本传进来的，
/// 属于不可信输入；一旦越界 id 被写进网格，下一个 tick 的热循环会直接
/// `mats[id]` 索引（`sim.rs` 里四处），立刻 panic。
///
/// 名字分支天然安全（查表查不到就报错），只有整数分支漏了检查 ——
/// 这类「一个入口两种输入，只校验了一半」是最容易漏的形状。
#[inline]
fn check_id(w: &EngineWorld, id: u16) -> PyResult<()> {
    if (id as usize) < w.mats.len() {
        Ok(())
    } else {
        Err(PyValueError::new_err(format!(
            "元素 id {id} 越界：当前只有 {} 个元素，合法范围 0..={}",
            w.mats.len(),
            w.mats.len().saturating_sub(1)
        )))
    }
}

#[pymethods]
impl PyWorld {
    #[getter]
    fn width(&self) -> usize {
        self.inner.lock().grid.w
    }

    #[getter]
    fn height(&self) -> usize {
        self.inner.lock().grid.h
    }

    /// 当前模拟步数。
    #[getter]
    fn tick(&self) -> u32 {
        self.inner.lock().grid.tick
    }

    /// 本 tick 处于活跃状态的 chunk 数量 / 总 chunk 数，用来判断沙盘是否已经静下来。
    #[getter]
    fn activity(&self) -> (usize, usize) {
        let w = self.inner.lock();
        (w.grid.active_chunk_count(), w.grid.chunk_count())
    }

    fn __repr__(&self) -> String {
        let w = self.inner.lock();
        format!(
            "<jingbao.World {}x{} tick={} materials={}>",
            w.grid.w,
            w.grid.h,
            w.grid.tick,
            w.mats.len()
        )
    }

    fn in_bounds(&self, x: i64, y: i64) -> bool {
        self.inner.lock().grid.in_bounds(x as isize, y as isize)
    }

    /// 读一格，返回元素名。越界返回 `"air"`。
    fn get(&self, x: i64, y: i64) -> String {
        let w = self.inner.lock();
        if !w.grid.in_bounds(x as isize, y as isize) {
            return NAME_VOID.to_string();
        }
        let id = w.grid.get(x as usize, y as usize);
        w.mats.name(id).to_string()
    }

    /// 读一格，返回 id。越界返回 0。
    fn get_id(&self, x: i64, y: i64) -> u16 {
        let w = self.inner.lock();
        if !w.grid.in_bounds(x as isize, y as isize) {
            return ID_VOID;
        }
        w.grid.get(x as usize, y as usize)
    }

    /// 写一格。`what` 可以是元素名或 id。越界静默忽略。
    fn set(&self, x: i64, y: i64, what: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut w = self.inner.lock();
        if !w.grid.in_bounds(x as isize, y as isize) {
            return Ok(());
        }
        let id = resolve(&w, what)?;
        let EngineWorld { grid, mats, .. } = &mut *w;
        grid.set(mats.defs(), x as usize, y as usize, id);
        Ok(())
    }

    /// 用 id 写一格。坐标越界静默忽略，但 **id 越界会报错**。
    fn set_id(&self, x: i64, y: i64, id: u16) -> PyResult<()> {
        let mut w = self.inner.lock();
        if !w.grid.in_bounds(x as isize, y as isize) {
            return Ok(());
        }
        check_id(&w, id)?;
        let EngineWorld { grid, mats, .. } = &mut *w;
        grid.set(mats.defs(), x as usize, y as usize, id);
        Ok(())
    }

    /// 把 `x` 格的内容搬到 `nx`（不做物理判断，纯搬运）。
    fn move_to(&self, x: i64, y: i64, nx: i64, ny: i64) -> bool {
        let mut w = self.inner.lock();
        if !w.grid.in_bounds(x as isize, y as isize) || !w.grid.in_bounds(nx as isize, ny as isize) {
            return false;
        }
        let i = w.grid.idx(x as usize, y as usize);
        let j = w.grid.idx(nx as usize, ny as usize);
        w.grid.swap_cells(i, j);
        true
    }

    fn paint_circle(
        &self,
        cx: i64,
        cy: i64,
        radius: i64,
        what: &Bound<'_, PyAny>,
    ) -> PyResult<usize> {
        let mut w = self.inner.lock();
        let id = resolve(&w, what)?;
        let EngineWorld { grid, mats, .. } = &mut *w;
        Ok(grid.paint_circle(mats.defs(), cx as i32, cy as i32, radius.max(0) as i32, id))
    }

    fn fill_rect(
        &self,
        x0: i64,
        y0: i64,
        x1: i64,
        y1: i64,
        what: &Bound<'_, PyAny>,
    ) -> PyResult<usize> {
        let mut w = self.inner.lock();
        let id = resolve(&w, what)?;
        let EngineWorld { grid, mats, .. } = &mut *w;
        Ok(grid.fill_rect(
            mats.defs(),
            x0 as i32,
            y0 as i32,
            x1 as i32,
            y1 as i32,
            id,
        ))
    }

    fn clear(&self) {
        self.inner.lock().grid.clear();
    }

    fn count(&self, what: &Bound<'_, PyAny>) -> PyResult<usize> {
        let w = self.inner.lock();
        let id = resolve(&w, what)?;
        Ok(w.grid.count(id))
    }

    // ------------------------------------------------------------------
    // 精灵
    // ------------------------------------------------------------------

    /// 生成一只精灵，返回实例 id（类型不存在 / 到上限时返回 None）。
    fn spawn(&self, name: &str, x: f32, y: f32) -> Option<u32> {
        self.inner.lock().sprites.spawn(name, x, y)
    }

    /// 某种精灵现在有几只。
    fn sprite_count(&self, name: &str) -> usize {
        self.inner.lock().sprites.ids_of(name).len()
    }

    /// 某种精灵的全部实例 id（行为脚本里遍历用）。
    fn sprite_ids(&self, name: &str) -> Vec<u32> {
        self.inner.lock().sprites.ids_of(name)
    }

    /// 实例状态：`(x, y, vx, vy, grounded)`；id 不存在返回 None。
    fn sprite_state(&self, id: u32) -> Option<(f32, f32, f32, f32, bool)> {
        self.inner
            .lock()
            .sprites
            .get(id)
            .map(|s| (s.x, s.y, s.vx, s.vy, s.grounded))
    }

    fn sprite_set_velocity(&self, id: u32, vx: f32, vy: f32) -> bool {
        match self.inner.lock().sprites.get_mut(id) {
            Some(s) => {
                s.vx = vx;
                s.vy = vy;
                true
            }
            None => false,
        }
    }

    /// 起跳（向上的负速度），`speed` 是格/秒。
    fn sprite_jump(&self, id: u32, speed: f32) -> bool {
        match self.inner.lock().sprites.get_mut(id) {
            Some(s) => {
                s.vy = -speed.abs();
                s.grounded = false;
                true
            }
            None => false,
        }
    }

    fn sprite_teleport(&self, id: u32, x: f32, y: f32) -> bool {
        match self.inner.lock().sprites.get_mut(id) {
            Some(s) => {
                s.x = x;
                s.y = y;
                s.vx = 0.0;
                s.vy = 0.0;
                true
            }
            None => false,
        }
    }

    fn sprite_despawn(&self, id: u32) -> bool {
        self.inner.lock().sprites.despawn(id)
    }

    fn sprite_total(&self) -> usize {
        self.inner.lock().sprites.alive_count()
    }

    /// 玩家实例 id（0 = 没有玩家 / 已死）。
    fn player_id(&self) -> u32 {
        self.inner.lock().sprites.player_id()
    }

    /// 玩家生命值 `(当前, 最大)`。
    fn player_hp(&self) -> Option<(f32, f32)> {
        self.inner.lock().sprites.player_hp()
    }

    /// 某只精灵的生命值 `(当前, 最大)`。
    fn sprite_hp(&self, id: u32) -> Option<(f32, f32)> {
        self.inner
            .lock()
            .sprites
            .get(id)
            .map(|s| (s.hp, s.max_hp))
    }

    /// 直接改某只精灵的血量（脚本做治疗 / 中毒等效果时用）。
    fn sprite_set_hp(&self, id: u32, hp: f32) -> bool {
        match self.inner.lock().sprites.get_mut(id) {
            Some(s) => {
                s.hp = hp.max(0.0);
                if s.hp <= 0.0 {
                    s.alive = false;
                }
                true
            }
            None => false,
        }
    }

    /// 朝 `(dx, dy)` 发一颗弹丸。`paint` 是命中地形时留下的元素名（空 = 不留）。
    #[pyo3(signature = (dx, dy, speed = 90.0, damage = 10.0, paint = "", r = 255, g = 220, b = 120))]
    fn cast(&self, dx: f32, dy: f32, speed: f32, damage: f32, paint: &str, r: u8, g: u8, b: u8) -> bool {
        if dx == 0.0 && dy == 0.0 {
            return false;
        }
        let mut w = self.inner.lock();
        let paint_id = if paint.is_empty() {
            0
        } else {
            w.mats.id_or_void(paint)
        };
        w.sprites
            .cast(dx, dy, speed, damage, paint_id, [r, g, b])
    }

    /// 运行时注册一种精灵：`atlas_text` 是 ASCII 图集文本（和 `scripts/sprites/*.txt` 同格式）。
    ///
    /// 给「AI 工坊」用：模板/模型生成一张字符画 → 当场注册 → 当场 `spawn`，
    /// 不用改文件、不用重启。F5 热重载**不会**清掉运行时注册的资产。
    #[pyo3(signature = (name, atlas_text, fps = 0.0, gravity = 520.0, walk = 0.0,
                        jump = 0.0, size_w = 0.0, size_h = 0.0, ai = "none",
                        hp = 20.0, damage = 6.0, team = "enemy", step = 0.5))]
    #[allow(clippy::too_many_arguments)]
    fn sprite_define(
        &self,
        name: String,
        atlas_text: String,
        fps: f32,
        gravity: f32,
        walk: f32,
        jump: f32,
        size_w: f32,
        size_h: f32,
        ai: &str,
        hp: f32,
        damage: f32,
        team: &str,
        step: f32,
    ) -> PyResult<()> {
        let mut atlas = crate::sprite::atlas::parse(&name, &atlas_text)
            .map_err(|e| PyValueError::new_err(format!("图集解析失败：{e}")))?;
        if atlas.frames.is_empty() {
            return Err(PyValueError::new_err("图集里没有帧"));
        }
        atlas.name = name.clone();
        let size = if size_w > 0.0 && size_h > 0.0 {
            (size_w, size_h)
        } else {
            (atlas.w as f32, atlas.h as f32)
        };
        let def = crate::sprite::SpriteDef {
            name: name.clone(),
            atlas: name,
            fps,
            gravity,
            walk,
            jump,
            size,
            step: step.clamp(0.0, 1.0),
            ai: crate::sprite::Ai::parse(ai),
            hp: hp.max(0.0),
            damage: damage.max(0.0),
            team: crate::sprite::Team::parse(team),
        };
        let mut w = self.inner.lock();
        w.sprites.add_runtime_atlas(atlas);
        w.sprites.add_runtime_def(def);
        Ok(())
    }

    /// 精灵中心那一格是什么材质（名字）。脚本拿它做「水里 / 岩浆里」的判断。
    fn sprite_material(&self, id: u32) -> Option<String> {
        let w = self.inner.lock();
        let s = w.sprites.get(id)?;
        let (x, y) = (s.x.floor() as i64, s.y.floor() as i64);
        if !w.grid.in_bounds(x as isize, y as isize) {
            return Some(NAME_VOID.to_string());
        }
        Some(
            w.mats
                .name(w.grid.get(x as usize, y as usize))
                .to_string(),
        )
    }

    /// 精灵现在是不是泡在液体里（标签 `wet`）。
    fn sprite_in_water(&self, id: u32) -> bool {
        self.inner
            .lock()
            .sprites
            .get(id)
            .map(|s| s.wet)
            .unwrap_or(false)
    }

    /// 元素名 → id。找不到抛 `ValueError`。
    fn id_of(&self, name: &str) -> PyResult<u16> {
        let w = self.inner.lock();
        w.mats
            .id(name)
            .ok_or_else(|| PyValueError::new_err(format!("未知元素：{name:?}")))
    }

    fn name_of(&self, id: u16) -> String {
        self.inner.lock().mats.name(id).to_string()
    }

    /// 全部元素名（下标即 id）。
    fn names(&self) -> Vec<String> {
        self.inner.lock().mats.names()
    }

    fn has_tag(&self, what: &Bound<'_, PyAny>, tag: &str) -> PyResult<bool> {
        let w = self.inner.lock();
        let id = resolve(&w, what)?;
        Ok(w.mats.get(id).has_tag(tag))
    }

    /// 这个元素的物态：`"empty"` / `"solid"` / `"powder"` / `"liquid"` / `"gas"`。
    ///
    /// 名字不存在返回 `"empty"`（当空气处理）—— 让脚本里写错名字时
    /// 退化成「什么都没发生」，而不是抛异常打断整条钩子。
    ///
    /// 为什么需要它：`has_tag` 只能查标签，而「这东西会不会流」是**物态**，
    /// 不是标签。没有这个接口，脚本就只能硬编一张液体白名单，
    /// 每加一个新元素都要回去改一次。
    fn state(&self, what: &Bound<'_, PyAny>) -> String {
        let w = self.inner.lock();
        match resolve(&w, what) {
            Ok(id) => w.mats.get(id).state.as_str().to_string(),
            Err(_) => "empty".to_string(),
        }
    }

    /// 让某个**常显**面板亮起 / 收起（`always=True` 的那些才有意义）。
    ///
    /// 法术书页就是靠它：按 Z/V 时亮 2 秒，然后自己收起来 ——
    /// 既不用 Esc（那是菜单），也不长期占屏幕。
    fn ui_panel_show(&self, id: &str, shown: bool) -> bool {
        let mut w = self.inner.lock();
        if let Some(p) = w.ui.panels.iter_mut().find(|p| p.id == id) {
            p.shown = shown;
            true
        } else {
            false
        }
    }

    /// 光标在世界网格里的位置 `(x, y)`；`None` = 光标在窗口外。
    ///
    /// 施法 UI 的地基：准星跟着鼠标、预制件预览落点、咒认鼠标边上的那个人。
    /// 没有它，脚本只能靠 `on_paint` 猜光标 —— 而那只在按下鼠标时才有值。
    fn cursor(&self) -> Option<(f32, f32)> {
        self.inner.lock().cursor
    }

    /// 这个键现在按着吗？键名见 `engine::SCRIPT_KEYS`（`KeyW` / `KeyA` / `Space` …）。
    ///
    /// 和 `on_key` 的分工：`on_key` 是**事件**（按下那一刻响一次，适合「落阵」这种
    /// 一次性动作），`key_down` 是**状态**（适合移动）。两者都需要，不能互相替代。
    ///
    /// 名字写错返回 `False` 而不是抛异常：脚本里拼错键名是很常见的调试过程，
    /// 让整条 `on_tick` 炸掉（而钩子是共享预算的，会连累同一帧后面的回调）
    /// 代价太大。
    fn key_down(&self, name: &str) -> bool {
        self.inner.lock().keys.down(name)
    }

    /// 往 HUD 底部写一行状态（每 tick 覆盖）。空串 = 不显示。
    fn hud(&self, text: &str) {
        let mut w = self.inner.lock();
        if w.hud == text {
            return; // 没变就别惊动排版（HUD 每 6 帧才重排一次，但比较很便宜）
        }
        w.hud = text.to_string();
    }

    /// 批量读一个矩形区域，返回**行优先**展开的 id 列表。
    ///
    /// 比一格一格调 `get()` 快得多——一次跨越 Python/C 边界拿一整块。
    fn get_rect(&self, x0: i64, y0: i64, x1: i64, y1: i64) -> Vec<u16> {
        let w = self.inner.lock();
        let g = &w.grid;
        let (xa, xb) = (x0.min(x1).max(0), x0.max(x1).min(g.w as i64 - 1));
        let (ya, yb) = (y0.min(y1).max(0), y0.max(y1).min(g.h as i64 - 1));
        if xb < xa || yb < ya {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(((xb - xa + 1) * (yb - ya + 1)) as usize);
        for y in ya..=yb {
            for x in xa..=xb {
                out.push(g.get(x as usize, y as usize));
            }
        }
        out
    }

    /// 直接解码本批 ASCII 地图行，跨语言传输量只与本批大小有关。
    /// 未知符号按空气处理。与 set_rect 一样，整批验证通过后再写。
    fn set_ascii_rows(
        &self,
        y0: usize,
        rows: Vec<String>,
        palette: Vec<(u8, u16)>,
    ) -> PyResult<usize> {
        let mut w = self.inner.lock();
        let width = w.grid.w;
        if y0 > w.grid.h || rows.len() > w.grid.h - y0
            || rows.iter().any(|r| r.len() != width || !r.is_ascii())
        {
            return Err(PyValueError::new_err("地图行越界或不是等宽 ASCII 行"));
        }
        let mut table = [ID_VOID; 256];
        for (ch, id) in palette {
            check_id(&w, id)?;
            table[ch as usize] = id;
        }
        let EngineWorld { grid, mats, .. } = &mut *w;
        let defs = mats.defs();
        for (dy, row) in rows.iter().enumerate() {
            for (x, ch) in row.bytes().enumerate() {
                grid.set(defs, x, y0 + dy, table[ch as usize]);
            }
        }
        Ok(width * rows.len())
    }

    /// 批量写一个矩形区域，`ids` 必须与区域格数一致，行优先。
    fn set_rect(
        &self,
        x0: i64,
        y0: i64,
        x1: i64,
        y1: i64,
        ids: Vec<u16>,
    ) -> PyResult<usize> {
        let mut w = self.inner.lock();
        let (xa, xb) = (x0.min(x1).max(0), x0.max(x1));
        let (ya, yb) = (y0.min(y1).max(0), y0.max(y1));
        let gwm = w.grid.w as i64;
        let ghm = w.grid.h as i64;
        let xb = xb.min(gwm - 1);
        let yb = yb.min(ghm - 1);
        if xb < xa || yb < ya {
            return Ok(0);
        }
        let n = ((xb - xa + 1) * (yb - ya + 1)) as usize;
        if ids.len() != n {
            return Err(PyValueError::new_err(format!(
                "set_rect 需要 {n} 个 id，实际给了 {}",
                ids.len()
            )));
        }
        // 先整体校验再写。批量接口最怕「写了一半才报错」——
        // 那会留下一个半新半旧、很难复现的沙盘状态。
        for &id in &ids {
            check_id(&w, id)?;
        }
        let EngineWorld { grid, mats, .. } = &mut *w;
        let defs = mats.defs();
        let mut k = 0usize;
        for y in ya..=yb {
            for x in xa..=xb {
                grid.set(defs, x as usize, y as usize, ids[k]);
                k += 1;
            }
        }
        Ok(n)
    }

    // ------------------------------------------------------------------
    // 音频
    // ------------------------------------------------------------------

    /// 播放一个音效，返回**播放编号**（用来 `w.stop(voice)`）。失败返回 `None`。
    ///
    /// 同一个音效可以叠加播放（每次都是一个新的播放实体）。
    ///
    /// * `volume` 1.0 = 原始音量
    /// * `speed`  1.0 = 原速；>1 音调更高、更短，<1 更低沉
    /// * `looping` true = 循环（背景音乐用）
    #[pyo3(signature = (name, volume = 1.0, speed = 1.0, looping = false))]
    fn play(&self, name: &str, volume: f32, speed: f32, looping: bool) -> Option<u64> {
        let mut w = self.inner.lock();
        let voice = w.audio.play(name, volume, speed, looping);
        if voice.is_none() {
            let have = w.audio.names();
            drop(w);
            warn!(
                "要播放的音效 {:?} 没有注册；已注册的有：{}",
                name,
                if have.is_empty() {
                    "(一个都没有)".to_string()
                } else {
                    have.join(", ")
                }
            );
        }
        voice
    }

    /// 停掉某一次播放。循环播放的背景音乐靠它收场。
    fn stop(&self, voice: u64) -> bool {
        self.inner.lock().audio.stop(voice)
    }

    /// 已注册的音效名。
    fn sounds(&self) -> Vec<String> {
        self.inner.lock().audio.names()
    }

    /// 某个音效的时长（秒）。用来做「播完再播下一个」这类节奏控制。
    fn sound_duration(&self, name: &str) -> Option<f32> {
        self.inner.lock().audio.clip(name).map(|c| c.duration)
    }

    /// 累计播放过多少次（HUD 里显示，用来确认声音真的在触发）。
    #[getter]
    fn sounds_played(&self) -> u64 {
        self.inner.lock().audio.played
    }

    // ------------------------------------------------------------------
    // 脚本 UI
    // ------------------------------------------------------------------

    /// 改一个控件的值（脚本刷新界面用）。返回是否找到了这个 uid。
    fn ui_set(&self, uid: &str, value: f32) -> bool {
        self.inner.lock().ui.set(uid, value)
    }

    /// 读一个控件的值。
    fn ui_get(&self, uid: &str) -> Option<f32> {
        self.inner.lock().ui.get(uid)
    }

    /// 读一个控件当前显示出来的文字（含 `[✓]` / `：值` 这类装饰）。
    fn ui_text(&self, uid: &str) -> Option<String> {
        self.inner.lock().ui.widget(uid).map(|w| w.display())
    }

    /// 改控件的**显示文字**（状态读数用）。
    ///
    /// 和 `ui_set` 改「值」是两件事：`label` 显示的是文字，
    /// 想拿它当实时状态行就得走这个。
    fn ui_set_text(&self, uid: &str, text: &str) -> bool {
        self.inner.lock().ui.set_text(uid, text)
    }

    /// 以代码方式「点」一下某个控件，走和鼠标点击完全相同的路径
    /// （写值 + 发 `on_ui` 事件）。脚本想用别的输入触发按钮时很方便。
    fn ui_click(&self, uid: &str) -> bool {
        let mut w = self.inner.lock();
        let Some(widget) = w.ui.widget(uid) else {
            return false;
        };
        let v = match widget.kind {
            UiWidgetKind::Toggle => {
                if widget.is_on() {
                    0.0
                } else {
                    1.0
                }
            }
            UiWidgetKind::Choice => (widget.value + 1.0) % (widget.options.len().max(1) as f32),
            UiWidgetKind::Stepper => widget.value + widget.step,
            _ => 1.0,
        };
        w.ui.emit(uid, v);
        true
    }

    /// 已声明的面板 id。
    fn ui_panels(&self) -> Vec<String> {
        self.inner
            .lock()
            .ui
            .panels
            .iter()
            .map(|p| p.id.clone())
            .collect()
    }

    /// 面板里所有控件的 uid。
    fn ui_widgets(&self, panel: &str) -> Vec<String> {
        self.inner
            .lock()
            .ui
            .panels
            .iter()
            .find(|p| p.id == panel)
            .map(|p| p.widgets.iter().map(|w| w.uid.clone()).collect())
            .unwrap_or_default()
    }

    /// 请求开关脚本 UI 面板（等价于按 `Esc`）。
    ///
    /// 面板打开时沙盘输入是停用的，所以脚本可以用它在过场 / 菜单期间锁住笔刷。
    fn request_ui_open(&self, open: bool) {
        self.inner
            .lock()
            .requests
            .push(WorldRequest::SetUiOpen(open));
    }

    /// **请求热重载脚本**（等价于按 `F5`）。
    ///
    /// 排个队就返回，真正的重载在本帧稍晚发生。所以调用之后的代码**仍然会执行**，
    /// 但脚本的模块级状态马上就会被重置 —— 需要跨重载传递的东西别放模块变量里，
    /// 用进程级环境变量之类的宿主状态。
    fn request_reload(&self) {
        self.inner
            .lock()
            .requests
            .push(WorldRequest::ReloadScripts);
    }

    // ------------------------------------------------------------------
    // 脚本 → 内核的命令通道
    // ------------------------------------------------------------------
    //
    // 下面这几个方法**不会立刻生效**：它们只是往 World 的请求队列里排一条意图，
    // 由 main.rs 在下一帧统一执行。原因见 `WorldRequest` 的文档 ——
    // 脚本改不到 Bevy 资源，也就改不出非法状态。

    /// 清空整个网格。**这个立刻生效**，因为它不涉及任何 Bevy 资源。
    /// 返回清掉了多少格。
    fn clear_all(&self) -> usize {
        let mut w = self.inner.lock();
        w.clear_all()
    }

    /// 请求「清空 + 重跑 on_start」，也就是重建初始地形（等价于按 N）。
    fn request_rebuild(&self) {
        self.inner.lock().requests.push(WorldRequest::RebuildTerrain);
    }

    /// 请求停掉**全部**声音（含循环的背景音乐）。下一帧生效。
    fn stop_all_sounds(&self) {
        self.inner.lock().requests.push(WorldRequest::StopAllSounds);
    }

    /// 请求暂停 / 继续模拟（等价于按空格）。
    fn request_pause(&self, paused: bool) {
        self.inner.lock().requests.push(WorldRequest::SetPaused(paused));
    }

    /// 请求改笔刷半径（会被夹到 1..=128）。
    fn request_brush(&self, radius: f32) {
        self.inner
            .lock()
            .requests
            .push(WorldRequest::SetBrushRadius(radius));
    }

    /// 请求把当前元素切到某个名字（等价于用 Tab/滚轮找到它）。
    fn request_material(&self, name: &str) {
        self.inner
            .lock()
            .requests
            .push(WorldRequest::SelectMaterial(name.to_string()));
    }

    /// 还排着多少条未执行的命令（一般不用管，调试用）。
    fn pending_requests(&self) -> usize {
        self.inner.lock().requests.len()
    }
}
