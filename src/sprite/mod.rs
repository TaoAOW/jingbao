//! 精灵层：ASCII 图集 + 实例 + 物理 + 帧动画 + 绘制。
//!
//! # 它和粒子层（`src/vfx/`）的分工
//!
//! * 粒子：**纯视觉**，不占格子、不碰撞、不管逻辑，由元素标签触发；
//! * 精灵：**有状态的物体**，有位置 / 速度 / 重力 / 落地判定 / 动画片段，
//!   行为由 Python 脚本驱动（`@sprite_behavior`），也可以开内置的随机游走。
//!
//! 精灵**不推动材质、不挤开水**——它只是「站在格子上」的东西。
//! 这一版故意做得很薄：没有法术、没有玩家、没有伤害判定，只保留「图集 + 行为」。
//!
//! # 热重载
//!
//! 图集在 **Rust 侧**每次 `bootstrap` 重新读 txt（见 `atlas.rs` 的说明），
//! 类型与行为由 Python 在加载期重新声明。重载时实例**按类型名保留**：
//! 名字还在就继续活着（位置 / 速度都不丢），名字删了才消失。

pub mod atlas;

use bevy::prelude::Resource;

use crate::engine::{Grid, MaterialDef, MatterState, ID_VOID};
use crate::render::Viewport;

pub use atlas::Atlas;

/// 精灵实例上限。溢出直接不生成，好过让脚本把内存吃光。
pub const MAX_SPRITES: usize = 1024;

/// 内置行为。脚本行为用 `@sprite_behavior` 挂，不在这里。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ai {
    /// 不动：行为全交给脚本。
    None,
    /// 随机走 + 偶尔跳。没有脚本也能「像个活物」。
    Wander,
}

impl Ai {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "wander" | "roam" | "walk" => Ai::Wander,
            _ => Ai::None,
        }
    }
}

/// 阵营。只影响「谁能打谁」：同阵营不互相伤害。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Team {
    Player,
    Enemy,
    /// 装饰性的东西（不参与战斗）。
    Neutral,
}

impl Team {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "player" | "hero" => Team::Player,
            "enemy" | "mob" => Team::Enemy,
            _ => Team::Neutral,
        }
    }
}

/// 一种精灵的声明（Python 的 `sprite(...)`）。
#[derive(Clone, Debug)]
pub struct SpriteDef {
    pub name: String,
    pub atlas: String,
    /// 0 = 用图集 meta 里的 fps。
    pub fps: f32,
    pub gravity: f32,
    pub walk: f32,
    pub jump: f32,
    /// 碰撞盒（格）。0 = 用图集帧尺寸。
    pub size: (f32, f32),
    /// 能直接迈过去的台阶高度 = 自身身高 × 这个比例（0..1，0 = 一格都不迈）。
    ///
    /// 用**比例**而不是格数，是为了让「不同的生物有不同的腿长」这件事自动成立：
    /// 同样的 0.5，11 格高的主角能迈 5 格，7 格高的史莱姆只能迈 3 格。
    pub step: f32,
    pub ai: Ai,
    /// 最大生命值（0 = 打不死，纯装饰）。
    pub hp: f32,
    /// 碰到敌对精灵时造成的接触伤害（每 0.8 秒一次）。
    pub damage: f32,
    pub team: Team,
}

/// 一个精灵实例。
#[derive(Clone, Debug)]
pub struct Sprite {
    pub id: u32,
    /// **按名字**引用类型，不是按 id —— 热重载后 id 会全变，名字不变。
    pub def: String,
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub grounded: bool,
    pub facing: i8,
    /// 当前片段里的第几帧（不是图集全局帧号）。
    pub frame: usize,
    pub ft: f32,
    pub think: f32,
    pub dir: i8,
    pub alive: bool,
    /// 泡在液体里（水/油等）：浮力 + 阻力，由材质标签 `wet` 决定。
    pub wet: bool,
    /// 接触岩浆/火焰/酸的累计时间（秒）。够了就死。
    pub hazard: f32,
    /// 当前 / 最大生命值。`hp <= 0` 就死。
    pub hp: f32,
    pub max_hp: f32,
    pub team: Team,
    /// 接触伤害的冷却（秒），避免贴着敌人时每 tick 掉血。
    pub hurt_cd: f32,
    /// 受击闪白 0..1（命中瞬间置 1，衰减到 0）。
    pub flash: f32,
}

/// 一颗弹丸。
///
/// 用独立结构而不是精灵：弹丸没有动画、没有行为脚本、寿命只有一两秒，
/// 塞进精灵表会让「谁在跑 AI」和「谁只是飞过去」混在一起。
#[derive(Clone, Debug)]
pub struct Bolt {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub life: f32,
    pub damage: f32,
    pub team: Team,
    /// 命中地形时留下的材质 id（0 = 不留），脚本施法时解析好。
    pub paint: u16,
    pub color: [u8; 3],
}

/// 伤害类型。**颜色由它决定**：飘字、火花、闪白都统一取这里。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamageKind {
    /// 火花弹（玩家法术）。
    Bolt,
    /// 敌人贴身咬。
    Contact,
    /// 火 / 岩浆。
    Fire,
    /// 酸。
    Acid,
    /// 摔落 / 环境挤压。
    Fall,
}

impl DamageKind {
    /// 飘字 / 火花的颜色。
    pub fn color(self) -> [u8; 3] {
        match self {
            DamageKind::Bolt => [255, 214, 92],    // 暖黄
            DamageKind::Contact => [255, 92, 92],  // 红
            DamageKind::Fire => [255, 138, 43],    // 橙
            DamageKind::Acid => [126, 224, 74],    // 绿
            DamageKind::Fall => [198, 166, 255],   // 淡紫
        }
    }
}

/// 本 tick 发生的伤害（HUD / 音效 / 脚本都可以读）。
#[derive(Clone, Copy, Debug)]
pub struct DamageEvent {
    pub id: u32,
    pub hp: f32,
    pub dead: bool,
    pub by_bolt: bool,
    pub kind: DamageKind,
    /// 这一下掉了多少血。
    pub amount: f32,
    /// 世界坐标（飘字/火花从这里冒出来）。
    pub x: f32,
    pub y: f32,
}

/// 一个正在往上飘的伤害数字。
#[derive(Clone, Debug)]
pub struct Floater {
    pub x: f32,
    pub y: f32,
    pub value: u32,
    pub kind: DamageKind,
    /// 已经飘了多久（秒）。
    pub age: f32,
    pub life: f32,
}

/// 精灵系统的全部状态。
#[derive(Resource)]
pub struct SpriteWorld {
    pub atlases: Vec<Atlas>,
    pub defs: Vec<SpriteDef>,
    pub insts: Vec<Sprite>,
    next_id: u32,
    rng: u32,
    /// 资产版本：重载一次 +1。
    pub version: u32,
    /// 本 tick 里「烧死时该点着的格子」。由 `main` 在锁内统一写进网格。
    ///
    /// **为什么要把写格子推出去**：`step` 只拿 `&Grid`（只读），
    /// 烧死精灵要顺带点几格火，那是写操作；攒成事件交给调用方，
    /// 比在 step 里改成 `&mut Grid` 干净，也不会和「精灵只知道自己的状态」这条边界打架。
    pub ignite: Vec<(i32, i32)>,
    /// 飞行中的弹丸。
    pub bolts: Vec<Bolt>,
    /// 玩家实例 id（0 = 没有玩家）。
    player: u32,
    /// 玩家的类型名（死亡重生用；热重载后仍然有效）。
    player_def: String,
    /// 玩家的出生点（死亡后回到这里）。
    spawn_point: (f32, f32),
    /// 玩家死亡后的重生倒计时（秒）。
    pub respawn_t: f32,
    /// 玩家移动输入：-1 左 / 0 停 / 1 右。
    pub input_x: f32,
    /// 本帧是否按了跳。
    pub input_jump: bool,
    /// 施法冷却（秒）。
    pub cast_cd: f32,
    /// 本 tick 的伤害事件（HUD / 音效 / 脚本可读）。
    pub events: Vec<DamageEvent>,
    /// 本 tick 要写进网格的格子（弹丸命中留下的火等）：`(x, y, 材质 id)`。
    pub paint: Vec<(i32, i32, u16)>,
    /// 工坊在**运行时**注册的资产（生成的图集/类型）。
    ///
    /// 单独存一份的理由：热重载会用磁盘上的 `scripts/sprites/` 整体替换
    /// `atlases/defs`，如果不留底，玩家在工坊里造出来的东西按一次 F5 就全没了。
    runtime_atlases: Vec<Atlas>,
    runtime_defs: Vec<SpriteDef>,
    /// 正在飘的伤害数字。
    pub floaters: Vec<Floater>,
    /// 屏幕抖动强度（格子数），命中时置值、按帧衰减。
    pub shake: f32,
    /// 命中顿帧（秒）：>0 时把 dt 压小，制造「一击停半拍」的打击感。
    pub hitstop: f32,
    /// 命中火花队列：`(x, y, 颜色, 强度)`，由 `vfx::update_vfx` 消费。
    ///
    /// 为什么不直接在 `step` 里生成粒子：精灵层不该依赖渲染层的 Vfx，
    /// 而且 `step` 在锁里跑，粒子用队列交给外面更干净。
    pub hit_fx: Vec<(f32, f32, [u8; 3], f32)>,
}

impl Default for SpriteWorld {
    fn default() -> Self {
        Self::new()
    }
}

impl SpriteWorld {
    pub fn new() -> Self {
        Self {
            atlases: Vec::new(),
            defs: Vec::new(),
            insts: Vec::new(),
            next_id: 1,
            rng: 0x51E5_1E51,
            version: 0,
            ignite: Vec::new(),
            bolts: Vec::new(),
            player: 0,
            player_def: String::new(),
            spawn_point: (0.0, 0.0),
            respawn_t: 0.0,
            input_x: 0.0,
            input_jump: false,
            cast_cd: 0.0,
            events: Vec::new(),
            paint: Vec::new(),
            runtime_atlases: Vec::new(),
            runtime_defs: Vec::new(),
            floaters: Vec::new(),
            shake: 0.0,
            hitstop: 0.0,
            hit_fx: Vec::new(),
        }
    }

    // ------------------------------------------------------------------
    // 资产
    // ------------------------------------------------------------------

    /// 启动时装资产。
    pub fn set_assets(&mut self, atlases: Vec<Atlas>, defs: Vec<SpriteDef>) {
        self.atlases = atlases;
        self.defs = defs;
        self.version = self.version.wrapping_add(1);
    }

    /// 热重载：换资产，**按类型名保留实例**。
    ///
    /// 这是「F5 之后精灵还在、只是换了造型 / 行为」的关键：
    /// 实例只记类型名，所以除了「类型被删掉」以外的改动都不会丢东西。
    pub fn reload(&mut self, atlases: Vec<Atlas>, defs: Vec<SpriteDef>) {
        self.atlases = atlases;
        self.defs = defs;
        // 工坊在运行时造的东西要活过重载；同名时以磁盘上的文件为准。
        for a in &self.runtime_atlases {
            if !self.atlases.iter().any(|x| x.name == a.name) {
                self.atlases.push(a.clone());
            }
        }
        for d in &self.runtime_defs {
            if !self.defs.iter().any(|x| x.name == d.name) {
                self.defs.push(d.clone());
            }
        }
        self.insts.retain(|s| self.defs.iter().any(|d| d.name == s.def));
        for s in &mut self.insts {
            s.frame = 0;
            s.ft = 0.0;
        }
        self.version = self.version.wrapping_add(1);
    }

    /// 运行时加一张图集（工坊生成）。同名替换。
    pub fn add_runtime_atlas(&mut self, atlas: Atlas) {
        self.atlases.retain(|a| a.name != atlas.name);
        self.runtime_atlases.retain(|a| a.name != atlas.name);
        self.atlases.push(atlas.clone());
        self.runtime_atlases.push(atlas);
        self.version = self.version.wrapping_add(1);
    }

    /// 运行时加一种精灵（工坊生成）。同名替换。
    pub fn add_runtime_def(&mut self, def: SpriteDef) {
        self.defs.retain(|d| d.name != def.name);
        self.runtime_defs.retain(|d| d.name != def.name);
        self.defs.push(def.clone());
        self.runtime_defs.push(def);
        self.version = self.version.wrapping_add(1);
    }

    pub fn atlas(&self, name: &str) -> Option<&Atlas> {
        self.atlases.iter().find(|a| a.name == name)
    }

    pub fn def(&self, name: &str) -> Option<&SpriteDef> {
        self.defs.iter().find(|d| d.name == name)
    }

    /// 类型 → 图集。名字对不上就退回第一张。
    fn atlas_for(&self, def: &SpriteDef) -> Option<&Atlas> {
        self.atlas(&def.atlas).or_else(|| self.atlases.first())
    }

    // ------------------------------------------------------------------
    // 实例
    // ------------------------------------------------------------------

    pub fn spawn(&mut self, name: &str, x: f32, y: f32) -> Option<u32> {
        if self.alive_count() >= MAX_SPRITES {
            return None;
        }
        self.def(name)?;
        let (hp, team) = {
            let d = self.def(name)?;
            (d.hp.max(0.0), d.team)
        };
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let think = self.unit();
        self.insts.push(Sprite {
            id,
            def: name.to_string(),
            x,
            y,
            vx: 0.0,
            vy: 0.0,
            grounded: false,
            facing: 1,
            frame: 0,
            ft: 0.0,
            think,
            dir: 0,
            alive: true,
            wet: false,
            hazard: 0.0,
            hp,
            max_hp: hp,
            team,
            hurt_cd: 0.0,
            flash: 0.0,
        });
        // 第一个 player 阵营的精灵自动成为「玩家」（死亡重生也靠它）。
        if team == Team::Player && self.player == 0 {
            self.player = id;
            self.spawn_point = (x, y);
            self.player_def = name.to_string();
            // 出生保护：重生的 1.5 秒内不吃接触伤害。
            // 没有它，出生点旁边只要有一只怪，玩家会一落地就被连咬，
            // 表现成「刚复活又死了」的死循环。
            if let Some(s) = self.insts.last_mut() {
                s.hurt_cd = 1.5;
            }
        }
        Some(id)
    }

    fn unit(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng >> 8) as f32 / 16_777_216.0
    }

    pub fn despawn(&mut self, id: u32) -> bool {
        let mut ok = false;
        for s in &mut self.insts {
            if s.id == id && s.alive {
                s.alive = false;
                ok = true;
            }
        }
        ok
    }

    pub fn get(&self, id: u32) -> Option<&Sprite> {
        self.insts.iter().find(|s| s.id == id && s.alive)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Sprite> {
        self.insts.iter_mut().find(|s| s.id == id && s.alive)
    }

    pub fn ids_of(&self, name: &str) -> Vec<u32> {
        self.insts
            .iter()
            .filter(|s| s.alive && s.def == name)
            .map(|s| s.id)
            .collect()
    }

    pub fn alive_count(&self) -> usize {
        self.insts.iter().filter(|s| s.alive).count()
    }

    // ------------------------------------------------------------------
    // 物理 + 动画
    // ------------------------------------------------------------------

    /// 每种类型在 `step` 里要用的东西，预先摊平成一张表。
    ///
    /// **为什么不在循环里直接查 `self.defs`**：循环持有 `&mut self.insts`，
    /// 再回头 `self.def()` 会撞借用；而且每帧几百次线性查找也不划算。
    fn build_cache(&self) -> Vec<Cache> {
        let mut out = Vec::with_capacity(self.defs.len());
        for d in &self.defs {
            let a = self.atlas_for(d);
            let (aw, ah, idle, air, afps) = match a {
                Some(a) => (
                    a.w,
                    a.h,
                    a.clip_frames("idle"),
                    a.clip_frames("air"),
                    a.fps,
                ),
                None => (1, 1, vec![0], vec![0], 8.0),
            };
            let size = if d.size.0 > 0.0 && d.size.1 > 0.0 {
                d.size
            } else {
                (aw as f32, ah as f32)
            };
            out.push(Cache {
                name: d.name.clone(),
                size,
                gravity: d.gravity,
                walk: d.walk,
                jump: d.jump,
                step: d.step.clamp(0.0, 1.0),
                ai: d.ai,
                damage: d.damage,
                team: d.team,
                fps: if d.fps > 0.0 { d.fps } else { afps },
                aw,
                ah,
                idle,
                air,
            });
        }
        out
    }

    /// 推进一帧。`dt` 是固定步长（秒）。
    pub fn step(&mut self, grid: &Grid, mats: &[MaterialDef], dt: f32) {
        self.ignite.clear();
        self.paint.clear();
        self.events.clear();
        self.cast_cd = (self.cast_cd - dt).max(0.0);

        // 命中顿帧：把这一步的时间压到 15%，世界像被「按了一下」。
        // 只在极短时间内生效，不影响正常的模拟速度。
        let mut dt = dt;
        if self.hitstop > 0.0 {
            self.hitstop = (self.hitstop - dt).max(0.0);
            dt *= 0.15;
        }
        // 抖动衰减（每秒掉 6 倍），飘字推进。
        self.shake *= 1.0 - (6.0 * dt).min(1.0);
        if self.shake < 0.02 {
            self.shake = 0.0;
        }
        for f in &mut self.floaters {
            f.age += dt;
        }
        self.floaters.retain(|f| f.age < f.life);

        // 玩家死后 1.5 秒在出生点复活：不让「死了就卡住」成为可玩性的终点。
        if self.player == 0 && self.respawn_t > 0.0 {
            self.respawn_t -= dt;
            if self.respawn_t <= 0.0 {
                self.respawn_t = 0.0;
                let def = self.player_def.clone();
                if !def.is_empty() {
                    let (sx, sy) = self.spawn_point;
                    self.spawn(&def, sx, sy);
                }
            }
        }

        if self.insts.is_empty() {
            return;
        }
        let cache = self.build_cache();
        let (gw, gh) = (grid.w as f32, grid.h as f32);
        let mut rng = self.rng;

        for inst in &mut self.insts {
            if !inst.alive {
                continue;
            }
            let Some(c) = cache.iter().find(|c| c.name == inst.def) else {
                continue;
            };
            let (bw, bh) = c.size;
            inst.hurt_cd = (inst.hurt_cd - dt).max(0.0);
            inst.flash = (inst.flash - 6.0 * dt).max(0.0);

            // ---- 材质对精灵的影响（单向：材质改变精灵，精灵不推材质） ----
            //
            // 取精灵**中心**那一格来判断。为什么不是脚下：脚下多半是石头，
            // 永远判成「没泡在水里」；中心格才能反映「身体在哪层介质里」。
            let cx = (inst.x + bw * 0.5).floor() as i32;
            let cy = (inst.y + bh * 0.5).floor() as i32;
            let fx = material_fx(grid, mats, cx, cy);
            inst.wet = fx.wet;
            if fx.burn || fx.acid {
                inst.hazard += dt * if fx.acid { 1.6 } else { 1.0 };
            } else {
                inst.hazard = (inst.hazard - dt * 2.0).max(0.0);
            }
            if inst.hazard > 0.8 {
                inst.alive = false;
                let kind = if fx.acid {
                    DamageKind::Acid
                } else {
                    DamageKind::Fire
                };
                let cx = inst.x + bw * 0.5;
                let cy = inst.y + bh * 0.5;
                self.events.push(DamageEvent {
                    id: inst.id,
                    hp: 0.0,
                    dead: true,
                    by_bolt: false,
                    kind,
                    amount: inst.hp.max(1.0),
                    x: cx,
                    y: cy,
                });
                if self.floaters.len() >= 48 {
                    self.floaters.remove(0);
                }
                self.floaters.push(Floater {
                    x: cx,
                    y: inst.y - 2.0,
                    value: inst.hp.max(1.0).round() as u32,
                    kind,
                    age: 0.0,
                    life: 0.85,
                });
                self.shake = self.shake.max(2.5);
                self.hitstop = self.hitstop.max(0.04);
                self.hit_fx.push((cx, cy, kind.color(), 1.3));
                // 烧死时在周围点几格火：既是视觉反馈，也把「精灵被材料吃掉」
                // 这件事还给世界本身（不多不少，9 格）。
                if fx.burn {
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            self.ignite.push((cx as i32 + dx, cy as i32 + dy));
                        }
                    }
                }
                continue;
            }

            // ---- 内置游走 ----
            if c.ai == Ai::Wander {
                inst.think -= dt;
                if inst.think <= 0.0 {
                    inst.think = 0.6 + rand01(&mut rng) * 1.6;
                    let r = rand01(&mut rng);
                    inst.dir = if r < 0.33 {
                        -1
                    } else if r < 0.66 {
                        1
                    } else {
                        0
                    };
                    if inst.grounded && rand01(&mut rng) < 0.35 {
                        inst.vy = -c.jump.abs().max(1.0);
                        inst.grounded = false;
                    }
                }
                inst.vx = inst.dir as f32 * c.walk;
            }

            // ---- 重力 + 分轴移动 ----
            inst.vy += c.gravity * dt;
            if inst.vy > 900.0 {
                inst.vy = 900.0;
            }
            if fx.wet {
                // 浮力比重力略大：泡进去会自己浮上来；阻力压住摆动，看起来像在游。
                inst.vy -= c.gravity * 1.7 * dt;
                inst.vy *= 1.0 - 3.0 * dt;
                inst.vx *= 1.0 - 2.0 * dt;
                if inst.vy < -120.0 {
                    inst.vy = -120.0;
                }
            } else if fx.powder {
                // 陷进沙/雪里：横移被拖慢（但它不推开粉末，那是另一件事）。
                inst.vx *= 1.0 - 4.0 * dt;
            }

            let nx = inst.x + inst.vx * dt;
            if box_hits(grid, mats, nx, inst.y, bw, bh) {
                // 迈台阶：地表是一格一格的坡，如果只会「撞了就停」，
                // 站在任何一个矮台阶前都会像「按键坏了」。
                //
                // 能迈多高 = 自身身高 × 比例（`SpriteDef::step`）——
                // 大个子自动能迈更高的台阶，小个子被同样的台阶挡住，
                // 不用给每种生物写一个数字。
                // 从 1 格往上试：先试最小的抬升，找到第一个放得下的高度就过去。
                if inst.grounded && inst.vx.abs() > 0.1 {
                    let max_step = (bh * c.step).floor() as i32;
                    let mut climbed = false;
                    for lift in 1..=max_step {
                        if !box_hits(grid, mats, nx, inst.y - lift as f32, bw, bh) {
                            inst.x = nx;
                            inst.y -= lift as f32;
                            climbed = true;
                            break;
                        }
                    }
                    if !climbed {
                        inst.vx = 0.0;
                    }
                } else {
                    inst.vx = 0.0;
                }
            } else {
                inst.x = nx;
            }

            let ny = inst.y + inst.vy * dt;
            if box_hits(grid, mats, inst.x, ny, bw, bh) {
                if inst.vy > 0.0 {
                    inst.grounded = true;
                }
                inst.vy = 0.0;
            } else {
                inst.y = ny;
                inst.grounded = box_hits(grid, mats, inst.x, inst.y + 0.25, bw, bh);
            }
            inst.x = inst.x.clamp(0.0, (gw - bw).max(0.0));
            inst.y = inst.y.clamp(0.0, (gh - bh).max(0.0));
            if inst.vx.abs() > 0.1 {
                inst.facing = if inst.vx > 0.0 { 1 } else { -1 };
            }

            // ---- 帧动画 ----
            let frames = if inst.grounded { &c.idle } else { &c.air };
            let n = frames.len().max(1);
            inst.ft += dt;
            let step_t = 1.0 / c.fps.max(0.5);
            while inst.ft >= step_t {
                inst.ft -= step_t;
                inst.frame = (inst.frame + 1) % n;
            }
            let _ = (c.aw, c.ah);
        }
        // ---- 接触伤害：敌人贴着玩家 ----
        let pbox = self.player_hitbox(&cache);
        if let Some((pid, px, py, pw, ph)) = pbox {
            let mut dmg = 0.0;
            for inst in &mut self.insts {
                if !inst.alive || inst.team != Team::Enemy || inst.hurt_cd > 0.0 {
                    continue;
                }
                let Some(c) = cache.iter().find(|c| c.name == inst.def) else {
                    continue;
                };
                if c.damage <= 0.0 {
                    continue;
                }
                if overlap(inst.x, inst.y, c.size.0, c.size.1, px, py, pw, ph) {
                    dmg += c.damage;
                    inst.hurt_cd = 0.8;
                }
            }
            if dmg > 0.0 {
                let mut hit: Option<(f32, f32, bool)> = None;
                if let Some(p) = self.insts.iter_mut().find(|s| s.id == pid) {
                    if p.hurt_cd <= 0.0 {
                        p.hp -= dmg;
                        p.hurt_cd = 0.35;
                        p.flash = 1.0;
                        // 被顶开：往「远离敌人」的方向弹一点，贴身不再纹丝不动。
                        let push = if p.x < px { -46.0 } else { 46.0 };
                        p.vx += push;
                        if p.hp <= 0.0 {
                            p.alive = false;
                        }
                        hit = Some((p.x, p.y, p.hp <= 0.0));
                    }
                }
                if let Some((hx, hy, dead)) = hit {
                    let hp = self
                        .insts
                        .iter()
                        .find(|s| s.id == pid)
                        .map(|s| s.hp)
                        .unwrap_or(0.0);
                    self.events.push(DamageEvent {
                        id: pid,
                        hp,
                        dead,
                        by_bolt: false,
                        kind: DamageKind::Contact,
                        amount: dmg,
                        x: hx + 1.0,
                        y: hy,
                    });
                    self.push_number(hx + 1.0, hy - 2.0, dmg, DamageKind::Contact);
                    self.shake = self.shake.max(2.2);
                    self.hitstop = self.hitstop.max(0.05);
                    self.hit_fx
                        .push((hx + 1.0, hy + 2.0, DamageKind::Contact.color(), 1.0));
                }
            }
        }

        // ---- 弹丸 ----
        let mut live = Vec::with_capacity(self.bolts.len());
        for mut b in std::mem::take(&mut self.bolts) {
            b.life -= dt;
            if b.life <= 0.0 {
                continue;
            }
            // **子步进**：弹丸 200+ 格/秒，一步能跨 3~4 格；直接检查会「穿过」
            // 只有 1 格大的敌人（自检里就是这么挂的：fired=true 但敌人不掉血）。
            // 按 0.5 格一步切碎，命中判定就不会漏。
            let travel = (b.vx.abs().max(b.vy.abs()) * dt).max(0.001);
            let n = (travel / 0.5).ceil().max(1.0) as i32;
            let sdt = dt / n as f32;
            let mut keep = true;
            for _ in 0..n {
                b.x += b.vx * sdt;
                b.y += b.vy * sdt;
                if b.x < 0.0 || b.y < 0.0 || b.x >= gw || b.y >= gh {
                    keep = false;
                    break;
                }
                let gx = b.x.floor() as i32;
                let gy = b.y.floor() as i32;
                if solid_at(grid, mats, gx, gy) {
                    if b.paint != 0 {
                        self.paint.push((gx, gy, b.paint));
                    }
                    keep = false;
                    break;
                }
                let mut hit: Option<(u32, f32, bool, f32, f32)> = None;
                for s in &mut self.insts {
                    if !s.alive || s.team == b.team || s.team == Team::Neutral {
                        continue;
                    }
                    let Some(c) = cache.iter().find(|c| c.name == s.def) else {
                        continue;
                    };
                    if overlap(b.x, b.y, 0.5, 0.5, s.x, s.y, c.size.0, c.size.1) {
                        s.hp -= b.damage;
                        s.hurt_cd = 0.25;
                        s.flash = 1.0;
                        // 后坐：顺着弹丸方向把目标推一下，命中才有「劲」。
                        s.vx += if b.vx.abs() > b.vy.abs() {
                            b.vx.signum() * 38.0
                        } else {
                            b.vy.signum() * 8.0
                        };
                        if s.hp <= 0.0 {
                            s.alive = false;
                        }
                        hit = Some((s.id, s.hp, s.hp <= 0.0, s.x, s.y));
                        break;
                    }
                }
                if let Some((id, hp, dead, hx, hy)) = hit {
                    self.events.push(DamageEvent {
                        id,
                        hp,
                        dead,
                        by_bolt: true,
                        kind: DamageKind::Bolt,
                        amount: b.damage,
                        x: hx + 1.0,
                        y: hy,
                    });
                    self.push_number(hx + 1.0, hy - 2.0, b.damage, DamageKind::Bolt);
                    self.shake = self.shake.max(1.4);
                    self.hitstop = self.hitstop.max(0.035);
                    self.hit_fx.push((
                        b.x,
                        b.y,
                        DamageKind::Bolt.color(),
                        if dead { 1.3 } else { 0.8 },
                    ));
                    keep = false;
                    break;
                }
            }
            if !keep {
                continue;
            }
            live.push(b);
        }
        self.bolts = live;

        self.note_player_dead();
        self.rng = rng;
    }

    // ------------------------------------------------------------------
    // 玩家与战斗 API（给 main / Python 用）
    // ------------------------------------------------------------------

    /// 冒一个伤害数字。数量上限 48，超出就丢掉最老的（飘字只是反馈，不该挤爆内存）。
    fn push_number(&mut self, x: f32, y: f32, amount: f32, kind: DamageKind) {
        let value = amount.max(1.0).round() as u32;
        if self.floaters.len() >= 48 {
            self.floaters.remove(0);
        }
        self.floaters.push(Floater {
            x,
            y,
            value,
            kind,
            age: 0.0,
            life: 0.85,
        });
    }

    /// 范围伤害（法术用）：只打敌人。
    ///
    /// 为什么只打敌人：火球/天雷是玩家放的，落在脚下也把自己炸死会很难受。
    /// 以后要做「自伤」再改成按阵营参数化。
    pub fn damage_area(&mut self, x: f32, y: f32, r: f32, dmg: f32, kind: DamageKind) {
        let mut hit: Vec<(f32, f32)> = Vec::new();
        for s in &mut self.insts {
            if !s.alive || s.team != Team::Enemy {
                continue;
            }
            let cx = s.x + 2.0;
            let cy = s.y + 4.0;
            if ((cx - x).powi(2) + (cy - y).powi(2)).sqrt() <= r {
                s.hp -= dmg;
                s.flash = 1.0;
                s.hurt_cd = 0.3;
                if s.hp <= 0.0 {
                    s.alive = false;
                }
                hit.push((cx, cy));
            }
        }
        let n = hit.len();
        for (cx, cy) in hit {
            self.push_number(cx, cy - 4.0, dmg, kind);
            self.hit_fx.push((cx, cy, kind.color(), 1.4));
        }
        if n > 0 {
            self.shake = self.shake.max(3.0);
        }
    }

    /// 玩家的碰撞盒（id, x, y, w, h）。
    fn player_hitbox(&self, cache: &[Cache]) -> Option<(u32, f32, f32, f32, f32)> {
        let p = self.insts.iter().find(|s| s.id == self.player && s.alive)?;
        let c = cache.iter().find(|c| c.name == p.def)?;
        Some((p.id, p.x, p.y, c.size.0, c.size.1))
    }

    /// 玩家死了就清空引用并开始重生倒计时。
    fn note_player_dead(&mut self) {
        if self.player == 0 {
            return;
        }
        let dead = match self.insts.iter().find(|s| s.id == self.player) {
            Some(s) => !s.alive,
            None => true,
        };
        if dead {
            let id = self.player;
            self.player = 0;
            self.respawn_t = 1.5;
            self.shake = self.shake.max(3.5);
            self.events.push(DamageEvent {
                id,
                hp: 0.0,
                dead: true,
                by_bolt: false,
                kind: DamageKind::Contact,
                amount: 0.0,
                x: 0.0,
                y: 0.0,
            });
        }
    }

    pub fn player(&self) -> Option<&Sprite> {
        self.insts.iter().find(|s| s.id == self.player && s.alive)
    }

    pub fn player_id(&self) -> u32 {
        self.player
    }

    pub fn player_hp(&self) -> Option<(f32, f32)> {
        self.player().map(|s| (s.hp, s.max_hp))
    }

    /// 每帧从键盘读进来的移动输入。
    pub fn set_input(&mut self, x: f32, jump: bool) {
        self.input_x = x.clamp(-1.0, 1.0);
        self.input_jump = jump;
    }

    /// 朝 `(dx, dy)` 方向发射一颗弹丸。返回是否真的打出去了（冷却中会拒绝）。
    pub fn cast(
        &mut self,
        dx: f32,
        dy: f32,
        speed: f32,
        damage: f32,
        paint: u16,
        color: [u8; 3],
    ) -> bool {
        if self.cast_cd > 0.0 {
            return false;
        }
        let Some((px, py)) = self.player().map(|p| (p.x, p.y)) else {
            return false;
        };
        let len = (dx * dx + dy * dy).sqrt().max(0.0001);
        self.bolts.push(Bolt {
            x: px + 0.5,
            y: py + 0.5,
            vx: dx / len * speed,
            vy: dy / len * speed,
            life: 2.5,
            damage,
            team: Team::Player,
            paint,
            color,
        });
        self.cast_cd = 0.20;
        true
    }

    // ------------------------------------------------------------------
    // 绘制
    // ------------------------------------------------------------------

    /// 把精灵画进视野纹理（在粒子之后调用，所以精灵压在最上层）。
    pub fn draw(&self, data: &mut [u8], view: &Viewport) {
        if self.insts.is_empty() {
            return;
        }
        let (vw, vh) = (view.w as i32, view.h as i32);
        for inst in &self.insts {
            if !inst.alive {
                continue;
            }
            let Some(def) = self.def(&inst.def) else {
                continue;
            };
            let Some(a) = self.atlas_for(def) else {
                continue;
            };
            let clip = if inst.grounded { "idle" } else { "air" };
            let frames = a.clip_frames(clip);
            let fi = frames[inst.frame.min(frames.len() - 1)];
            let Some(frame) = a.frames.get(fi) else {
                continue;
            };
            let sx = (inst.x - view.x).round() as i32;
            let sy = (inst.y - view.y).round() as i32;
            for py in 0..a.h as i32 {
                let y = sy + py;
                if y < 0 || y >= vh {
                    continue;
                }
                for px in 0..a.w as i32 {
                    let x = sx + px;
                    if x < 0 || x >= vw {
                        continue;
                    }
                    let fx = if inst.facing < 0 {
                        a.w as i32 - 1 - px
                    } else {
                        px
                    };
                    let si = ((py as usize) * a.w + fx as usize) * 4;
                    let al = frame.rgba[si + 3];
                    if al == 0 {
                        continue;
                    }
                    let o = ((y as usize) * view.w + x as usize) * 4;
                    let af = al as f32 / 255.0;
                    // 受击闪白：命中瞬间往白色推，给「这一下打实了」的反馈。
                    let fl = inst.flash.clamp(0.0, 1.0) * 0.85;
                    for c in 0..3 {
                        let mut v = frame.rgba[si + c] as f32;
                        if fl > 0.0 {
                            v += (255.0 - v) * fl;
                        }
                        let d = data[o + c] as f32;
                        data[o + c] = (d * (1.0 - af) + v * af) as u8;
                    }
                }
            }
        }

        // 弹丸：**拖尾 + 白热核心**。
        //
        // 原来是「3×3 亮核 + 一圈柔光」——一颗球。20 颗球同时飞，看起来还是球。
        // 现在改成沿速度方向拉一条拖尾：速度越快尾巴越长、越淡；
        // 头上一格混成白热。于是「雷符（130 格/秒）」是闪电状的道子，
        // 「熔浆弹（34 格/秒）」是一团慢慢挪的熔核 —— 同一套代码，两种质感。
        //
        // 尾巴长度 = speed / 34，上限 9 格：这个系数是照着最快（150）和最慢（34）
        // 试出来的，让最快的刚好拖满 4 格多、最慢的几乎没有尾巴。
        for b in &self.bolts {
            let sp = (b.vx * b.vx + b.vy * b.vy).sqrt();
            let (ux, uy) = if sp > 1.0 {
                (b.vx / sp, b.vy / sp)
            } else {
                (0.0, 0.0)
            };
            let tail = ((sp / 34.0) as i32).clamp(0, 9);
            // 尾巴：从头往后逐格变淡
            for i in (1..=tail).rev() {
                let t = i as f32 / tail as f32;      // 1 = 尾巴尖
                let px = (b.x - ux * i as f32 - view.x).round() as i32;
                let py = (b.y - uy * i as f32 - view.y).round() as i32;
                if px < 0 || py < 0 || px >= vw || py >= vh {
                    continue;
                }
                let k = (1.0 - t) * 0.55;            // 越靠尾越暗
                let o = ((py as usize) * view.w + px as usize) * 4;
                for c in 0..3 {
                    let base = data[o + c] as f32;
                    let add = b.color[c] as f32 * k;
                    let v = 255.0 - (255.0 - base) * (255.0 - add) / 255.0;
                    data[o + c] = v.clamp(0.0, 255.0) as u8;
                }
            }
            // 头：白热的核心（越快的弹丸核心越白）
            let bx = (b.x - view.x).round() as i32;
            let by = (b.y - view.y).round() as i32;
            let heat = (sp / 150.0).clamp(0.0, 1.0) * 0.55 + 0.35;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let x = bx + dx;
                    let y = by + dy;
                    if x < 0 || y < 0 || x >= vw || y >= vh {
                        continue;
                    }
                    let core = dx == 0 && dy == 0;
                    let k = if core { 1.0 } else { 0.4 };
                    let o = ((y as usize) * view.w + x as usize) * 4;
                    for c in 0..3 {
                        let base = data[o + c] as f32;
                        // 核心往白里推，外圈保持弹丸本身的颜色
                        let tint = if core {
                            b.color[c] as f32 * (1.0 - heat) + 255.0 * heat
                        } else {
                            b.color[c] as f32
                        };
                        let add = tint * k;
                        let v = 255.0 - (255.0 - base) * (255.0 - add) / 255.0;
                        data[o + c] = v.clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }

        // ---- 伤害数字 ----
        //
        // 3×5 点阵字，`SCALE = 1`：每个点阵像素 = 1 个纹理像素（屏幕 3×3），
        // 整字 9×15、带阴影 12×18 —— 这是「用户说舒服」的那一版尺寸。
        // 画在世界纹理里（像素风、和场景同一层），用 `DamageKind::color` 上色。
        for f in &self.floaters {
            let t = (f.age / f.life).clamp(0.0, 1.0);
            let sx = (f.x - view.x).round() as i32;
            let sy = (f.y - view.y - t * 22.0).round() as i32;
            let alpha = (1.0 - t * t).clamp(0.0, 1.0);
            draw_number(data, view, sx, sy, f.value, f.kind.color(), alpha);
        }
    }
}

/// 3×5 数字点阵（每行 3 bit，bit2=左）。
const GLYPHS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111], // 0
    [0b010, 0b110, 0b010, 0b010, 0b111], // 1
    [0b111, 0b001, 0b111, 0b100, 0b111], // 2
    [0b111, 0b001, 0b111, 0b001, 0b111], // 3
    [0b101, 0b101, 0b111, 0b001, 0b001], // 4
    [0b111, 0b100, 0b111, 0b001, 0b111], // 5
    [0b111, 0b100, 0b111, 0b101, 0b111], // 6
    [0b111, 0b001, 0b010, 0b010, 0b010], // 7
    [0b111, 0b101, 0b111, 0b101, 0b111], // 8
    [0b111, 0b101, 0b111, 0b001, 0b111], // 9
];

/// 在天上飘一个数字：阴影 + 彩色本体，alpha 淡出。
fn draw_number(
    data: &mut [u8],
    view: &Viewport,
    x: i32,
    y: i32,
    value: u32,
    color: [u8; 3],
    alpha: f32,
) {
    const SCALE: i32 = 1;
    let text = value.to_string();
    let mut cx = x - (text.len() as i32 * 4 * SCALE) / 2;
    for ch in text.bytes() {
        if ch.is_ascii_digit() {
            let g = GLYPHS[(ch - b'0') as usize];
            for (row, bits) in g.iter().enumerate() {
                for col in 0..3 {
                    if bits & (0b100 >> col) == 0 {
                        continue;
                    }
                    let px = cx + col * SCALE;
                    let py = y + row as i32 * SCALE;
                    for sy in 0..SCALE {
                        for sx in 0..SCALE {
                            blit_px(
                                data,
                                view,
                                px + sx + SCALE,
                                py + sy + SCALE,
                                [12, 10, 18],
                                alpha * 0.85,
                            );
                        }
                    }
                    for sy in 0..SCALE {
                        for sx in 0..SCALE {
                            blit_px(data, view, px + sx, py + sy, color, alpha);
                        }
                    }
                }
            }
        }
        cx += 4 * SCALE;
    }
}

/// 往视野纹理里画一个方块（加色混合，带 alpha）。
fn blit_px(data: &mut [u8], view: &Viewport, x: i32, y: i32, color: [u8; 3], alpha: f32) {
    if x < 0 || y < 0 || x >= view.w as i32 || y >= view.h as i32 {
        return;
    }
    let o = ((y as usize) * view.w + x as usize) * 4;
    let k = alpha.clamp(0.0, 1.0);
    for c in 0..3 {
        let base = data[o + c] as f32;
        let add = color[c] as f32 * k;
        let v = 255.0 - (255.0 - base) * (255.0 - add) / 255.0;
        data[o + c] = v.clamp(0.0, 255.0) as u8;
    }
}

/// 给法术层用的「这一格会不会挡住飞行物」。
///
/// 法术模块和精灵层是两套东西，但判据必须**完全一致**——两边各写一份，
/// 迟早会出现「火球穿墙」或者「火球撞空气」。
pub fn solid_at_public(grid: &Grid, mats: &[MaterialDef], gx: i32, gy: i32) -> bool {
    solid_at(grid, mats, gx, gy)
}

/// 两个轴对齐盒子是否相交。
#[inline]
fn overlap(ax: f32, ay: f32, aw: f32, ah: f32, bx: f32, by: f32, bw: f32, bh: f32) -> bool {
    ax < bx + bw && ax + aw > bx && ay < by + bh && ay + ah > by
}

/// 预编译的「一种类型」参数。
struct Cache {
    name: String,
    size: (f32, f32),
    gravity: f32,
    walk: f32,
    jump: f32,
    /// 迈台阶上限（格）= 身高 × 比例，见 `SpriteDef::step`。
    step: f32,
    ai: Ai,
    damage: f32,
    team: Team,
    fps: f32,
    aw: usize,
    ah: usize,
    idle: Vec<usize>,
    air: Vec<usize>,
}

/// 精灵脚下/身上这一格的材质会给它什么影响。
///
/// **只读、单向**：材质改变精灵（浮力、拖拽、烧死），精灵不推动材质。
/// 「精灵把沙子/水挤开」需要做质量守恒，是另一件事，先不做。
#[derive(Clone, Copy, Default)]
struct MatFx {
    wet: bool,
    burn: bool,
    acid: bool,
    powder: bool,
}

fn material_fx(grid: &Grid, mats: &[MaterialDef], x: i32, y: i32) -> MatFx {
    if x < 0 || y < 0 || x >= grid.w as i32 || y >= grid.h as i32 {
        return MatFx::default();
    }
    let id = grid.cells[y as usize * grid.w + x as usize];
    if id == ID_VOID {
        return MatFx::default();
    }
    let d = match mats.get(id as usize) {
        Some(d) => d,
        None => return MatFx::default(),
    };
    MatFx {
        wet: d.has_tag("wet"),
        burn: d.has_tag("molten") || d.has_tag("burning"),
        acid: d.has_tag("acid"),
        powder: d.state == MatterState::Powder,
    }
}

fn rand01(state: &mut u32) -> f32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    (x >> 8) as f32 / 16_777_216.0
}

/// 这一格会不会挡住精灵。世界外一律算墙。
#[inline]
fn solid_at(grid: &Grid, mats: &[MaterialDef], gx: i32, gy: i32) -> bool {
    if gx < 0 || gy < 0 || gx >= grid.w as i32 || gy >= grid.h as i32 {
        return true;
    }
    let id = grid.cells[gy as usize * grid.w + gx as usize];
    if id == ID_VOID {
        return false;
    }
    mats
        .get(id as usize)
        .map(|d| d.state == MatterState::Solid)
        .unwrap_or(true)
}

/// 轴对齐盒子和材质网格有没有相交。
#[inline]
fn box_hits(grid: &Grid, mats: &[MaterialDef], x: f32, y: f32, w: f32, h: f32) -> bool {
    let x0 = x.floor() as i32;
    let x1 = (x + w - 0.001).floor() as i32;
    let y0 = y.floor() as i32;
    let y1 = (y + h - 0.001).floor() as i32;
    for gy in y0..=y1 {
        for gx in x0..=x1 {
            if solid_at(grid, mats, gx, gy) {
                return true;
            }
        }
    }
    false
}
