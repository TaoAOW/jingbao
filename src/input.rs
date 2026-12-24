//! 输入：选元素、调笔刷、平移缩放相机、画。

use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::ctl::SimCtl;
use crate::engine::{MaterialId, SharedWorld, World as EngineWorld, ID_VOID};
use crate::script::{self, Scripts};
use crate::ui::render::UiOpen;

/// 笔刷状态。
#[derive(Resource)]
pub struct Brush {
    pub radius: i32,
    /// 打开后左键也是「擦除」。
    pub erase: bool,
}

/// 游戏 / 编辑两种模式。
///
/// **默认是编辑模式**（左键画笔）—— 沙盘与「阵」的玩法都建立在左键绘画上，
/// 不能因为加了战斗就把左键抢走。按 `F` 切到游戏模式：左键变成朝鼠标施法。
/// 两个模式互斥的原因很直接：左键只能有一个含义。
#[derive(Resource)]
pub struct GameMode {
    /// true = 编辑模式（左键画笔）。默认 true。
    pub edit: bool,
}

impl Default for GameMode {
    fn default() -> Self {
        Self { edit: true }
    }
}

/// 可绘制的元素列表（下标 → 元素 id）。
///
/// 选取方式有两种：数字键 `1..0`（只覆盖前 10 个）和**循环切换**。
/// 元素数量会一直涨，所以循环切换才是主要手段。
#[derive(Resource)]
pub struct Selection {
    pub ids: Vec<MaterialId>,
    pub index: usize,
}

impl Selection {
    pub fn current(&self) -> MaterialId {
        self.ids.get(self.index).copied().unwrap_or(ID_VOID)
    }
    pub fn len(&self) -> usize {
        self.ids.len()
    }
    /// 切到下一个元素（循环）。
    pub fn next(&mut self) {
        if !self.ids.is_empty() {
            self.index = (self.index + 1) % self.ids.len();
        }
    }
    /// 切到上一个元素（循环）。
    pub fn prev(&mut self) {
        if !self.ids.is_empty() {
            self.index = (self.index + self.ids.len() - 1) % self.ids.len();
        }
    }
}

const DIGITS: [KeyCode; 10] = [
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
    KeyCode::Digit5,
    KeyCode::Digit6,
    KeyCode::Digit7,
    KeyCode::Digit8,
    KeyCode::Digit9,
    KeyCode::Digit0,
];

/// 转发给脚本 `on_key` 钩子的按键（只用 ASCII 名字，避免键名不统一）。
///
/// 加键就加在这里。注意**别和功能键撞**：`Tab/E/Q`（选元素）、`[` `]`（笔刷）、
/// `X/C/N/R/F5/F11`、方向键、`+/-` 都已经有主了。
const FORWARDED_KEYS: [KeyCode; 17] = [
    KeyCode::Space,
    KeyCode::KeyN,
    KeyCode::KeyX,
    KeyCode::KeyC,
    KeyCode::KeyG,
    KeyCode::KeyH,
    KeyCode::KeyB,
    // 「盖预制件」：轮换预制件（阵法 / 电路 / 咒），左键点一下盖出来。
    // 为什么由引擎转发而不是 Python 自己读键：脚本只能通过这张表拿到按键。
    KeyCode::KeyP,
    // 兼容已有脚本监听的按键，法术本身在 player_control 里处理。
    KeyCode::KeyZ,
    KeyCode::KeyV,
    KeyCode::KeyT,
    KeyCode::KeyS,
    KeyCode::KeyO,
    // 音效演示用（scripts/hooks/20_sound.py）
    KeyCode::KeyM, // 背景音乐开关
    KeyCode::KeyJ, // jump
    KeyCode::KeyK, // boom
    KeyCode::KeyL, // sizzle
];

/// 交给脚本「按住状态」的键。**顺序必须与 `engine::SCRIPT_KEYS` 逐个一致。**
const SCRIPT_KEYCODES: [KeyCode; 10] = [
    KeyCode::KeyW,
    KeyCode::KeyA,
    KeyCode::KeyS,
    KeyCode::KeyD,
    KeyCode::Space,
    KeyCode::ShiftLeft,
    KeyCode::ArrowLeft,
    KeyCode::ArrowRight,
    KeyCode::ArrowUp,
    KeyCode::ArrowDown,
];

/// 键盘：选择元素、笔刷、暂停、清屏、转发按键给脚本。
///
/// **相机不在这里。** 平移 / 缩放 / 复位全部由 `render::update_viewport` 负责，
/// 因为那三件事都需要「现在看的是哪一块」，而那个事实的唯一来源是
/// `Viewport` 资源。原因见 `render::Viewport` 的文档。
#[allow(clippy::too_many_arguments)]
pub fn keyboard(
    keys: Res<ButtonInput<KeyCode>>,
    mut wheel: MessageReader<MouseWheel>,
    mut brush: ResMut<Brush>,
    mut selection: ResMut<Selection>,
    mut ctl: ResMut<SimCtl>,
    mut ui_open: ResMut<UiOpen>,
    scripts: Res<Scripts>,
    world: Res<SharedWorld>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    lab: Option<Res<crate::bridge::LabMode>>,
) {
    // 练习场：**只**把「按住」状态喂给脚本（角色要走路），旧快捷键全部停用。
    //
    // 这条门必须在最前面：任务书 1 要求练习场屏蔽普通画笔、法术、自由生成物料
    // 和旧全局快捷键，否则玩家可以直接画冰绕过水和冷量的约束。
    if lab.as_deref().is_some_and(|l| l.on) {
        let mut bits = 0u32;
        for (i, k) in SCRIPT_KEYCODES.iter().enumerate() {
            if keys.pressed(*k) {
                bits |= 1 << i;
            }
        }
        world.lock().keys.0 = bits;
        return;
    }
    // --- 脚本 UI 开关 ---
    //
    // `Esc` 一按就切换。面板**默认是关的**，理由见 `UiOpen` 的文档：
    // 面板悬浮在沙盘上，开着的时候点按钮会连带把元素画进沙盘。
    // 与其做「点击不穿透」的命中测试，不如把语义定成
    // **UI 打开 = 沙盘输入停用**，规则简单到不用记。
    if keys.just_pressed(KeyCode::Escape) {
        ui_open.0 = !ui_open.0;
        info!(
            "脚本 UI：{}",
            if ui_open.0 {
                "打开（笔刷已停用，再按 Esc 关闭）"
            } else {
                "关闭（沙盘输入恢复）"
            }
        );
    }

    // --- 选元素 ---
    //
    // 数字键只有 10 个，而元素数量会一直涨，所以「循环切换」才是主要手段：
    //   Tab / E / 滚轮下  → 下一个
    //   Shift+Tab / Q / 滚轮上 → 上一个
    let index_before = selection.index;
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    if keys.just_pressed(KeyCode::Tab) || keys.just_pressed(KeyCode::KeyE) {
        if shift {
            selection.prev();
        } else {
            selection.next();
        }
    }
    if keys.just_pressed(KeyCode::KeyQ) {
        selection.prev();
    }
    let mut scroll = 0.0f32;
    for ev in wheel.read() {
        scroll += ev.y;
    }
    if scroll > 0.0 {
        selection.prev();
    } else if scroll < 0.0 {
        selection.next();
    }

    for (i, key) in DIGITS.iter().enumerate() {
        if keys.just_pressed(*key) && i < selection.ids.len() {
            selection.index = i;
        }
    }

    // --- 笔刷大小 ---
    //
    // 下限是 **0**，不是 1：半径 0 只画一格，这是「画阵」必须的精度。
    // 半径 1 画的是一枚十字（5 格），拖一笔就是 2 格宽的带子 ——
    // 而阵的线宽要能精确到 1，否则「线宽 = 载流」这条规则根本没机会成立。
    if keys.just_pressed(KeyCode::BracketLeft) {
        brush.radius = (brush.radius - 1).max(0);
    }
    if keys.just_pressed(KeyCode::BracketRight) {
        brush.radius = (brush.radius + 1).min(128);
    }

    // --- 开关 ---
    if keys.just_pressed(KeyCode::Space) {
        ctl.paused = !ctl.paused;
    }
    if keys.just_pressed(KeyCode::KeyX) {
        brush.erase = !brush.erase;
    }
    if keys.just_pressed(KeyCode::KeyC) {
        world.lock().grid.clear();
    }
    if keys.just_pressed(KeyCode::F11) {
        if let Ok(mut win) = windows.single_mut() {
            win.mode = match win.mode {
                bevy::window::WindowMode::BorderlessFullscreen(_) => {
                    bevy::window::WindowMode::Windowed
                }
                _ => bevy::window::WindowMode::BorderlessFullscreen(
                    bevy::window::MonitorSelection::Primary,
                ),
            };
        }
    }

    // --- 相机：平移 / 缩放 / 复位 **不在这里了** ---
    //
    // 这三件事现在全部由 `render::update_viewport` 负责，因为它们都需要知道
    // 「现在看的是哪一块」，而这个事实的唯一来源是 `Viewport` 资源。
    // 留在这里直接改相机 `Transform` 就会出现两个来源 —— 同类的坑不再踩第二遍。


    // --- 转发给脚本 ---
    // 选择变了就说一声：这条日志曾经用来抓「画阵时笔的材料自己变了」，
    // 而那种 bug 不报错、只表现成「按 G 没反应」。
    if selection.index != index_before {
        info!(
            "[选元素] {} → {}：{}",
            index_before + 1,
            selection.index + 1,
            scripts.0.mats.name(selection.current())
        );
    }
    if !scripts.0.hooks.on_key.is_empty() {
        for k in FORWARDED_KEYS {
            if keys.just_pressed(k) {
                script::run_on_key(
                    &scripts.0,
                    &world,
                    &format!("{k:?}"),
                    scripts.0.config.python_budget_ms,
                );
            }
        }
    }

    // --- 「按住」状态给脚本 ---
    //
    // `on_key` 只在按下那一刻响一次，做不了「按住一直走」。角色的移动要的是
    // 持续状态，所以这里每帧把掩码刷进 World，脚本用 `w.key_down("KeyA")` 读。
    //
    // 时序：本系统在 `Update` 里跑，`on_tick` 在 `FixedUpdate` 里跑，
    // 两者之间最多差一帧（16 ms）。对一个走路速度 60 格/秒的角色是 1 格，
    // 人眼看不出来，不值得为它把整条输入搬进 FixedUpdate。
    {
        let mut bits = 0u32;
        for (i, k) in SCRIPT_KEYCODES.iter().enumerate() {
            if keys.pressed(*k) {
                bits |= 1 << i;
            }
        }
        world.lock().keys.0 = bits;
    }
}

/// 鼠标：左键画当前元素，右键擦除。
///
/// **脚本 UI 打开时整个停用** —— 这是「点 UI 会把元素画到界面上」那个 bug 的修法，
/// 理由见 `UiOpen` 的文档。
pub fn mouse_paint(
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform), With<crate::render::WorldCamera>>,
    world: Res<SharedWorld>,
    scripts: Res<Scripts>,
    ui_open: Res<UiOpen>,
    mode: Res<GameMode>,
    brush: Res<Brush>,
    selection: Res<Selection>,
    lab: Option<Res<crate::bridge::LabMode>>,
) {
    // --- 光标：每帧都记一次，**必须在所有 early-return 之前** ---
    //
    // 脚本靠它画准星、预览预制件落点、给咒选目标。要是写在后面（比如只在
    // 按下鼠标时才更新），准星就会卡在最后一次落笔的位置 ——
    // 而那种 bug 看起来像「准星不准」，不会像「代码没跑」。
    if let (Ok(window), Ok((camera, cam_tf))) = (windows.single(), cameras.single()) {
        if let Some(cur) = window.cursor_position() {
            if let Ok(p) = camera.viewport_to_world_2d(cam_tf, cur) {
                // 和全项目一致的坐标约定：格 (x, y) 的中心在 (x+0.5, -(y+0.5))。
                world.lock().cursor = Some((p.x, -p.y));
            }
        }
    }

    // 游戏模式下左键是「施法」，不能同时当画笔。
    //
    // 练习场同理：左键是「点印座 / 点缺口 / 点探针」，不是画笔。光标已经在上面
    // 记过了，所以悬停高亮照常工作。
    if lab.as_deref().is_some_and(|l| l.on) {
        return;
    }
    if !mode.edit {
        return;
    }
    if ui_open.0 {
        // 只在「刚按下」的那一刻提示，不是每帧刷屏。
        // 这条日志同时也是最有用的用户反馈：笔刷没反应时，日志会直接告诉你
        // 是因为 UI 开着，而不是让你怀疑按键坏了或者代码坏了。
        if buttons.just_pressed(MouseButton::Left) || buttons.just_pressed(MouseButton::Right) {
            info!("脚本 UI 打开中：这次点击不会落到沙盘（按 Esc 关闭 UI 再画）");
        }
        return; // UI 打开：不碰沙盘
    }
    let painting = buttons.pressed(MouseButton::Left);
    let erasing = buttons.pressed(MouseButton::Right);
    if !painting && !erasing {
        return;
    }

    let Ok(window) = windows.single() else {
        return;
    };
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    let Ok((camera, cam_tf)) = cameras.single() else {
        return;
    };
    let Ok(world_pos) = camera.viewport_to_world_2d(cam_tf, cursor) else {
        return;
    };

    // 坐标约定见 render.rs：格 (x, y) 的中心在 (x + 0.5, -(y + 0.5))
    let gx = world_pos.x.floor() as i32;
    let gy = (-world_pos.y).floor() as i32;
    let erasing = erasing || (painting && brush.erase);
    let id = if erasing { ID_VOID } else { selection.current() };

    {
        let mut w = world.lock();
        let EngineWorld { grid, mats, .. } = &mut *w;
        grid.paint_circle(mats.defs(), gx, gy, brush.radius, id);
    }

    if !scripts.0.hooks.on_paint.is_empty() {
        script::run_on_paint(
            &scripts.0,
            &world,
            gx,
            gy,
            brush.radius,
            id,
            scripts.0.config.python_budget_ms,
        );
    }
}

/// 玩家控制：A/D 走、W 跳、左键朝鼠标施法；`F` 切换编辑 / 游戏模式。
///
/// 这里每帧只做两件事：**写移动输入**和**发弹丸**。真正的位移在固定 tick 的
/// `sprite::step` 里跑 —— 和模拟层同一条纪律：帧率不能影响物理步长。
pub fn player_control(
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform), With<crate::render::WorldCamera>>,
    world: Res<SharedWorld>,
    mut mode: ResMut<GameMode>,
    ui_open: Res<UiOpen>,
    lab: Option<Res<crate::bridge::LabMode>>,
) {
    // 练习场里没有火花弹、没有模式切换（F 在练习场是「反馈端」）。
    if lab.as_deref().is_some_and(|l| l.on) {
        return;
    }
    if keys.just_pressed(KeyCode::KeyF) {
        mode.edit = !mode.edit;
        info!(
            "模式：{}",
            if mode.edit {
                "编辑（左键画笔）"
            } else {
                "战斗（A/D 走，W 跳，左键火花弹，S/O/I 大火球/天雷/冰锥）"
            }
        );
    }
    if ui_open.0 {
        return;
    }

    // 鼠标悬停由 mouse_paint 单独维护。无施法输入时无需重复投影、锁世界和查材质表。
    let cast = keys.any_just_pressed([
        KeyCode::KeyS, KeyCode::KeyO, KeyCode::KeyI,
        KeyCode::KeyZ, KeyCode::KeyV, KeyCode::KeyU,
    ]);
    if !cast && (mode.edit || !buttons.pressed(MouseButton::Left)) {
        return;
    }

    // 先拿到光标的世界坐标：施法和法术都要用。
    let cursor = {
        let (Ok(window), Ok((camera, cam_tf))) = (windows.single(), cameras.single()) else {
            return;
        };
        let Some(cursor) = window.cursor_position() else {
            return;
        };
        camera.viewport_to_world_2d(cam_tf, cursor).ok()
    };
    let Some(wp) = cursor else {
        return;
    };
    let (mx, my) = (wp.x, -wp.y);

    let mut w = world.lock();

    // ---- 法术：S / O / I / Z / V / U ----
    //
    // 和编辑/战斗模式无关：法术是「对世界做的事」，不是画笔。
    let fire = w.mats.id_or_void("fire");
    let ice = w.mats.id("ice").unwrap_or(fire);
    let wood = w.mats.id("wood").unwrap_or(ice);
    let plant = w.mats.id("plant").unwrap_or(wood);
    let virus = w.mats.id("virus").unwrap_or(fire);
    w.spells.fire_id = fire;
    w.spells.ice_id = ice;
    w.spells.wood_id = wood;
    w.spells.plant_id = plant;
    w.spells.virus_id = virus;

    if keys.just_pressed(KeyCode::KeyS) {
        let (px, py) = w
            .sprites
            .player()
            .map(|p| (p.x + 3.5, p.y + 5.0))
            .unwrap_or((mx - 24.0, my));
        w.spells.cast_fireball(px, py, mx - px, my - py);
        info!("[法术] 火球 → ({mx:.0}, {my:.0})");
    }
    if keys.just_pressed(KeyCode::KeyO) {
        w.spells.cast_thunder(mx, my);
        info!("[法术] 天雷 → ({mx:.0}, {my:.0})");
    }
    if keys.just_pressed(KeyCode::KeyI) {
        w.spells.cast_spike(mx, my);
        info!("[法术] 冰锥 → ({mx:.0}, {my:.0})");
    }
    if keys.just_pressed(KeyCode::KeyZ) {
        w.spells.cast_gas(mx, my);
        info!("[法术] 毒气 → ({mx:.0}, {my:.0})");
    }
    if keys.just_pressed(KeyCode::KeyV) {
        w.spells.cast_tree(mx, my);
        info!("[法术] 树木 → ({mx:.0}, {my:.0})");
    }
    if keys.just_pressed(KeyCode::KeyU) {
        w.spells.cast_hole(mx, my);
        info!("[法术] 黑洞 → ({mx:.0}, {my:.0})");
    }

    if mode.edit {
        return;
    }
    // 战斗模式：左键朝鼠标方向发一颗火花弹。
    // 移动/跳跃由 `scripts/mobs/20_hero.py` 的 `@sprite_behavior` 驱动
    // （那边用 `w.key_down` 读按住状态，热重载改手感不用编译）。
    if buttons.pressed(MouseButton::Left) {
        let p = w.sprites.player().map(|p| (p.x, p.y));
        if let Some((px, py)) = p {
            let dx = mx - (px + 0.5);
            let dy = my - (py + 0.5);
            let _ = w.sprites.cast(dx, dy, 95.0, 12.0, fire, [255, 210, 120]);
        }
    }
}
