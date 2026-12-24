//! 脚本 UI：**面板由 Python 声明，由 Bevy 渲染**。
//!
//! # 为什么要把 UI 做成「声明式 + 脚本驱动」
//!
//! 游戏 UI 的改动频率远高于引擎代码：今天加个「重力」滑条，明天把按钮挪个位置。
//! 如果这些都写死在 Rust 里，每次调 UI 都要重新编译。所以这一层的分工和元素、
//! 实体完全一致：
//!
//! ```text
//!   Python：声明有哪些面板、哪些控件、点了之后干什么
//!   Rust  ：把它渲染成 Bevy UI 节点，处理悬停/点击/拖拽，把事件回传给脚本
//! ```
//!
//! ```python
//! from engine import ui
//!
//! ui.panel("main", title="沙盘控制台", x=12, y=210, width=250, widgets=[
//!     ui.label("—— 世界 ——"),
//!     ui.button("清空世界", "clear"),
//!     ui.button("重建地形", "rebuild"),
//!     ui.toggle("暂停模拟", "pause"),
//!     ui.stepper("笔刷半径", "brush", value=6, min=1, max=32),
//!     ui.slider("重力", "gravity", value=520, min=0, max=2000, step=20),
//!     ui.choice("当前元素", "pick", ["石头", "沙子", "水"]),
//! ])
//!
//! @on_ui
//! def on_widget(w, uid, value):
//!     ...
//! ```
//!
//! # 关于「滑块」
//!
//! 这里没有用鼠标坐标去算百分比，而是做成**分段条**：整条轨道切成 N 个小格子，
//! 点第 k 格就等于把值设成对应比例。好处是：
//!
//! * 不需要把「窗口逻辑像素」「UI 全局变换」「节点物理尺寸」三者对齐，
//!   而这三者的换算正是 Bevy UI 里最容易出错、最难调的地方；
//! * 天然是离散的 —— 笔刷半径、重力这种参数本来就该取整；
//! * 点击即生效，不用维护拖拽状态。
//!
//! 真需要连续拖拽的话，Bevy 自带 `bevy_ui_widgets` 里的 `Slider` 组件，
//! 打开 `bevy_ui_widgets` feature 就能用（见文档「下一步」）。

pub mod render;

use std::collections::HashMap;

// ---------------------------------------------------------------------------
// 控件
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidgetKind {
    /// 纯文字标题行。
    Label,
    /// 一条分隔线。
    Separator,
    /// 按一下就触发。
    Button,
    /// 开关：值 0 或 1。
    Toggle,
    /// `[−] 标签：值 [+]`。
    Stepper,
    /// 分段滑条：点第 k 格设成对应比例。
    Slider,
    /// 在若干选项里轮换。
    Choice,
}

impl WidgetKind {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "label" | "text" => WidgetKind::Label,
            "separator" | "sep" | "line" => WidgetKind::Separator,
            "button" | "btn" => WidgetKind::Button,
            "toggle" | "check" | "checkbox" => WidgetKind::Toggle,
            "stepper" | "number" | "int" => WidgetKind::Stepper,
            "slider" | "bar" => WidgetKind::Slider,
            "choice" | "select" | "enum" => WidgetKind::Choice,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Widget {
    pub kind: WidgetKind,
    /// 全局唯一标识。控件产生事件时把它回传给脚本，脚本用 `ui.set(uid, ...)` 改它。
    pub uid: String,
    pub text: String,
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    /// `Choice` 用；`Slider` 时 [0] 是分段数（以 `step` 复用，见 `notches`）。
    pub options: Vec<String>,
    /// `Slider` 的分段数。
    pub notches: u32,
    pub visible: bool,
}

impl Widget {
    pub fn new(kind: WidgetKind, uid: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            kind,
            uid: uid.into(),
            text: text.into(),
            value: 0.0,
            min: 0.0,
            max: 1.0,
            step: 1.0,
            options: Vec::new(),
            notches: 12,
            visible: true,
        }
    }

    /// 把值夹到 [min, max] 并对齐到 step。
    pub fn clamp_value(&self, v: f32) -> f32 {
        let v = v.clamp(self.min, self.max);
        if self.step > 0.0 {
            let n = ((v - self.min) / self.step).round();
            (self.min + n * self.step).clamp(self.min, self.max)
        } else {
            v
        }
    }

    /// 值在 [min, max] 里的归一化位置 0..1。
    pub fn ratio(&self) -> f32 {
        if (self.max - self.min).abs() < 1e-6 {
            0.0
        } else {
            ((self.value - self.min) / (self.max - self.min)).clamp(0.0, 1.0)
        }
    }

    pub fn is_on(&self) -> bool {
        self.value >= 0.5
    }

    /// `Choice` 当前选中的下标。
    pub fn choice_index(&self) -> usize {
        (self.value.round().max(0.0) as usize).min(self.options.len().saturating_sub(1))
    }

    /// 显示用的文字。
    pub fn display(&self) -> String {
        match self.kind {
            WidgetKind::Label => self.text.clone(),
            WidgetKind::Separator => "─".repeat(24),
            WidgetKind::Button => self.text.clone(),
            WidgetKind::Toggle => {
                format!("{} {}", if self.is_on() { "[✓]" } else { "[  ]" }, self.text)
            }
            WidgetKind::Stepper | WidgetKind::Slider => {
                format!("{}：{}", self.text, fmt_num(self.value))
            }
            WidgetKind::Choice => {
                let cur = self
                    .options
                    .get(self.choice_index())
                    .cloned()
                    .unwrap_or_default();
                // 这里刻意只用 ASCII 的 '>'：`▸`/`»` 这类箭头在中文字体
                // （Noto Sans SC）里没有对应字形，会渲染成一个方框。
                format!("{}：{} >", self.text, cur)
            }
        }
    }
}

/// 整数就不显示小数点，省得「笔刷半径：6.0」这种别扭。
pub fn fmt_num(v: f32) -> String {
    if (v - v.round()).abs() < 1e-3 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.2}")
    }
}

// ---------------------------------------------------------------------------
// 面板
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Panel {
    pub id: String,
    pub title: String,
    /// 左上角位置（屏幕逻辑像素，相对于窗口左上角）。
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub widgets: Vec<Widget>,
    /// 常显面板**当前**要不要显示。
    ///
    /// 和 `always` 是两件事：`always` 说「它归不归 Esc 管」，
    /// `shown` 说「这一刻要不要亮」。法术书页就是 `always + shown=false` ——
    /// 按一下 Z 亮几秒，然后自己收起来，既不用 Esc，也不长期占屏幕。
    pub shown: bool,
    /// **常显面板**：不受 Esc 的开关影响，一直看得见。
    ///
    /// 存在的理由：法术栏 / 逻辑门栏这种东西是**读数**，不是菜单。
    /// 要求玩家先按 Esc 才能看见「我现在拿的是什么法术」，等于没有 UI ——
    /// 而且 Esc 一开还会把笔刷停用，两件事混在一个键上。
    ///
    /// 常显面板仍然不接收输入（它们只是文字读数），所以不会挡住画笔。
    pub always: bool,
}

/// 控件回传给脚本的事件。
#[derive(Clone, Debug)]
pub struct UiEvent {
    pub uid: String,
    pub value: f32,
}

// ---------------------------------------------------------------------------
// 模型
// ---------------------------------------------------------------------------

/// UI 模型。放在 `World` 里，所以 Python 和 Rust 看到的是**同一份状态**。
#[derive(Default)]
pub struct UiModel {
    pub panels: Vec<Panel>,
    /// Rust 产生、等脚本消费的事件（每 tick 由 `main` 取走交给 `on_ui` 钩子）。
    pub events: Vec<UiEvent>,
    /// 结构版本号。声明变了就 +1，渲染层据此决定要不要重建节点。
    pub version: u32,
    /// uid → (面板下标, 控件下标)，避免每次查找都线性扫。
    index: HashMap<String, (usize, usize)>,
}

impl UiModel {
    pub fn add_panel(&mut self, panel: Panel) {
        self.version = self.version.wrapping_add(1);
        // 同 id 的面板覆盖旧的（热重载时正好）
        if let Some(i) = self.panels.iter().position(|p| p.id == panel.id) {
            self.panels[i] = panel;
        } else {
            self.panels.push(panel);
        }
        self.reindex();
    }

    fn reindex(&mut self) {
        self.index.clear();
        for (pi, p) in self.panels.iter().enumerate() {
            for (wi, w) in p.widgets.iter().enumerate() {
                self.index.insert(w.uid.clone(), (pi, wi));
            }
        }
    }

    pub fn widget(&self, uid: &str) -> Option<&Widget> {
        let (pi, wi) = *self.index.get(uid)?;
        self.panels.get(pi)?.widgets.get(wi)
    }

    /// 脚本改控件值。返回是否找到了这个 uid。
    pub fn set(&mut self, uid: &str, value: f32) -> bool {
        let Some((pi, wi)) = self.index.get(uid).copied() else {
            return false;
        };
        let Some(w) = self.panels.get_mut(pi).and_then(|p| p.widgets.get_mut(wi)) else {
            return false;
        };
        w.value = w.clamp_value(value);
        true
    }

    /// 脚本改控件的**显示文字**（状态读数用）。
    ///
    /// 和 `set` 是两件事：`set` 改「值」，只对 toggle / slider / stepper 这类
    /// 有显示格式的控件有意义；而 `label` 显示的是 `text`，
    /// 所以想拿 label 当实时状态行，就必须能改文字。
    /// 两个都得有，不然最自然的那个用法就用不了。
    pub fn set_text(&mut self, uid: &str, text: &str) -> bool {
        let Some((pi, wi)) = self.index.get(uid).copied() else {
            return false;
        };
        let Some(w) = self.panels.get_mut(pi).and_then(|p| p.widgets.get_mut(wi)) else {
            return false;
        };
        if w.text != text {
            w.text = text.to_string();
        }
        true
    }

    pub fn get(&self, uid: &str) -> Option<f32> {
        self.widget(uid).map(|w| w.value)
    }

    /// 渲染层处理完点击后调这个：写回值并记一条事件。
    pub fn emit(&mut self, uid: &str, value: f32) {
        if self.set(uid, value) {
            let v = self.get(uid).unwrap_or(value);
            self.events.push(UiEvent {
                uid: uid.to_string(),
                value: v,
            });
        }
    }

    /// 取走所有待处理事件（交给 Python）。
    pub fn drain_events(&mut self) -> Vec<UiEvent> {
        std::mem::take(&mut self.events)
    }
}
