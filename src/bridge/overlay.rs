//! 练习场的像素画。地形、井水与电路读取实际世界，试算只画到纹理。
use super::{
    lab::{Cells, Side, LEFT_WELL_X, RIGHT_WELL_X, SAMPLES, WELL_TOP_Y},
    scene::{self, ReadGrid},
    LabRes,
};
use crate::{engine::Grid, render::Viewport, sprite::SpriteWorld};
pub const SCALE: usize = 8;

pub(super) struct Canvas<'a> {
    buf: &'a mut [u8],
    w: i32,
    h: i32,
}
impl Canvas<'_> {
    pub(super) fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        let [_, r, g, b] = c.to_be_bytes();
        let x0 = x.clamp(0, self.w);
        let x1 = (x + w).clamp(0, self.w);
        if x1 <= x0 {
            return;
        }
        for j in y.max(0)..(y + h).min(self.h) {
            let i = ((j * self.w + x0) * 4) as usize;
            for pixel in self.buf[i..i + ((x1 - x0) * 4) as usize].chunks_exact_mut(4) {
                pixel.copy_from_slice(&[r, g, b, 255]);
            }
        }
    }
    pub(super) fn box_line(&mut self, x: i32, y: i32, s: i32, c: u32) {
        for d in [0, s - 1] {
            self.rect(x + d, y, 1, s, c);
            self.rect(x, y + d, s, 1, c);
        }
    }
    fn sky(&mut self, t: f32) {
        for y in 0..self.h {
            let k = y.min(160) as u32;
            self.rect(
                0,
                y,
                self.w,
                1,
                0x09142e + (k / 8) * 0x10000 + (k / 3) * 256 + k / 3,
            );
        }
        for i in 1..131 {
            let x = i * 187 % self.w;
            let y = i * i * 13 % 145;
            self.rect(
                x,
                y,
                1,
                1,
                if (i as f32 + t).sin() > 0.6 {
                    0xd0fffb
                } else {
                    0x52819b
                },
            );
        }
        // 远月与横云
        for y in -22i32..=22 {
            let r = ((484 - y * y) as f32).sqrt() as i32;
            self.rect(
                392 - r,
                89 + y,
                2 * r + 1,
                1,
                if y < 6 { 0xffedc1 } else { 0xffd39d },
            );
        }
        for i in 0..11 {
            let x = (i * 193 + (t * 2.) as i32) % 570 - 50;
            let y = 73 + i * i % 43;
            self.rect(x, y, 30 + i * 2, 2, 0x416178);
            self.rect(x + 7, y - 2, 17, 2, 0x416178);
        }
        for (n, c) in [0x284762, 0x18334d, 0x10253c].into_iter().enumerate() {
            for x in (0..self.w).step_by(2) {
                let u = x as f32 * 0.028 + n as f32 * 1.9;
                let y = 131
                    + n as i32 * 17
                    + (18. * u.sin() + 8. * (u * 2.35).sin() + 3. * (u * 5.).sin()) as i32;
                self.rect(x, y, 2, self.h - y, c);
            }
        }
        // 两岸冷杉
        for i in 0..34 {
            let x = i * 139 % 512;
            if (166..355).contains(&x) {
                continue;
            }
            let h = 18 + (i * i * 7) % 40;
            for y in 0..h {
                let w = (y % 10 + y / 2) / 3;
                self.rect(
                    x - w,
                    160 - h + y,
                    w * 2 + 1,
                    1,
                    if i % 2 == 0 { 0x10253b } else { 0x0d2034 },
                );
            }
        }
    }
}

pub fn draw(
    buf: &mut [u8],
    view: &Viewport,
    res: &LabRes,
    grid: &Grid,
    sprites: &SpriteWorld,
    t: f32,
) {
    let (Some(l), Some(m)) = (&res.lab, res.mats) else {
        return;
    };
    let (w, h) = ((view.w * SCALE) as i32, (view.h * SCALE) as i32);
    if buf.len() != (w * h * 4) as usize {
        return;
    }
    let mut p = Canvas { buf, w, h };
    if res.editing {
        if let Some(s) = &res.studio {
            super::art::draw(&mut p, s, t);
        }
        return;
    }
    p.sky(t);
    let g = ReadGrid { grid };
    let (vx, vy) = (view.x as i32, view.y as i32);
    let pos = |(x, y): (i32, i32)| ((x - vx) * 8, (y - vy) * 8);
    let (ox, oy) = pos(l.params.origin);
    let flash = if (t * 5.).sin() > 0. {
        0xffdb7b
    } else {
        0xffad58
    };
    for j in 0..view.h as i32 {
        for i in 0..view.w as i32 {
            let cell = (i + vx, j + vy);
            let Some(id) = g.get(cell.0, cell.1) else {
                continue;
            };
            let (x, y) = (i * 8, j * 8);
            if id == m.stone {
                let rock = (ox + 8..ox + 104).contains(&x) && y < oy + 32;
                let n = (i * i * 13 + j * 17 + i * j) % 7;
                let tint = if rock {
                    0x675267 + n * 0x040302
                } else {
                    0x142237 + n * 0x020203
                };
                p.rect(x, y, 8, 8, tint as u32);
                p.rect(x + 1, y, 6, 1, if rock { 0xa57776 } else { 0x243952 });
                p.rect(
                    x + n,
                    y + 2 + n % 4,
                    2,
                    1,
                    if rock { 0x473952 } else { 0x101d30 },
                );
                if y == oy && !rock {
                    p.rect(x, y, 8, 2 + n % 3, 0x237476);
                    p.rect(x, y, 8, 1, 0x7ee6ba);
                    p.rect(x + n, y - n % 3, 1, 3, 0x54c595);
                }
            } else if id == m.ice {
                p.rect(x, y, 8, 8, 0x318cd2);
                p.rect(x, y, 7, 6, 0x73ddea);
                p.rect(x, y, 8, 2, 0xe3fffe);
                p.rect(x + 2, y + 3, 2, 2, 0xbffff9);
            } else if id == m.water {
                p.rect(x, y, 8, 8, 0x166ac7);
                p.rect(x + 1, y, 6, 8, 0x269aff);
                p.rect(x + 1, y, 6, 1, 0x89efff);
                p.rect(x + 2 + j % 3, y + 7 - (t * 8.) as i32 % 7, 2, 1, 0xb9faff);
            } else if id == m.wire || id == m.tail || id == m.spark {
                p.rect(x, y, 8, 8, 0x243a53);
                p.rect(x + 1, y + 1, 6, 6, 0x7693a3);
                p.rect(
                    x + 2,
                    y + 2,
                    4,
                    4,
                    if id == m.tail { 0xffac5a } else { 0x304258 },
                );
                if id == m.spark {
                    p.rect(x, y, 8, 8, 0xffc258);
                    p.rect(x + 1, y + 1, 6, 6, 0xfffee0);
                }
            }
        }
    }
    for x in [LEFT_WELL_X, RIGHT_WELL_X] {
        for i in 0..SAMPLES {
            p.box_line(ox + x * 8, oy + 8 * (WELL_TOP_Y + i), 8, 0x5293ad);
        }
    }
    let (x, y) = pos(l.clock.probe);
    p.box_line(x - 1, y - 1, 10, 0x8af3cb);
    if !l.clock.filled {
        let (x, y) = pos(l.clock.gap);
        p.box_line(x, y, 8, flash);
        p.rect(x + 3, y + 2, 2, 4, flash);
        p.rect(x + 2, y + 3, 4, 2, flash);
    }
    for side in Side::ALL {
        let enabled = side == Side::Left || l.mirror_installed;
        let active = (side == Side::Right) == l.q;
        let (u, v) = scene::seat_local(side);
        let (x, y) = (ox + 8 * u + 4, oy + 8 * v + 3);
        let c = if !enabled {
            0x718098
        } else if l.complete {
            0x76ffba
        } else if active {
            flash
        } else {
            0x86dbff
        };
        for dy in -7i32..=7 {
            let r = 7 - dy.abs();
            p.rect(x - r, y + dy, 2 * r + 1, 1, c);
            if r > 1 {
                p.rect(x - r + 2, y + dy, 2 * r - 3, 1, 0x12253c);
            }
        }
        if enabled {
            p.rect(x - 1, y - 1, 3, 3, c);
        }
        if !enabled {
            continue;
        }
        if l.k[side.index()] < SAMPLES {
            let (x, y) = pos(l.source(side));
            p.box_line(x, y, 8, c);
        }
        for k in 0..SAMPLES {
            let next = k == l.k[side.index()];
            if k < l.k[side.index()] && res.draft.is_none() {
                continue;
            }
            let Ok(cell) = l.target_at_height(side, k, res.draft.unwrap_or(l.h)) else {
                continue;
            };
            let (x, y) = pos(cell);
            let id = g.get(cell.0, cell.1);
            if id == Some(m.stone) {
                for d in 1..7 {
                    p.rect(x + d, y + d, 1, 1, 0xff896b);
                    p.rect(x + 7 - d, y + d, 1, 1, 0xff896b);
                }
            } else {
                let tint = if res.draft.is_some() {
                    0x58ffc8
                } else if next {
                    c
                } else {
                    0x6196b1
                };
                p.box_line(x, y, 8, tint);
                if next || res.draft.is_some() {
                    p.rect(x + 3, y + 3, 2, 2, tint);
                }
            }
        }
    }
    // 终点旗
    p.rect(ox + 156, oy - 42, 2, 42, 0x89a7af);
    for i in 0..16 {
        p.rect(
            ox + 158 + i,
            oy - 42 + i / 3,
            1,
            13 - 2 * i / 3,
            if res.crossed { 0x74ffb1 } else { 0xffb661 },
        );
    }
    // 图集锚点在碰撞盒底边中央。
    for s in sprites.insts.iter().filter(|s| s.alive) {
        let Some(d) = sprites.def(&s.def) else {
            continue;
        };
        let Some(a) = sprites.atlas(&d.atlas) else {
            continue;
        };
        let clip = a.clip_frames(if s.grounded { "idle" } else { "air" });
        let Some(&fi) = clip.get(s.frame).or(clip.last()) else {
            continue;
        };
        let Some(frame) = a.frames.get(fi) else {
            continue;
        };
        let x = ((s.x - view.x + (d.size.0 - a.w as f32) * 0.5) * 8.).round() as i32;
        let y = ((s.y - view.y + d.size.1 - a.h as f32) * 8.).round() as i32;
        for (i, px) in frame.rgba.chunks_exact(4).enumerate() {
            if px[3] == 0 {
                continue;
            }
            let col = if s.facing < 0 {
                a.w - 1 - i % a.w
            } else {
                i % a.w
            };
            p.rect(
                x + col as i32 * 8,
                y + (i / a.w) as i32 * 8,
                8,
                8,
                u32::from_be_bytes([0, px[0], px[1], px[2]]),
            );
        }
    }
}
