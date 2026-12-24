//! 练习场的 Bevy 侧：建场、输入、每子步推进、覆盖层标记、HUD。
//!
//! 这一层只做「搬运」：把输入变成 [`Lab`] 的方法调用，把 [`Lab`] 的状态变成
//! 画面和一行 HUD。所有规则都在 `lab` / `wire` / `math` 里，**这里不写规则**。
//!
//! # 三种输入的分工（任务书 1）
//!
//! * **鼠标点地图**：点印座 = 试施；点缺口 = 补线；点取样点 = 启停时钟。
//! * **键盘**：拱高 ↑↓、镜像 M、反馈 F、Q 切换 Tab、重试 R、手动一拍 B、
//!   暂扣右井首滴 C、归还 V、补线 G、启停时钟空格。
//! * **原沙盒的画笔 / 法术 / 全局快捷键在练习场里全部屏蔽**（`input.rs` 的门）。

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use super::hud::Action;
use crate::engine::ID_VOID;
use crate::engine::{SharedWorld, World};

use super::lab::{Cause, Cells, Lab, LabParams, MatSet, Side};
use super::scene::{self, LiveGrid};
use super::wire::{HEAD, TAIL};

/// 是否处于练习场模式（`--bridge-lab`）。
///
/// 单独一个资源而不是塞进 `LabRes`：`input.rs` 里的门要在**没建场**的时候
/// 也能判断（建场失败时不能让旧画笔漏进来）。
#[derive(Resource, Default, Clone, Copy)]
pub struct LabMode {
    /// 是否处于练习场模式（`--bridge-lab`）。
    pub on: bool,
    pub editor: bool,
    /// QA / 演示：建场后自动补线并启动时钟（`--bridge-auto`）。
    ///
    /// 它**不改规则**：一样的缺口、一样的四邻时钟、一样的结算函数，只是替玩家
    /// 按了「补线 + 启动」这两下。用来拍验收截图和跑通「真实脉冲 → 自动合龙」。
    pub auto: bool,
    /// 开局拱高（`--bridge-h`，0..3）。默认 0 = 直桥，会撞岩石。
    pub h: i32,
}

/// 当前这一局 + 本关的元素 id。
#[derive(Resource, Default)]
pub struct LabRes {
    pub lab: Option<Lab>,
    pub mats: Option<MatSet>,
    pub draft: Option<i32>,
    pub crossed: bool,
    pub armed: bool,
    pub editing: bool,
    pub studio: Option<super::studio::Studio>,
}

/// 练习世界尺寸（任务书 2：推荐 160×96）。
pub const LAB_W: usize = 160;
pub const LAB_H: usize = 96;

/// 把练习场的地形铺进世界，并放出主角。
///
/// 作为 `Startup` 系统跑；它**取代**了正常沙盒的 `on_start`（练习场不用旧脚本
/// 铺图，因为旧铺图按 3200×640 设计、且主角要等 tick≥150 才出现）。
pub fn setup_lab(world: Res<SharedWorld>, mode: Res<LabMode>, mut res: ResMut<LabRes>) {
    // **必须门控**：这个系统无条件挂在 Startup 上，正常沙盒启动时它也得跑一遍。
    // 少了这一行，普通启动会在 3200×640 的地图上再铺一遍练习场的地形。
    if !mode.on {
        return;
    }
    let mats = {
        let w = world.lock();
        match MatSet::resolve(&w.mats) {
            Ok(m) => m,
            Err(missing) => {
                error!("[织桥] 练习场缺少元素：{missing}，本局不建立");
                return;
            }
        }
    };
    let mut lab = Lab::new(LabParams {
        h: mode.h.clamp(0, 3),
        mirror_installed: mode.auto,
        feedback: mode.auto,
        ..LabParams::default()
    });

    if mode.auto {
        lab.clock.fill_gap();
        lab.clock.start().expect("场景接线失败");
    }
    rebuild(&world, &lab, &mats);
    res.mats = Some(mats);
    res.lab = Some(lab);
    res.studio = Some(super::studio::Studio::new(mats));
    res.editing = mode.editor;
}

/// 线路的唯一状态源是 Clock。重试、拆线、暂停后也要反映到真实材料。
fn sync_ring(g: &mut impl Cells, mats: &MatSet, lab: &Lab) {
    let c = &lab.clock;
    for &(x, y) in c.rules.cells.iter().chain(std::iter::once(&c.gap)) {
        let id = if !c.rules.cells.contains(&(x, y)) {
            ID_VOID
        } else {
            match c.state.get(&(x, y)).copied() {
                Some(HEAD) => mats.spark,
                Some(TAIL) => mats.tail,
                _ => mats.wire,
            }
        };
        if g.get(x, y) != Some(id) {
            g.set(x, y, id);
        }
    }
}

pub fn substep(world: &mut World, res: &mut LabRes) {
    let (Some(m), Some(l)) = (res.mats, res.lab.as_mut()) else {
        return;
    };
    let World {
        grid,
        mats: reg,
        sprites,
        ..
    } = world;
    let mut g = LiveGrid {
        grid,
        defs: reg.defs(),
    };
    let before = l.clock.wire_step;
    if let Some(edge) = l.clock.advance() {
        let rec = l.clock_request(&mut g, &m, &SpriteActors { sprites }, edge);
        info!(
            "[织桥] #{} @{} {} {}",
            rec.seq,
            rec.substep,
            rec.side.tag(),
            rec.result.name()
        );
    }
    if before != l.clock.wire_step {
        sync_ring(&mut g, &m, l);
    }
    let id = sprites.player_id();
    let (width, height) = sprites.def("hero").map(|d| d.size).unwrap_or((4., 9.));
    let Some(hero) = sprites.get_mut(id) else {
        return;
    };
    let (ox, oy) = l.params.origin;
    // 抵岸后长按 D 也留在右岸，只有掉进峡谷才送回出生点。
    let x = (hero.x - ox as f32).clamp(-22., 32.);
    hero.x = ox as f32 + x;
    if hero.y + height > oy as f32 + 4. {
        (hero.x, hero.y) = scene::hero_spawn(&l.params);
        hero.vx = 0.;
        hero.vy = 0.;
        hero.grounded = false;
        res.armed = false;
    } else if l.complete && hero.grounded && !res.crossed {
        if x + width <= l.params.span.0 as f32 {
            res.armed = true;
        }
        if res.armed && x >= (l.params.span.1 + 1) as f32 {
            res.crossed = true;
            info!("[织桥] 角色已过桥");
        }
    }
}

/// 把精灵本体当成「活体占位」。碰撞盒按 `SpriteDef::size`（如主角 4×9 格）。
pub struct SpriteActors<'a> {
    pub sprites: &'a crate::sprite::SpriteWorld,
}

impl super::lab::Actors for SpriteActors<'_> {
    fn blocks(&self, x: i32, y: i32) -> bool {
        let (fx, fy) = (x as f32, y as f32);
        for s in &self.sprites.insts {
            if !s.alive {
                continue;
            }
            let Some(def) = self.sprites.def(&s.def) else {
                continue;
            };
            let (w, h) = def.size;
            if fx + 1. > s.x && fx < s.x + w && fy + 1. > s.y && fy < s.y + h {
                return true;
            }
        }
        false
    }
}

/// 重铺练习场（重试用）。**清空 + 重建**，不碰主世界。
fn rebuild(world: &SharedWorld, lab: &Lab, mats: &MatSet) {
    let mut w = world.lock();
    let World {
        grid,
        mats: reg,
        sprites,
        ..
    } = &mut *w;
    grid.clear();
    {
        let mut g = LiveGrid {
            grid,
            defs: reg.defs(),
        };
        scene::build(&mut g, mats, &lab.params);
        sync_ring(&mut g, mats, lab);
    }
    // 重试时把主角放回出生点（不新增一只）。
    let (hx, hy) = scene::hero_spawn(&lab.params);
    let hero = sprites.ids_of("hero");
    if hero.is_empty() {
        sprites.spawn("hero", hx, hy);
    } else if let Some(s) = sprites.get_mut(hero[0]) {
        s.x = hx;
        s.y = hy;
        s.vx = 0.0;
        s.vy = 0.0;
        s.grounded = false;
        s.alive = true;
        s.hp = s.max_hp;
    }
}

fn map_action(l: &Lab, cell: (i32, i32)) -> Option<Action> {
    if cell == l.clock.gap {
        return Some(Action::Wire);
    }
    if cell == l.clock.probe {
        return Some(Action::Run);
    }
    let p = l.local(cell);
    for side in Side::ALL {
        let (x, y) = scene::seat_local(side);
        if ((p.x - x).abs() <= 1 && (p.y - y).abs() <= 1)
            || (l.k[side.index()] < super::lab::SAMPLES && cell == l.source(side))
        {
            return Some(Action::Cast(side));
        }
    }
    None
}

pub fn lab_input(
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform), With<crate::render::WorldCamera>>,
    ui: Query<(&Interaction, &Action), Changed<Interaction>>,
    world: Res<SharedWorld>,
    mut res: ResMut<LabRes>,
) {
    if res.editing || keys.just_pressed(KeyCode::F2) {
        return;
    }
    let Some(l) = res.lab.as_ref() else { return };
    let pressed = ui
        .iter()
        .find_map(|(i, a)| (*i == Interaction::Pressed).then_some(*a));
    let clicked = || {
        if !buttons.just_pressed(MouseButton::Left) {
            return None;
        }
        let (cam, tf) = cameras.single().ok()?;
        let p = cam
            .viewport_to_world_2d(tf, windows.single().ok()?.cursor_position()?)
            .ok()?;
        let cell = (p.x.floor() as i32, (-p.y).floor() as i32);
        // 点在地图上但没命中任何动作时也要留下证据：否则「点击没反应」和
        // 「点击打偏一格」在日志里长得一模一样。
        info!(
            "[织桥] 点在地图格 {:?}（世界 {:.2},{:.2}，局部 {:?}）→ {:?}",
            cell,
            p.x,
            p.y,
            l.local(cell),
            map_action(l, cell)
        );
        map_action(l, cell)
    };
    let Some(a) = pressed.or_else(clicked).or_else(|| Action::key(&keys)) else {
        return;
    };
    apply(&mut res, &world, a);
}

fn apply(res: &mut LabRes, world: &SharedWorld, a: Action) {
    let (Some(l), Some(m)) = (res.lab.as_mut(), res.mats) else {
        return;
    };
    match a {
        Action::Height(delta) => {
            let h = (res.draft.unwrap_or(l.h) + delta).clamp(0, 3);
            if l.ice == 0 {
                l.h = h;
            } else {
                res.draft = (h != l.h).then_some(h);
                if res.draft.is_some() {
                    l.clock.pause();
                }
            }
            return;
        }
        Action::Cancel => {
            res.draft = None;
            return;
        }
        Action::Retry => {
            if let Some(h) = res.draft.take() {
                l.h = h
            }
            l.retry();
            res.armed = false;
            res.crossed = false;
            rebuild(world, l, &m);
            return;
        }
        _ if res.draft.is_some() || l.complete => return,
        Action::Mirror => l.mirror_installed = !l.mirror_installed,
        Action::Feedback => l.feedback = !l.feedback,
        Action::Select => l.q = !l.q,
        Action::Wire => {
            if l.clock.filled {
                l.stop_clock(l.clock.gap)
            } else {
                l.clock.fill_gap();
            }
        }
        Action::Run => {
            if l.clock.running {
                l.clock.pause()
            } else {
                let _ = l.clock.resume_or_start();
            }
        }
        _ => {}
    }
    let mut w = world.lock();
    let World {
        grid,
        mats: reg,
        sprites,
        ..
    } = &mut *w;
    let mut g = LiveGrid {
        grid,
        defs: reg.defs(),
    };
    let cell = l.world(l.right_well_local(0));
    match a {
        Action::Take => {
            l.withdraw(&mut g, &m, cell);
        }
        Action::Return => {
            l.restore(&mut g, &m, cell);
        }
        Action::Cast(_) | Action::Step if !l.clock.running => {
            let (side, cause) = match a {
                Action::Cast(side) => (side, Cause::Manual),
                _ => (if l.q { Side::Right } else { Side::Left }, Cause::Debug),
            };
            l.request(&mut g, &m, &SpriteActors { sprites }, side, cause, None);
        }
        _ => {}
    }
    sync_ring(&mut g, &m, l);
    // 每个动作都留一行日志。
    //
    // 这是「鼠标点击到底有没有落到该动作」的**唯一外部证据**：窗口回放、
    // 键盘注入都只能证明这条代码路径被走过，证明不了「点在那个像素上」。
    // `scripts/lab_click_check.ps1` 就断言这几行。
    info!(
        "[织桥] 动作 {:?} → h={} 冰={} 水={}+{}={} 冷={} 时钟={} 接线={} 镜像={} 反馈={}",
        a,
        l.h,
        l.ice,
        l.water[0],
        l.water[1],
        l.water[0] + l.water[1],
        l.cold,
        if l.clock.running { "跑" } else { "停" },
        if l.clock.filled { "通" } else { "断" },
        if l.mirror_installed { "装" } else { "空" },
        if l.feedback { "接" } else { "拔" },
    );
}

#[cfg(test)]
mod tests {
    use super::super::lab::MemGrid;
    use super::*;
    #[test]
    fn map_inputs_use_world_coordinates() {
        let l = Lab::new(LabParams::default());
        for side in Side::ALL {
            assert_eq!(map_action(&l, l.source(side)), Some(Action::Cast(side)));
            let (x, y) = scene::seat_local(side);
            assert_eq!(
                map_action(&l, (l.params.origin.0 + x, l.params.origin.1 + y)),
                Some(Action::Cast(side))
            );
        }
        assert_eq!(map_action(&l, l.clock.gap), Some(Action::Wire));
        assert_eq!(map_action(&l, l.clock.probe), Some(Action::Run));
        assert_eq!(map_action(&l, (0, 0)), None);
    }

    #[test]
    fn ring_materials_follow_clock_and_retry() {
        let mut g = MemGrid::new(LAB_W as i32, LAB_H as i32);
        let m = MatSet {
            stone: 1,
            water: 2,
            ice: 3,
            wire: 4,
            spark: 5,
            tail: 6,
        };
        let mut l = Lab::new(LabParams::default());
        let gap = l.clock.gap;
        l.clock.fill_gap();
        l.clock.start().unwrap();
        for _ in 0..30 {
            l.clock.advance();
        }
        sync_ring(&mut g, &m, &l);
        let probe = l.clock.probe;
        assert_eq!(g.get(probe.0, probe.1), Some(m.spark));
        l.retry();
        scene::build(&mut g, &m, &l.params);
        sync_ring(&mut g, &m, &l);
        assert_eq!(g.get(gap.0, gap.1), Some(m.wire));
        assert_eq!(g.get(probe.0, probe.1), Some(m.wire));
        l.stop_clock(gap);
        sync_ring(&mut g, &m, &l);
        assert_eq!(g.get(gap.0, gap.1), Some(ID_VOID));
    }
}
