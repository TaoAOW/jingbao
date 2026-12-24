//! 视觉粒子层 —— 项目里「精灵」这一类的第一块地基。
//!
//! # 它是什么，不是什么
//!
//! 这一层**只负责好看**：粒子不占格子、不参与模拟、不碰撞、不影响任何物理。
//! 它读世界（哪些格子是火、是岩浆、是水晶），然后往渲染缓冲上叠一层会动的像素。
//! 所以它和 v0.2 删掉的「第二世界」（实体 + 帧动画 + 碰撞 + 法术）不是一回事：
//! 那个世界有状态、能被打、要存档；这一层没有任何游戏逻辑，关掉它世界照常运行。
//!
//! # 为什么要有它
//!
//! 格子里的一切都是「一格一色」的静态像素。火只是在原地换色，水只是位移，
//! 水晶只是一块亮的石头。Noita 之所以感觉「活」，很大一部分来自**不参与模拟的
//! 那层粒子**：火星往上飘、烟往上卷、水晶偶尔闪一下、雪在天上飘。
//! 它们的成本极低（几百个点），却把「一张会动的图」变成「一个有空气的世界」。
//!
//! # 参考
//!
//! 做法参考了 [pixelfx](https://github.com/patch-gg/pixelfx)（MIT）与
//! [Sprite Fusion 的开源像素特效](https://www.spritefusion.com/pixel-art-vfx)（MIT）
//! 的两条核心经验：
//!
//! 1. **双缓冲**：一管颜色（不透明 / 半透明像素），一管光（加法叠加）。
//!    热的东西看起来热，靠的是光缓冲，而不是把像素本身画白。
//! 2. **每个随机数都来自种子**：同一个种子、同一段时间，画出来的每一帧完全一样，
//!    所以可以无头地渲染连拍图（contact sheet）来验收，而不是靠「我记得刚才挺好看」。
//!
//! # 和渲染层的关系
//!
//! 顺序是死的：**格子颜色 → 格子辉光 → 粒子颜色 → 粒子光**。
//! 前两步在 [`crate::render::paint_cells`] 里，后两步在这里的 [`Vfx::draw`]。
//! 游戏里由 `upload_grid` 调用；无头预览里由 `--vfx-sheet` 调用 ——
//! 两条路径走的是同一份绘制代码，所以「预览里好看、游戏里难看」这种事不会发生
//! （预览和游戏唯一的差别是视野大小和世界内容）。

pub mod png;
pub mod preview;

use bevy::prelude::*;

use crate::engine::{Grid, MaterialDef, SharedWorld, ID_VOID};
use crate::render::Viewport;

/// 粒子种类。种类决定运动、颜色和画法，而不是给每个效果写一份代码。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 火星 / 余烬：往上飘、会闪、自带暖光。
    Ember,
    /// 迸溅的火星：抛物线，落回地面就消失。
    Spark,
    /// 烟：慢、大、半透明、不发光。
    Smoke,
    /// 闪光：钉在格子上的一闪（四角星），用于水晶 / 辉光石。
    Glint,
    /// 灰烬 / 浮尘：慢慢往下沉，轻微摆动。
    Mote,
}

impl Kind {
    /// 重力（格/秒²）。正 = 向下。
    fn gravity(self) -> f32 {
        match self {
            Kind::Ember => 3.0,
            Kind::Spark => 260.0,
            Kind::Smoke => -1.5,
            Kind::Glint => 0.0,
            Kind::Mote => 4.0,
        }
    }

    /// 空气阻力（每秒保留的比例的对数近似）。
    fn drag(self) -> f32 {
        match self {
            Kind::Ember => 0.6,
            Kind::Spark => 0.1,
            Kind::Smoke => 0.9,
            Kind::Glint => 0.0,
            Kind::Mote => 0.2,
        }
    }
}

/// 一个粒子。**世界坐标（格）**，所以镜头平移时它跟着世界走，不会粘在屏幕上。
#[derive(Clone, Copy, Debug)]
pub struct Particle {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    /// 已经活了多久（秒）。
    pub age: f32,
    /// 总寿命（秒）。`age >= life` 就回收。
    pub life: f32,
    pub kind: Kind,
    /// 基础颜色（发光粒子用它当光的颜色）。
    pub color: [u8; 3],
    /// 发光强度 0..1：>0 的粒子会往「光缓冲」里加一圈柔光。
    pub glow: f32,
    /// 闪烁相位，让同一个粒子的明暗有自己的节奏。
    pub phase: f32,
}

/// 每个元素最多挂几个发射器。位掩码，便宜。
const EMIT_BURNING: u8 = 1 << 0;
const EMIT_MOLTEN: u8 = 1 << 1;
const EMIT_GLOW: u8 = 1 << 2;
const EMIT_ASH: u8 = 1 << 3;

/// 粒子上限。到顶就不再生新的 —— 宁可少一点，也不要一帧分配几万个点。
pub const MAX_PARTICLES: usize = 2400;

/// 发射的总闸门：超过这个数就只更新不新增，给已经上天的粒子留空间。
const SOFT_CAP: usize = 1800;

/// 粒子层状态。
#[derive(Resource)]
pub struct Vfx {
    pub parts: Vec<Particle>,
    /// 固定种子：同样的世界 + 同样的时间，画出来的帧完全一样。
    rng: u32,
    /// 累计时间（秒）。给「风」和闪烁用。
    pub time: f32,
    /// 开关（脚本 / 按键可以关掉，方便对比）。
    pub enabled: bool,
    /// 本帧新发射了多少（HUD 调试用）。
    pub spawned: u32,
}

impl Default for Vfx {
    fn default() -> Self {
        Self {
            parts: Vec::with_capacity(MAX_PARTICLES),
            rng: 0x9E37_79B9,
            time: 0.0,
            enabled: true,
            spawned: 0,
        }
    }
}

impl Vfx {
    /// 清空所有粒子（换世界 / 清屏时用）。
    pub fn clear(&mut self) {
        self.parts.clear();
    }

    /// 命中爆发：一圈带色火花 + 中心一闪。
    ///
    /// 颜色由伤害类型决定（调用方传 `DamageKind::color()`），所以火花和飘字同色，
    /// 玩家一眼能分清「这一下是火烧的还是自己打的」。
    pub fn hit_burst(&mut self, x: f32, y: f32, color: [u8; 3], power: f32) {
        if self.parts.len() >= MAX_PARTICLES {
            return;
        }
        let power = power.clamp(0.4, 2.0);
        let n = (7.0 * power).round().clamp(3.0, 16.0) as usize;
        for _ in 0..n {
            let a = self.rand_range(0.0, 6.283);
            let sp = self.rand_range(16.0, 58.0) * power;
            let life = self.rand_range(0.16, 0.4) * power.min(1.4);
            let phase = self.rand_range(0.0, 6.283);
            self.parts.push(Particle {
                x,
                y,
                vx: a.cos() * sp,
                vy: a.sin() * sp - 14.0,
                age: 0.0,
                life,
                kind: Kind::Spark,
                color,
                glow: 0.55,
                phase,
            });
        }
        self.parts.push(Particle {
            x,
            y,
            vx: 0.0,
            vy: 0.0,
            age: 0.0,
            life: 0.09,
            kind: Kind::Glint,
            color: [255, 255, 255],
            glow: 1.0,
            phase: 0.0,
        });
    }

    // ------------------------------------------------------------------
    // 随机数：xorshift32。够快、够均匀，而且**可复现**。
    // ------------------------------------------------------------------

    #[inline]
    fn rand_u32(&mut self) -> u32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        x
    }

    #[inline]
    fn rand01(&mut self) -> f32 {
        (self.rand_u32() >> 8) as f32 / (1 << 24) as f32
    }

    #[inline]
    fn rand_range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.rand01()
    }

    // ------------------------------------------------------------------
    // 推进一帧
    // ------------------------------------------------------------------

    /// 推进粒子并发射新的。
    ///
    /// 顺序有讲究：**先发射、再推进**。反过来会让新粒子在第一帧就老了一帧，
    /// 出生点看起来会「跳」一下。
    pub fn step(&mut self, grid: &Grid, defs: &[MaterialDef], view: &Viewport, dt: f32) {
        if !self.enabled {
            return;
        }
        let dt = dt.clamp(0.0, 0.1);
        self.time += dt;
        self.spawned = 0;

        self.emit(grid, defs, view, dt);
        self.advance(grid, dt);
    }

    /// 扫描视野内的格子，按元素标签决定要不要冒粒子。
    ///
    /// **只扫视野内**：视野外的东西看不见，没必要为它花 CPU。
    /// 代价是「刚滑出屏幕的火堆」会停止生成新粒子（已在飞的还会继续），
    /// 这恰恰是想要的 —— 反正也看不见。
    fn emit(&mut self, grid: &Grid, defs: &[MaterialDef], view: &Viewport, dt: f32) {
        if self.parts.len() >= SOFT_CAP {
            return;
        }

        // 元素 id → 发射器位掩码。每个元素最多算一次，之后每格只是一次查表。
        let mut bits = vec![0u8; defs.len()];
        for (i, d) in defs.iter().enumerate() {
            bits[i] = emitter_bits(d);
        }

        let ox = view.x.round() as i32;
        let oy = view.y.round() as i32;
        let gw = grid.w as i32;
        let gh = grid.h as i32;

        for vy in 0..view.h {
            let gy = oy + vy as i32;
            if gy < 0 || gy >= gh {
                continue;
            }
            let row = gy as usize * grid.w;
            for vx in 0..view.w {
                let gx = ox + vx as i32;
                if gx < 0 || gx >= gw {
                    continue;
                }
                let id = grid.cells[row + gx as usize] as usize;
                if id == ID_VOID as usize {
                    continue;
                }
                let b = bits.get(id).copied().unwrap_or(0);
                if b == 0 {
                    continue;
                }
                let def = &defs[id];
                // 每格的随机数**每帧独立**：火堆里的点不约而同地冒火星会很假。
                let r = self.rand01();

                if b & EMIT_BURNING != 0 {
                    // 火：火星为主，偶尔一团烟
                    if r < 0.9 * dt {
                        self.spawn_ember(def, gx as f32 + 0.5, gy as f32 + 0.5);
                    } else if r < 0.9 * dt + 0.10 * dt {
                        self.spawn_smoke(def, gx as f32 + 0.5, gy as f32 + 0.2);
                    }
                } else if b & EMIT_MOLTEN != 0 {
                    // 岩浆：慢冒的余烬 + 偶尔溅起来的一点火星
                    if r < 0.05 * dt {
                        self.spawn_ember(def, gx as f32 + 0.5, gy as f32 - 0.2);
                    } else if r < 0.05 * dt + 0.03 * dt {
                        self.spawn_spark(def, gx as f32 + 0.5, gy as f32 + 0.5);
                    }
                } else if b & EMIT_GLOW != 0 {
                    // 水晶 / 辉光石 / 荧光菇：一闪而过的星芒，稀疏才好看
                    if r < 0.02 * dt {
                        self.spawn_glint(def, gx as f32 + 0.5, gy as f32 + 0.5);
                    }
                } else if b & EMIT_ASH != 0 {
                    // 灰烬堆：慢慢浮起来的灰
                    if r < 0.03 * dt {
                        self.spawn_mote(def, gx as f32 + 0.5, gy as f32 + 0.5);
                    }
                }

                if self.parts.len() >= SOFT_CAP {
                    return;
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // 各种粒子的出生参数（美术方向都在这里，改一个数就换一种手感）
    // ------------------------------------------------------------------

    fn spawn_ember(&mut self, def: &MaterialDef, x: f32, y: f32) {
        if self.parts.len() >= MAX_PARTICLES {
            return;
        }
        let phase = self.rand_range(0.0, 6.283);
        let (vx, vy) = (self.rand_range(-7.0, 7.0), self.rand_range(-34.0, -14.0));
        let life = self.rand_range(0.55, 1.35);
        // 余烬的颜色以元素自己的颜色为基准往白热方向提，而不是写死橙色 ——
        // 以后加了蓝色的火，粒子自动跟着变蓝。
        let base = mix(def.color, [255, 236, 190], 0.55);
        self.parts.push(Particle {
            x,
            y,
            vx,
            vy,
            age: 0.0,
            life,
            kind: Kind::Ember,
            color: base,
            glow: 0.40,
            phase,
        });
        self.spawned += 1;
    }

    fn spawn_spark(&mut self, def: &MaterialDef, x: f32, y: f32) {
        if self.parts.len() >= MAX_PARTICLES {
            return;
        }
        let phase = self.rand_range(0.0, 6.283);
        let vx = self.rand_range(-40.0, 40.0);
        let vy = self.rand_range(-110.0, -45.0);
        let life = self.rand_range(0.25, 0.6);
        let base = mix(def.color, [255, 250, 220], 0.7);
        self.parts.push(Particle {
            x,
            y,
            vx,
            vy,
            age: 0.0,
            life,
            kind: Kind::Spark,
            color: base,
            glow: 0.40,
            phase,
        });
        self.spawned += 1;
    }

    fn spawn_smoke(&mut self, def: &MaterialDef, x: f32, y: f32) {
        if self.parts.len() >= MAX_PARTICLES {
            return;
        }
        let phase = self.rand_range(0.0, 6.283);
        let vx = self.rand_range(-4.0, 4.0);
        let vy = self.rand_range(-14.0, -6.0);
        let life = self.rand_range(1.1, 2.4);
        // 烟的颜色比火暗得多，并且带一点火的色相 —— 白烟在像素风里很突兀。
        let base = mix([52, 52, 60], def.color, 0.18);
        self.parts.push(Particle {
            x,
            y,
            vx,
            vy,
            age: 0.0,
            life,
            kind: Kind::Smoke,
            color: base,
            glow: 0.0,
            phase,
        });
        self.spawned += 1;
    }

    fn spawn_glint(&mut self, def: &MaterialDef, x: f32, y: f32) {
        if self.parts.len() >= MAX_PARTICLES {
            return;
        }
        let phase = self.rand_range(0.0, 6.283);
        let life = self.rand_range(0.35, 0.9);
        // 星芒的颜色 = 元素颜色往白里提，所以水晶是青白、辉光石是暖白。
        let base = mix(def.color, [255, 255, 255], 0.72);
        self.parts.push(Particle {
            x,
            y,
            vx: 0.0,
            vy: 0.0,
            age: 0.0,
            life,
            kind: Kind::Glint,
            color: base,
            glow: 0.40,
            phase,
        });
        self.spawned += 1;
    }

    fn spawn_mote(&mut self, def: &MaterialDef, x: f32, y: f32) {
        if self.parts.len() >= MAX_PARTICLES {
            return;
        }
        let phase = self.rand_range(0.0, 6.283);
        let vx = self.rand_range(-5.0, 5.0);
        let vy = self.rand_range(-6.0, 4.0);
        let life = self.rand_range(1.5, 3.2);
        let base = mix(def.color, [150, 140, 128], 0.5);
        self.parts.push(Particle {
            x,
            y,
            vx,
            vy,
            age: 0.0,
            life,
            kind: Kind::Mote,
            color: base,
            glow: 0.0,
            phase,
        });
        self.spawned += 1;
    }

    // ------------------------------------------------------------------
    // 运动 + 回收
    // ------------------------------------------------------------------

    fn advance(&mut self, grid: &Grid, dt: f32) {
        let (gw, gh) = (grid.w as f32, grid.h as f32);
        let wind = (self.time * 0.7).sin(); // 一阵很慢的风，让所有粒子一起轻微横摆
        let mut i = 0;
        while i < self.parts.len() {
            let p = &mut self.parts[i];
            p.age += dt;
            if p.age >= p.life {
                self.parts.swap_remove(i);
                continue;
            }
            let g = p.kind.gravity();
            p.vy += g * dt;
            let drag = p.kind.drag();
            p.vx *= 1.0 - drag * dt;
            p.vy *= 1.0 - drag * dt * 0.5;
            if matches!(p.kind, Kind::Ember | Kind::Smoke | Kind::Mote) {
                p.vx += wind * 3.0 * dt;
            }
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            if p.x < -4.0 || p.y < -8.0 || p.x > gw + 4.0 || p.y > gh + 8.0 {
                self.parts.swap_remove(i);
                continue;
            }
            i += 1;
        }
    }

    // ------------------------------------------------------------------
    // 绘制
    // ------------------------------------------------------------------

    /// 把粒子画进 RGBA 缓冲（先颜色，再光）。
    ///
    /// `data` 是 `view.w * view.h * 4` 的像素缓冲，布局与渲染层完全一致。
    pub fn draw(&self, data: &mut [u8], view: &Viewport) {
        let (w, h) = (view.w, view.h);
        if data.len() < w * h * 4 {
            return;
        }
        let ox = view.x.round() as f32;
        let oy = view.y.round() as f32;

        // 第一遍：颜色。alpha 混合到地形上。
        for p in &self.parts {
            let t = (p.age / p.life).clamp(0.0, 1.0);
            let (sx, sy) = ((p.x - ox).round() as i32, (p.y - oy).round() as i32);
            if sx < -2 || sy < -2 || sx >= w as i32 + 2 || sy >= h as i32 + 2 {
                continue;
            }
            match p.kind {
                Kind::Ember => {
                    let flicker = 0.75 + 0.25 * (p.age * 42.0 + p.phase).sin();
                    let a = (1.0 - t).powf(0.6) * flicker;
                    blend_px(data, w, h, sx, sy, ember_ramp(t, p.color), a);
                }
                Kind::Spark => {
                    let a = (1.0 - t).powf(0.35);
                    blend_px(data, w, h, sx, sy, p.color, a);
                }
                Kind::Smoke => {
                    // 烟：越老越淡、越大。用 2×2 的块，比 1 像素更容易读成「一团」。
                    let a = 0.10 * (1.0 - t).powf(0.8);
                    blend_px(data, w, h, sx, sy, p.color, a * 0.8);
                    blend_px(data, w, h, sx + 1, sy, p.color, a * 0.5);
                    blend_px(data, w, h, sx, sy + 1, p.color, a * 0.5);
                }
                Kind::Mote => {
                    let a = 0.30 * (1.0 - t).powf(0.7);
                    blend_px(data, w, h, sx, sy, p.color, a);
                }
                Kind::Glint => {
                    // 星芒：一亮一暗的节奏，中心一个亮点，四角细光。
                    let pulse = (t * std::f32::consts::PI).sin();
                    blend_px(data, w, h, sx, sy, p.color, pulse);
                    let arm = p.color.map(|c| (c as f32 * 0.75) as u8);
                    blend_px(data, w, h, sx + 1, sy, arm, pulse * 0.55);
                    blend_px(data, w, h, sx - 1, sy, arm, pulse * 0.55);
                    blend_px(data, w, h, sx, sy + 1, arm, pulse * 0.55);
                    blend_px(data, w, h, sx, sy - 1, arm, pulse * 0.55);
                }
            }
        }

        // 第二遍：光。加法叠加，最后做，所以它压在颜色上面 —— 热的东西才会「亮出来」。
        for p in &self.parts {
            if p.glow <= 0.0 {
                continue;
            }
            let t = (p.age / p.life).clamp(0.0, 1.0);
            let (sx, sy) = (p.x - ox, p.y - oy);
            let k = p.glow * (1.0 - t).powf(0.8);
            let radius = match p.kind {
                Kind::Glint => 2.6,
                Kind::Spark => 3.0,
                Kind::Ember => 3.0,
                _ => 0.0,
            };
            if radius > 0.0 {
                add_light(data, w, h, sx, sy, radius, p.color, k);
            }
        }
    }
}

/// 元素标签 → 发射器位掩码。
///
/// **为什么按标签而不是按名字**：名字是内容，标签是语义。以后有人做一个
/// 「冷火」（tag 里照样写 burning），粒子层不用改一行代码就会冒火星。
fn emitter_bits(def: &MaterialDef) -> u8 {
    let mut b = 0;
    if def.tags.is_empty() {
        return 0;
    }
    if def.has_tag("burning") {
        b |= EMIT_BURNING;
    } else if def.has_tag("molten") {
        b |= EMIT_MOLTEN;
    } else if def.has_tag("glow") {
        b |= EMIT_GLOW;
    } else if def.has_tag("ash") {
        b |= EMIT_ASH;
    }
    b
}

/// 余烬的颜色随寿命走：白热 → 橙 → 暗红。
fn ember_ramp(t: f32, base: [u8; 3]) -> [u8; 3] {
    if t < 0.4 {
        mix(base, [255, 120, 40], t / 0.4)
    } else {
        mix([255, 120, 40], [130, 26, 8], (t - 0.4) / 0.6)
    }
}

#[inline]
fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        (a[0] as f32 + (b[0] as f32 - a[0] as f32) * t) as u8,
        (a[1] as f32 + (b[1] as f32 - a[1] as f32) * t) as u8,
        (a[2] as f32 + (b[2] as f32 - a[2] as f32) * t) as u8,
    ]
}

/// alpha 混合一个像素。
#[inline]
fn blend_px(data: &mut [u8], w: usize, h: usize, x: i32, y: i32, c: [u8; 3], a: f32) {
    if a <= 0.002 || x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
        return;
    }
    if a >= 0.995 {
        let o = (y as usize * w + x as usize) * 4;
        data[o] = c[0];
        data[o + 1] = c[1];
        data[o + 2] = c[2];
        return;
    }
    let o = (y as usize * w + x as usize) * 4;
    for k in 0..3 {
        let d = data[o + k] as f32;
        data[o + k] = (d * (1.0 - a) + c[k] as f32 * a) as u8;
    }
}

/// 加法叠加一圈柔光（二次衰减）。
#[inline]
fn add_light(data: &mut [u8], w: usize, h: usize, cx: f32, cy: f32, radius: f32, c: [u8; 3], k: f32) {
    if k <= 0.002 {
        return;
    }
    let r = radius.ceil() as i32;
    let (ix, iy) = (cx.round() as i32, cy.round() as i32);
    for dy in -r..=r {
        let y = iy + dy;
        if y < 0 || y >= h as i32 {
            continue;
        }
        for dx in -r..=r {
            let x = ix + dx;
            if x < 0 || x >= w as i32 {
                continue;
            }
            let d = ((dx * dx + dy * dy) as f32).sqrt() / radius;
            if d >= 1.0 {
                continue;
            }
            let f = (1.0 - d) * (1.0 - d);
            let o = (y as usize * w + x as usize) * 4;
            for m in 0..3 {
                // screen 混合而不是直接相加：几百个余烬的光在火堆中心会叠在一起，
                // 直接相加几次就顶满 255，整片火又变成一块白。screen 是收敛的，
                // 叠多少次也只会越来越接近白，不会「一叠就白」。
                let add = c[m] as f32 * k * f;
                let base = data[o + m] as f32;
                let v = 255.0 - (255.0 - base) * (255.0 - add.min(255.0)) / 255.0;
                data[o + m] = if v > 255.0 { 255 } else { v as u8 };
            }
        }
    }
}

// ----------------------------------------------------------------------
// Bevy 系统
// ----------------------------------------------------------------------

/// 每帧推进粒子。放在 `upload_grid` **之前**，否则本帧画出来的是上一帧的粒子。
pub fn update_vfx(
    world: Res<SharedWorld>,
    view: Res<Viewport>,
    time: Res<Time>,
    mut vfx: ResMut<Vfx>,
) {
    if !vfx.enabled {
        return;
    }
    let dt = time.delta_secs();
    if dt <= 0.0 {
        return;
    }
    let mut guard = world.lock();
    vfx.step(&guard.grid, guard.mats.defs(), &view, dt);
    // 精灵层攒下的命中事件 → 火花。`hit_fx` 是「本帧没来得及画」的队列，
    // 由这里统一消费，避免精灵模块直接依赖 Vfx。
    let hits = std::mem::take(&mut guard.sprites.hit_fx);
    for (x, y, color, power) in hits {
        vfx.hit_burst(x, y, color, power);
    }
}
