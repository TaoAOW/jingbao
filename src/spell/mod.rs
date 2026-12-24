//! 法术特效：大火球 / 天雷 / 大冰锥 / 毒气团 / 生长树木 / 小黑洞
//!
//! 这一层是**画面上的大场面**，和精灵/粒子分开：
//!
//! * 火球：会飞的球，命中后炸开（点燃、范围伤害、抖屏、火花）；
//! * 天雷：天空劈到目标点的锯齿闪电，全屏闪白 + 落点燃烧；
//! * 大冰锥：从地面猛地长出一根冰刺，伤害一条线；
//! * 毒气团：一团绿色的毒雾，持续伤害、慢慢散开；
//! * 生长树木：从地面长出一棵树（树干 + 树冠）；
//! * 小黑洞：一个小黑洞，把范围里的元素**清掉**，并持续伤害敌人。
//!
//! 绘制是在视野纹理上做加色（黑洞做减色）混合，所以火球/闪电会真的发亮。
//!
//! 触发键见 `input::player_control`：S 火球 / O 天雷 / I 冰锥 / Z 毒气 / V 树 / U 黑洞。

use bevy::prelude::*;

use crate::engine::{Grid, MaterialDef};
use crate::render::Viewport;
use crate::sprite::DamageKind;

/// 一颗飞行中的火球。
#[derive(Clone, Debug)]
pub struct Fireball {
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub age: f32,
    pub life: f32,
}

/// 一道闪电。
#[derive(Clone, Debug)]
pub struct Zap {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub age: f32,
    pub life: f32,
    pub seed: u32,
}

/// 毒气团 / 冰锥 / 树 / 黑洞共用的「生成点 + 生命」状态。
#[derive(Clone, Debug)]
pub struct Spawned {
    pub x: f32,
    pub y: f32,
    pub age: f32,
    pub life: f32,
    pub tick: u32,
}

/// 法术层状态。
#[derive(Resource, Default)]
pub struct SpellWorld {
    pub fireballs: Vec<Fireball>,
    pub zaps: Vec<Zap>,
    pub gas: Vec<Spawned>,
    pub spikes: Vec<Spawned>,
    pub trees: Vec<Spawned>,
    pub holes: Vec<Spawned>,
    /// 全屏闪白 0..1（天雷落地那一下）。
    pub flash: f32,
    /// 法术造成的抖屏（和精灵层的 `shake` 相加）。
    pub shake: f32,
    /// 本 tick 要写进网格的格子：`(x, y, 材质 id)`。
    pub paint: Vec<(i32, i32, u16)>,
    /// 本 tick 要**清空**的格子（小黑洞）：`(x, y)`。
    pub clear: Vec<(i32, i32)>,
    /// 本 tick 要伤害的目标：`(x, y, 半径, 伤害, 类型)`。
    pub hits: Vec<(f32, f32, f32, f32, DamageKind)>,
    /// 火球爆炸时点着的格子。
    pub ignite: Vec<(i32, i32)>,
    /// 材质 id（施法时由调用方解析好）。
    pub fire_id: u16,
    pub ice_id: u16,
    pub wood_id: u16,
    pub plant_id: u16,
    pub virus_id: u16,
}

impl SpellWorld {
    /// 朝 `(dx, dy)` 扔一颗火球。
    pub fn cast_fireball(&mut self, x: f32, y: f32, dx: f32, dy: f32) {
        let len = (dx * dx + dy * dy).sqrt().max(0.001);
        self.fireballs.push(Fireball {
            x,
            y,
            vx: dx / len * 115.0,
            vy: dy / len * 115.0,
            age: 0.0,
            life: 2.4,
        });
        self.shake = self.shake.max(2.0);
    }

    /// 从天空朝 `(x, y)` 劈一雷。
    pub fn cast_thunder(&mut self, x: f32, y: f32) {
        let seed = (x * 31.0 + y * 17.0) as u32 ^ 0x5EED_1234;
        self.zaps.push(Zap {
            x0: x + 6.0,
            y0: 0.0,
            x1: x,
            y1: y,
            age: 0.0,
            life: 0.9,
            seed,
        });
        self.zaps.push(Zap {
            x0: x - 9.0,
            y0: 0.0,
            x1: x + 2.0,
            y1: y - 2.0,
            age: 0.0,
            life: 0.7,
            seed: seed.wrapping_mul(7).wrapping_add(13),
        });
        self.flash = 1.0;
        self.shake = self.shake.max(9.0);
        // 伤害：雷劈中的那一条。**这一行曾经漏掉**——重写法术模块时只保留了
        // 闪电的视觉和点燃，忘了 push 伤害，结果「雷只有光、没有伤害」。
        self.hits.push((x, y, 12.0, 70.0, DamageKind::Bolt));
        for dy in -3..=3 {
            for dx in -3..=3 {
                if dx * dx + dy * dy <= 9 {
                    self.ignite.push((x as i32 + dx, y as i32 + dy));
                }
            }
        }
    }

    /// 毒气团：在目标点喷一团病毒格（靠元胞自己散开），持续伤害。
    pub fn cast_gas(&mut self, x: f32, y: f32) {
        self.gas.push(Spawned {
            x,
            y,
            age: 0.0,
            life: 1.8,
            tick: 0,
        });
        let cx = x as i32;
        let cy = y as i32;
        for dy in -8..=8 {
            for dx in -8..=8 {
                let d2 = dx * dx + dy * dy;
                if d2 > 64 {
                    continue;
                }
                // 稀疏一点：留孔洞，散开才像气团
                if ((dx * 7 + dy * 13) as i32).rem_euclid(10) < 6 {
                    self.paint.push((cx + dx, cy + dy, self.virus_id));
                }            }
        }
        self.shake = self.shake.max(2.0);
    }

    /// 大冰锥：从地面往上长一根冰刺。
    pub fn cast_spike(&mut self, x: f32, y: f32) {
        self.spikes.push(Spawned {
            x,
            y,
            age: 0.0,
            life: 0.42,
            tick: 0,
        });
        self.hits.push((x, y - 6.0, 5.0, 55.0, DamageKind::Bolt));
        self.shake = self.shake.max(4.0);
    }

    /// 生长树木：从地面长出一棵树。
    pub fn cast_tree(&mut self, x: f32, y: f32) {
        self.trees.push(Spawned {
            x,
            y,
            age: 0.0,
            life: 1.3,
            tick: 0,
        });
    }

    /// 小黑洞：清空范围里的元素，并持续伤害敌人。
    pub fn cast_hole(&mut self, x: f32, y: f32) {
        self.holes.push(Spawned {
            x,
            y,
            age: 0.0,
            life: 1.6,
            tick: 0,
        });
        self.hits.push((x, y, 9.0, 35.0, DamageKind::Fall));
        self.shake = self.shake.max(4.0);
        self.flash = self.flash.max(0.25);
    }

    /// 推进一帧：飞行/生长/吞噬、闪白/抖动衰减。
    pub fn step(&mut self, grid: &Grid, mats: &[MaterialDef], dt: f32) {
        self.flash = (self.flash - dt * 3.0).max(0.0);
        self.shake *= 1.0 - (5.0 * dt).min(1.0);

        // ---- 火球 ----
        let mut boom: Vec<(f32, f32)> = Vec::new();
        for f in &mut self.fireballs {
            f.age += dt;
            f.x += f.vx * dt;
            f.y += f.vy * dt;
            let gx = f.x.floor() as i32;
            let gy = f.y.floor() as i32;
            let solid = gx < 0
                || gy < 0
                || gx >= grid.w as i32
                || gy >= grid.h as i32
                || crate::sprite::solid_at_public(grid, mats, gx, gy);
            if solid || f.age >= f.life {
                boom.push((f.x, f.y));
                f.age = f.life + 1.0;
            }
        }
        self.fireballs.retain(|f| f.age < f.life);
        for (x, y) in boom {
            self.explode(x, y);
        }

        // ---- 闪电 ----
        for z in &mut self.zaps {
            z.age += dt;
        }
        self.zaps.retain(|z| z.age < z.life);

        // ---- 毒气（持续伤害，气本身靠元胞散开） ----
        for g in &mut self.gas {
            g.age += dt;
            g.tick += 1;
            if g.tick % 15 == 0 {
                self.hits
                    .push((g.x, g.y, 9.0, 6.0, DamageKind::Acid));
            }
        }
        self.gas.retain(|g| g.age < g.life);

        // ---- 冰锥：从底部往上长 ----
        for s in &mut self.spikes {
            s.age += dt;
            let p = (s.age / s.life).clamp(0.0, 1.0);
            let h = (14.0 * p) as i32;
            let bx = s.x as i32;
            let by = s.y as i32;
            for row in 0..=h {
                let w = 1 + (row as f32 / 14.0 * 2.0) as i32;
                for dx in -w..=w {
                    if row > 2 && dx.abs() > 1 && row < h - 3 {
                        continue; // 中段留空，像冰棱
                    }
                    self.paint.push((bx + dx, by - row, self.ice_id));
                }
            }
        }
        self.spikes.retain(|s| s.age < s.life);

        // ---- 树：一根树干 + 顶部树冠 ----
        for t in &mut self.trees {
            t.age += dt;
            let p = (t.age / t.life).clamp(0.0, 1.0);
            let h = (14.0 * p) as i32;
            let bx = t.x as i32;
            let by = t.y as i32;
            for row in 0..=h {
                self.paint.push((bx, by - row, self.wood_id));
                if row % 4 == 2 && row > 2 {
                    self.paint.push((bx + 1, by - row, self.wood_id));
                    self.paint.push((bx - 1, by - row, self.wood_id));
                }
            }
            if p > 0.75 {
                let top = by - h;
                for dy in -3..=2 {
                    for dx in -4..=4 {
                        if dx * dx + dy * dy <= 12 {
                            self.paint.push((bx + dx, top + dy, self.plant_id));
                        }
                    }
                }
            }
        }
        self.trees.retain(|t| t.age < t.life);

        // ---- 小黑洞：吞格子 ----
        for h in &mut self.holes {
            h.age += dt;
            h.tick += 1;
            let p = (h.age / h.life).clamp(0.0, 1.0);
            let r = (7.0 * (p * std::f32::consts::PI).sin()).max(0.0);
            let ri = r as i32;
            let cx = h.x as i32;
            let cy = h.y as i32;
            for dy in -ri..=ri {
                for dx in -ri..=ri {
                    if (dx * dx + dy * dy) as f32 <= r * r {
                        self.clear.push((cx + dx, cy + dy));
                    }
                }
            }
            if h.tick % 12 == 0 {
                self.hits
                    .push((h.x, h.y, r + 2.0, 8.0, DamageKind::Fall));
            }
        }
        self.holes.retain(|h| h.age < h.life);
    }

    /// 火球炸开：一片火、一片伤害、抖屏。
    fn explode(&mut self, x: f32, y: f32) {
        self.hits.push((x, y, 16.0, 55.0, DamageKind::Fire));
        self.shake = self.shake.max(7.0);
        self.flash = self.flash.max(0.35);
        for dy in -6..=6 {
            for dx in -6..=6 {
                if dx * dx + dy * dy <= 36 && (dx * dx + dy * dy <= 9 || dx % 2 == 0) {
                    self.ignite.push((x as i32 + dx, y as i32 + dy));
                }
            }
        }
    }

    /// 把法术画到视野纹理上（加色混合，所以会亮；黑洞做减色）。
    pub fn draw(&self, data: &mut [u8], view: &Viewport) {
        if data.len() < view.w * view.h * 4 {
            return;
        }

        // 火球：中心白、外圈橙红的圆，带闪烁
        for f in &self.fireballs {
            let cx = f.x - view.x as f32;
            let cy = f.y - view.y as f32;
            let t = (f.age * 18.0).sin() * 0.5 + 0.5;
            let r = 6.5 + t * 1.2;
            for py in (cy - r).floor() as i32..=(cy + r).ceil() as i32 {
                for px in (cx - r).floor() as i32..=(cx + r).ceil() as i32 {
                    let dx = px as f32 + 0.5 - cx;
                    let dy = py as f32 + 0.5 - cy;
                    let d = (dx * dx + dy * dy).sqrt();
                    if d > r {
                        continue;
                    }
                    let k = (1.0 - d / r).powf(1.6);
                    add_px(
                        data,
                        view,
                        px,
                        py,
                        [
                            (255.0 * k) as u8,
                            (150.0 * k * (0.7 + t * 0.3)) as u8,
                            (40.0 * k * k) as u8,
                        ],
                        1.0,
                    );
                }
            }
            for i in 1..=6 {
                let px = cx - f.vx * 0.006 * i as f32;
                let py = cy - f.vy * 0.006 * i as f32;
                let k = 1.0 - i as f32 / 7.0;
                add_px(
                    data,
                    view,
                    px as i32,
                    py as i32,
                    [(255.0 * k) as u8, (120.0 * k) as u8, 30],
                    1.0,
                );
            }
        }

        // 毒气：一层绿雾
        for g in &self.gas {
            let cx = g.x - view.x as f32;
            let cy = g.y - view.y as f32;
            let t = g.age / g.life;
            let r = 9.0 + t * 4.0;
            for py in (cy - r).floor() as i32..=(cy + r).ceil() as i32 {
                for px in (cx - r).floor() as i32..=(cx + r).ceil() as i32 {
                    let dx = px as f32 + 0.5 - cx;
                    let dy = py as f32 + 0.5 - cy;
                    let d = (dx * dx + dy * dy).sqrt();
                    if d > r {
                        continue;
                    }
                    let k = (1.0 - d / r).powf(1.4) * 0.55 * (1.0 - t);
                    add_px(data, view, px, py, [110, 230, 120], k);
                }
            }
        }

        // 冰锥：白蓝的三角
        for s in &self.spikes {
            let bx = (s.x - view.x as f32) as i32;
            let by = (s.y - view.y as f32) as i32;
            let p = (s.age / s.life).clamp(0.0, 1.0);
            let h = (14.0 * p) as i32;
            for row in 0..=h {
                let w = 1 + (row as f32 / 14.0 * 2.0) as i32;
                for dx in -w..=w {
                    let k = if dx == 0 { 1.0 } else { 0.6 };
                    add_px(data, view, bx + dx, by - row, [200, 240, 255], k);
                }
            }
        }

        // 小黑洞：暗盘 + 紫边（减色 + 少量加色）
        for h in &self.holes {
            let cx = (h.x - view.x as f32).round() as i32;
            let cy = (h.y - view.y as f32).round() as i32;
            let p = (h.age / h.life).clamp(0.0, 1.0);
            let r = (7.0 * (p * std::f32::consts::PI).sin()).max(0.0);
            let ri = r as i32;
            for dy in -ri..=ri {
                for dx in -ri..=ri {
                    let d = ((dx * dx + dy * dy) as f32).sqrt();
                    if d <= r {
                        // 中心越黑
                        sub_px(data, view, cx + dx, cy + dy, 1.0 - (d / r).powf(2.0) * 0.15);
                    }
                    if (d - r).abs() < 1.2 {
                        add_px(data, view, cx + dx, cy + dy, [150, 90, 255], 0.55);
                    }
                }
            }
        }

        // 闪电
        for z in &self.zaps {
            let on = (z.age * 42.0).sin() > -0.2;
            if !on && z.age > 0.06 {
                continue;
            }
            let steps = 64;
            let mut prev: Option<(i32, i32)> = None;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let jitter = (z
                    .seed
                    .wrapping_add((i as u32).wrapping_mul(2_654_435_761))
                    % 1000) as f32
                    / 1000.0
                    - 0.5;
                let x = z.x0 + (z.x1 - z.x0) * t + jitter * 7.0 * (1.0 - t);
                let y = z.y0 + (z.y1 - z.y0) * t;
                let px = (x - view.x as f32) as i32;
                let py = (y - view.y as f32) as i32;
                if let Some((qx, qy)) = prev {
                    let n = ((px - qx).abs() + (py - qy).abs()).max(1);
                    for st in 0..=n {
                        let ix = qx + (px - qx) * st / n;
                        let iy = qy + (py - qy) * st / n;
                        add_px(data, view, ix, iy, [200, 230, 255], 1.0);
                        add_px(data, view, ix + 1, iy, [120, 160, 255], 0.8);
                        add_px(data, view, ix, iy + 1, [120, 160, 255], 0.8);
                    }
                }
                prev = Some((px, py));
            }
            let bx = (z.x1 - view.x as f32) as i32;
            let by = (z.y1 - view.y as f32) as i32;
            for dy in -7..=7 {
                for dx in -7..=7 {
                    let d = ((dx * dx + dy * dy) as f32).sqrt();
                    if d > 7.0 {
                        continue;
                    }
                    let k = (1.0 - d / 7.0).powf(2.0);
                    add_px(
                        data,
                        view,
                        bx + dx,
                        by + dy,
                        [(255.0 * k) as u8, (230.0 * k) as u8, (180.0 * k) as u8],
                        1.0,
                    );
                }
            }
        }

        // 全屏闪白
        if self.flash > 0.01 {
            let k0 = self.flash * 0.35;
            for o in data.chunks_exact_mut(4) {
                let a = o[3] as f32 / 255.0;
                if a <= 0.0 {
                    continue;
                }
                let k = k0 * a;
                for c in 0..3 {
                    let v = o[c] as f32 + 255.0 * k;
                    o[c] = v.min(255.0) as u8;
                }
            }
        }
    }
}

/// 加色混合一个像素（越界忽略）。
fn add_px(data: &mut [u8], view: &Viewport, x: i32, y: i32, color: [u8; 3], k: f32) {
    if x < 0 || y < 0 || x >= view.w as i32 || y >= view.h as i32 {
        return;
    }
    let o = ((y as usize) * view.w + x as usize) * 4;
    let k = k.clamp(0.0, 1.0);
    for c in 0..3 {
        let base = data[o + c] as f32;
        let add = color[c] as f32 * k;
        let v = 255.0 - (255.0 - base) * (255.0 - add) / 255.0;
        data[o + c] = v.clamp(0.0, 255.0) as u8;
    }
}

/// 减色混合（小黑洞把格子压暗）。
fn sub_px(data: &mut [u8], view: &Viewport, x: i32, y: i32, keep: f32) {
    if x < 0 || y < 0 || x >= view.w as i32 || y >= view.h as i32 {
        return;
    }
    let o = ((y as usize) * view.w + x as usize) * 4;
    let k = keep.clamp(0.0, 1.0);
    for c in 0..3 {
        data[o + c] = (data[o + c] as f32 * k) as u8;
    }
}
