//! 脚本 UI 的 Bevy 渲染层。
//!
//! 三个系统，职责分明：
//!
//! | 系统 | 时机 | 干什么 |
//! |---|---|---|
//! | [`rebuild_ui`] | 声明变了才跑 | 按 `UiModel` 重建整棵 UI 节点树 |
//! | [`sync_ui_visuals`] | 每帧 | 把模型里的值刷到文字/底色/分段条上 |
//! | [`ui_interact`] | 每帧 | 处理点击，算出新值写回模型并发事件 |
//!
//! **重建和刷新是分开的**：UI 结构很少变（加个按钮才变），但值每帧都可能变
//! （暂停、笔刷半径……）。如果值一变就重建整棵树，布局会每帧重算、节点会每帧
//! 换一轮，既卡又容易闪。所以结构只在 `UiModel::version` 变化时重建。

use bevy::prelude::*;

use super::{fmt_num, WidgetKind, Widget as UiWidgetModel};
use crate::engine::SharedWorld;
use crate::render::{font_at, no_wrap, UiFont};

// ---------------------------------------------------------------------------
// 组件与资源
// ---------------------------------------------------------------------------

/// 面板根节点。字段存面板 id，只为日志里能说清重建了哪几个。
#[derive(Component)]
pub struct UiPanelRoot(pub String);

/// 控件的文字节点。
#[derive(Component)]
pub struct UiWidgetText {
    pub uid: String,
}

/// 需要按状态换底色的节点（整行、以及滑条的分段格子）。
#[derive(Component)]
pub struct UiWidgetBg {
    pub uid: String,
    /// 这是第几段（只有 Slider 的分段格子会用到；整行是 `None`）。
    pub notch: Option<u32>,
}

/// 可点击部件。点击后按 `role` 决定怎么改值。
#[derive(Component)]
pub struct UiRole {
    pub uid: String,
    pub role: Role,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// 整行可点（Button / Toggle / Choice，以及 Stepper 的行 —— 点行 = +1）。
    Row,
    /// 步进器的 `−`。
    Minus,
    /// 步进器的 `+`。
    Plus,
    /// 滑条的第 k 段。
    Notch(u32),
    /// **只为悬停高亮而存在**，不产生事件。
    ///
    /// 滑条的行用它：整行需要跟着鼠标变亮，但点行本身没有意义
    /// （值由那排小格子决定），所以要有个「拿 Interaction 但不发事件」的档位。
    Hover,
}

/// 记录已经建好的结构版本。
#[derive(Resource, Default)]
pub struct UiBuilt {
    pub version: u32,
    pub built: bool,
}

/// 脚本 UI 面板是否展开。`Esc` 切换，**默认关闭**。
///
/// # 为什么默认关，而不是「想办法让点击不穿透」
///
/// 面板悬浮在沙盘上方。开着的时候点按钮，鼠标事件会**同时**被笔刷系统看到，
/// 于是在界面上按左键就会往沙盘里画元素（用户报的 bug）。
///
/// 技术上当然可以做命中测试（算出面板矩形，判断光标在不在里面），但那条路
/// 要么再碰一次坐标系换算（这个项目已经在这上面栽过），要么得给每个面板挂
/// 交互组件，而且总有漏掉的情形：点在面板的空白处、点在两个面板中间……
///
/// 换个角度想：**UI 打开的时候，用户本来就不该同时在操作沙盘。**
/// 所以直接把语义定成「UI 打开 = 沙盘输入停用」，一次解决所有穿透问题，
/// 而且规则简单到不用记。
#[derive(Resource)]
pub struct UiOpen(pub bool);

impl Default for UiOpen {
    fn default() -> Self {
        Self(false)
    }
}

fn panel_display(open: bool) -> Display {
    if open {
        Display::Flex
    } else {
        Display::None
    }
}

/// 面板可见性跟着 `UiOpen` 走。**不重建节点树**，只改 `Display`。
///
/// 面板的显示规则**只有这一处**：常显的看自己的 `shown`，其余的跟 Esc 走。
pub fn apply_ui_visibility(
    ui_open: Res<UiOpen>,
    world: Res<crate::engine::SharedWorld>,
    mut roots: Query<(&UiPanelRoot, &mut Node)>,
) {
    let (open, states) = {
        let g = world.lock();
        let states: Vec<(String, bool, bool)> = g
            .ui
            .panels
            .iter()
            .map(|p| (p.id.clone(), p.always, p.shown))
            .collect();
        (ui_open.0, states)
    };
    for (marker, mut n) in &mut roots {
        let Some((_, always, shown)) = states.iter().find(|(id, _, _)| *id == marker.0) else {
            continue;
        };
        let want = if *always {
            if *shown {
                Display::Flex
            } else {
                Display::None
            }
        } else {
            panel_display(open)
        };
        if n.display != want {
            n.display = want;
        }
    }
}

// ---------------------------------------------------------------------------
// 配色
// ---------------------------------------------------------------------------

const PANEL_BG: Color = Color::srgba(0.05, 0.07, 0.10, 0.90);
const PANEL_BORDER: Color = Color::srgba(0.35, 0.55, 0.75, 0.55);
const TITLE_FG: Color = Color::srgb(0.72, 0.86, 1.0);
const LABEL_FG: Color = Color::srgb(0.88, 0.92, 0.96);
const SEP_FG: Color = Color::srgba(0.45, 0.55, 0.65, 0.60);

const ROW_IDLE: Color = Color::srgba(0.13, 0.17, 0.23, 0.85);
const ROW_HOVER: Color = Color::srgba(0.22, 0.30, 0.40, 0.95);
const ROW_PRESS: Color = Color::srgba(0.30, 0.42, 0.56, 1.0);
const BTN_IDLE: Color = Color::srgba(0.16, 0.26, 0.40, 0.95);
const TOGGLE_ON: Color = Color::srgba(0.16, 0.42, 0.26, 0.95);
const TOGGLE_OFF: Color = Color::srgba(0.20, 0.21, 0.24, 0.95);
const NOTCH_ON: Color = Color::srgba(0.35, 0.72, 0.95, 1.0);
const NOTCH_OFF: Color = Color::srgba(0.20, 0.24, 0.30, 1.0);

const FONT_SIZE: f32 = 12.5;

// ---------------------------------------------------------------------------
// 重建结构
// ---------------------------------------------------------------------------

pub fn rebuild_ui(
    world: Res<SharedWorld>,
    ui_font: Res<UiFont>,
    ui_open: Res<UiOpen>,
    mut built: ResMut<UiBuilt>,
    mut commands: Commands,
    roots: Query<(&UiPanelRoot, Entity)>,
) {
    let guard = world.lock();
    let ui = &guard.ui;
    if built.built && built.version == ui.version {
        return;
    }

    // 推倒重来。`despawn()` 在 Bevy 0.16+ 是递归的，子节点会一起走。
    let old: Vec<String> = roots.iter().map(|(r, _)| r.0.clone()).collect();
    for (_, e) in &roots {
        commands.entity(e).despawn();
    }
    if !old.is_empty() {
        info!("脚本 UI 重建：移除旧面板 {:?}", old);
    }

    for panel in &ui.panels {
        let root = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(panel.x),
                    top: Val::Px(panel.y),
                    width: Val::Px(panel.width),
                    // 建出来的时候就按当前状态决定显不显示（规则见 `apply_ui_visibility`）
                    display: if panel.always {
                        if panel.shown {
                            Display::Flex
                        } else {
                            Display::None
                        }
                    } else {
                        panel_display(ui_open.0)
                    },
                    flex_direction: FlexDirection::Column,
                    // 行距和留白都收得很紧：面板窄、控件多，放松一点就会被
                    // 窗口底边裁掉（第一版就是这么翻车的）。
                    padding: UiRect::all(Val::Px(6.0)),
                    row_gap: Val::Px(2.0),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(PANEL_BG),
                BorderColor::all(PANEL_BORDER),
                UiPanelRoot(panel.id.clone()),
            ))
            .id();

        commands.entity(root).with_children(|p| {
            // 标题
            p.spawn((
                Text::new(panel.title.clone()),
                font_at(FONT_SIZE + 1.5, &ui_font),
                no_wrap(),
                TextColor(TITLE_FG),
                Node {
                    margin: UiRect::bottom(Val::Px(2.0)),
                    ..default()
                },
            ));

            for w in &panel.widgets {
                spawn_widget(p, w, &ui_font);
            }
        });
    }

    built.version = ui.version;
    built.built = true;

    if !ui.panels.is_empty() {
        info!("脚本 UI 已就绪：\n{}", describe(ui));
    }
}

fn spawn_widget(parent: &mut ChildSpawnerCommands, w: &UiWidgetModel, ui_font: &UiFont) {
    if !w.visible {
        return;
    }

    // 每一行都是「行节点 + 一个文字子节点」，步进器/滑条再挂几个可点的小格子。
    // 统一成行节点是为了让视觉和交互都只有一个入口，省得每种控件写一套。
    let mut row = parent.spawn((
        Node {
            width: Val::Percent(100.0),
            min_height: Val::Px(17.0),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(3.0),
            padding: UiRect::axes(Val::Px(4.0), Val::Px(0.0)),
            ..default()
        },
        BackgroundColor(Color::NONE),
        UiWidgetBg {
            uid: w.uid.clone(),
            notch: None,
        },
    ));

    // 哪些行需要 `Interaction`？
    //
    // `Interaction` 由 `Button` 带出来（它是 Button 的必需组件之一），
    // 而**只有带 `Interaction` 的节点才会被 `sync_ui_visuals` 用悬停状态刷新**。
    // 所以这里要一次列全：漏掉任何一种控件，它的行就会既没有背景色、
    // 也没有悬停高亮（而且不报错 —— 这正是之前 Stepper / Slider 的问题）。
    let row_role = match w.kind {
        WidgetKind::Button | WidgetKind::Toggle | WidgetKind::Choice => Some(Role::Row),
        // 点步进器的行 = +1（− / + 那两个小按钮太难点）
        WidgetKind::Stepper => Some(Role::Row),
        // 滑条整行只要悬停变亮，点它本身不改变值
        WidgetKind::Slider => Some(Role::Hover),
        WidgetKind::Label | WidgetKind::Separator => None,
    };
    if let Some(role) = row_role {
        row.insert((Button, UiRole { uid: w.uid.clone(), role }));
    }

    row.with_children(|r| {
        // 文字：占满剩余宽度
        let (fg, size) = match w.kind {
            WidgetKind::Label => (TITLE_FG, FONT_SIZE + 0.5),
            WidgetKind::Separator => (SEP_FG, FONT_SIZE),
            _ => (LABEL_FG, FONT_SIZE),
        };
        r.spawn((
            Text::new(w.display()),
            font_at(size, ui_font),
            no_wrap(),
            TextColor(fg),
            Node {
                flex_grow: 1.0,
                ..default()
            },
            UiWidgetText { uid: w.uid.clone() },
        ));

        match w.kind {
            WidgetKind::Separator => {}

            WidgetKind::Stepper => {
                // 先把 `−` 放在左边不好看，这里放右侧：文字已占满，两个按钮固定宽
                for (role, glyph) in [(Role::Minus, "−"), (Role::Plus, "+")] {
                    r.spawn((
                        Text::new(glyph),
                        font_at(FONT_SIZE + 1.0, ui_font),
                        no_wrap(),
                        TextColor(LABEL_FG),
                        Node {
                            width: Val::Px(26.0),
                            justify_content: JustifyContent::Center,
                            ..default()
                        },
                        BackgroundColor(BTN_IDLE),
                        Button,
                        UiRole {
                            uid: w.uid.clone(),
                            role,
                        },
                    ));
                }
            }

            WidgetKind::Slider => {
                let n = w.notches.max(2);
                for k in 0..n {
                    r.spawn((
                        Node {
                            width: Val::Px(9.0),
                            height: Val::Px(12.0),
                            ..default()
                        },
                        BackgroundColor(NOTCH_OFF),
                        Button,
                        UiWidgetBg {
                            uid: w.uid.clone(),
                            notch: Some(k),
                        },
                        UiRole {
                            uid: w.uid.clone(),
                            role: Role::Notch(k),
                        },
                    ));
                }
            }

            _ => {}
        }
    });
}

// ---------------------------------------------------------------------------
// 刷新显示
// ---------------------------------------------------------------------------

pub fn sync_ui_visuals(
    world: Res<SharedWorld>,
    mut texts: Query<(&UiWidgetText, &mut Text, &mut TextColor)>,
    mut bgs: Query<(&UiWidgetBg, &mut BackgroundColor, Option<&Interaction>)>,
) {
    let guard = world.lock();
    let ui = &guard.ui;
    if ui.panels.is_empty() {
        return;
    }

    for (tag, mut text, mut color) in &mut texts {
        let Some(w) = ui.widget(&tag.uid) else {
            continue;
        };
        let s = w.display();
        if text.0 != s {
            text.0 = s;
        }
        // 守卫：值没变就别写。`Mut<T>` 的 DerefMut 会标记「已改动」，
        // 每帧无条件写会让 Bevy 每帧重新抽取一遍这些组件。
        let fg = match w.kind {
            WidgetKind::Label => TITLE_FG,
            WidgetKind::Separator => SEP_FG,
            _ => LABEL_FG,
        };
        if color.0 != fg {
            color.0 = fg;
        }
    }

    for (tag, mut bg, interaction) in &mut bgs {
        let Some(w) = ui.widget(&tag.uid) else {
            continue;
        };
        // `Option<&Interaction>`：Label / Separator 这些行没有交互组件，
        // 但它们同样挂着 `UiWidgetBg`。用 Option 之后它们会被正常匹配到、
        // 走 idle 分支 —— 而不是像以前那样**整个被查询排除**
        // （那会让 Stepper / Slider 行的背景永远是透明，悬停高亮是死代码）。
        let hovered = matches!(interaction, Some(Interaction::Hovered));
        let pressed = matches!(interaction, Some(Interaction::Pressed));

        let new = if let Some(k) = tag.notch {
            // 分段滑条：填到当前值对应的那一段
            let n = w.notches.max(2) as f32;
            let filled = (w.ratio() * (n - 1.0)).round();
            if (k as f32) <= filled {
                NOTCH_ON
            } else {
                NOTCH_OFF
            }
        } else {
            match w.kind {
                WidgetKind::Toggle if w.is_on() => {
                    if hovered {
                        TOGGLE_ON.mix(&Color::WHITE, 0.15)
                    } else {
                        TOGGLE_ON
                    }
                }
                WidgetKind::Button | WidgetKind::Choice => {
                    if pressed {
                        ROW_PRESS
                    } else if hovered {
                        ROW_HOVER
                    } else {
                        BTN_IDLE
                    }
                }
                WidgetKind::Toggle => {
                    if hovered {
                        TOGGLE_OFF.mix(&Color::WHITE, 0.12)
                    } else {
                        TOGGLE_OFF
                    }
                }
                WidgetKind::Stepper | WidgetKind::Slider => {
                    if pressed {
                        ROW_PRESS
                    } else if hovered {
                        ROW_HOVER
                    } else {
                        ROW_IDLE
                    }
                }
                _ => Color::NONE,
            }
        };
        if bg.0 != new {
            bg.0 = new;
        }
    }
}

// ---------------------------------------------------------------------------
// 交互
// ---------------------------------------------------------------------------

pub fn ui_interact(
    world: Res<SharedWorld>,
    q: Query<(&UiRole, &Interaction), Changed<Interaction>>,
) {
    let mut guard = world.lock();
    for (tag, interaction) in &q {
        if *interaction != Interaction::Pressed {
            continue;
        }
        let Some(w) = guard.ui.widget(&tag.uid) else {
            continue;
        };
        // 先把要用的东西抄出来，免得下面 &mut 借用冲突
        let (kind, value, step, min, max, n_opts, notches) = (
            w.kind,
            w.value,
            w.step,
            w.min,
            w.max,
            w.options.len(),
            w.notches,
        );

        let new_value = match tag.role {
            // 只为悬停高亮而存在的行，点击不发事件
            Role::Hover => continue,
            Role::Row => match kind {
                WidgetKind::Toggle => {
                    if value >= 0.5 {
                        0.0
                    } else {
                        1.0
                    }
                }
                WidgetKind::Choice => {
                    let n = n_opts.max(1) as f32;
                    (value + 1.0) % n
                }
                // 点步进器的行 = 加一格
                WidgetKind::Stepper => value + step,
                // 按钮：值没意义，固定回传 1.0，脚本只看 uid 就行
                _ => 1.0,
            },
            Role::Minus => value - step,
            Role::Plus => value + step,
            Role::Notch(k) => {
                let n = notches.max(2) as f32;
                min + (max - min) * (k as f32) / (n - 1.0)
            }
        };

        guard.ui.emit(&tag.uid, new_value);
    }
}

/// 给 HUD 用的一行说明：`ui.describe()` 的输出，方便日志里看清有哪些控件。
pub fn describe(ui: &super::UiModel) -> String {
    let mut out = String::new();
    for p in &ui.panels {
        out.push_str(&format!("[{}] {}（{} 个控件）\n", p.id, p.title, p.widgets.len()));
        for w in &p.widgets {
            out.push_str(&format!("    {:?} {} = {}\n", w.kind, w.uid, fmt_num(w.value)));
        }
    }
    out
}
