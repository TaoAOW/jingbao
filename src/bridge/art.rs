//! 工坊像素画，使用投影后的格子和预览结果，不修改库存。
use super::{
    editor::*,
    math::Vec2i as P,
    overlay::Canvas,
    studio::{pos, Act::*, Studio, KEYS},
};
const MINT: u32 = 0x65ffdb;
const GOLD: u32 = 0xffc36b;
const BLUE: u32 = 0x75c4ff;
const RED: u32 = 0xff746d;
const INK: u32 = 0x0a1427;

impl Canvas<'_> {
    fn dot(&mut self, x: i32, y: i32, c: u32) {
        self.rect(x, y, 1, 1, c)
    }
    fn diamond(&mut self, x: i32, y: i32, r: i32, c: u32) {
        for d in -r..=r {
            let w = r - d.abs();
            self.rect(x - w, y + d, w * 2 + 1, 1, c);
        }
    }
    fn line(&mut self, a: (i32, i32), b: (i32, i32), c: u32) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.abs().max(dy.abs()).max(1);
        for i in 0..=len {
            self.dot(a.0 + i * dx / len, a.1 + i * dy / len, c);
        }
    }
    fn plate(&mut self, x: i32, y: i32, w: i32, h: i32, edge: u32, fill: u32) {
        self.rect(x + 2, y, w - 4, h, edge);
        self.rect(x, y + 2, w, h - 4, edge);
        self.rect(x + 1, y + 1, w - 2, h - 2, fill);
    }
    fn grove(&mut self, t: f32, level: usize) {
        let (sky, back, near, moon) = [
            (0x122647, 0x285570, 0x13334c, 0xffe0a6),
            (0x271d48, 0x514171, 0x282748, 0xc0d8ff),
            (0x392045, 0x71405a, 0x38243e, 0xffc083),
        ][level];
        for y in 36..224 {
            let f = (y - 36).min(98) as u32;
            self.rect(6, y, 341, 1, sky + 0x010101 * (f / 6) + 0x100 * (f / 5));
        }
        for i in 1..154 {
            let x = 8 + i * 187 % 337;
            let y = 46 + i * i * 13 % 93;
            let blink = (i as f32 + t * 1.6).sin();
            if blink > 0.91 && i % 3 == 0 {
                self.diamond(x, y, 1, 0x598aa0)
            }
            self.dot(x, y, if blink > 0.45 { 0xffedd2 } else { 0x597992 });
        }
        let mx = [268, 167, 91][level];
        let my = [78, 77, 75][level];
        for r in [24i32, 21, 17] {
            for i in -r..=r {
                let w = ((r * r - i * i) as f32).sqrt() as i32;
                self.rect(
                    mx - w,
                    my + i,
                    2 * w + 1,
                    1,
                    if r == 17 {
                        moon
                    } else {
                        sky + if r == 24 { 0x101527 } else { 0x202837 }
                    },
                );
            }
        }
        for i in 0..8 {
            let x = 10 + (i * 61 + (t * 2.) as i32) % 277;
            let y = 72 + (i * i + level as i32 * 7) % 31;
            self.rect(x, y, 42, 1, back);
            self.rect(x + 9, y - 2, 19, 2, back);
        }
        for (n, c) in [back, near].into_iter().enumerate() {
            for x in (6..346).step_by(2) {
                let u = x as f32 * 0.036 + 2.1 * n as f32 + level as f32;
                let y = 110
                    + n as i32 * 18
                    + (11. * u.sin() + 7. * (2.7 * u).sin() + 4. * (5.2 * u).sin()) as i32;
                self.rect(x, y, 2, 224 - y, c);
            }
        }
        // 山脊上的远塔、檐角与松林。
        for (x, y) in [(55, 84), (77, 96), (293, 102)] {
            self.rect(x - 4, y, 9, 48, near);
            self.rect(x, y - 13, 1, 16, near);
            for i in 0..3 {
                let top = y + i * 9;
                for j in 0..5 {
                    let w = j * 2 + i;
                    self.rect(x - w, top + j, 2 * w + 1, 1, near);
                }
                self.rect(x - 2, top + 5, 1, 2, GOLD);
                self.rect(x + 2, top + 5, 1, 2, 0xc38d67);
            }
        }
        for i in 0..30 {
            let x = 18 + i * 109 % 314;
            if (107..238).contains(&x) {
                continue;
            }
            let h = 13 + i * i % 23;
            for j in 0..h {
                let n = (j % 7 + j / 2) / 3;
                self.rect(x - n, 141 - h + j, 2 * n + 1, 1, 0x0c2136);
            }
        }
    }
    fn terrain(&mut self, s: &Studio, t: f32) {
        let b = &s.b;
        let edge = [0x56d6b3, 0xa38bff, 0xe6956d][b.level];
        let shade = [0x17324b, 0x2b274d, 0x382a44][b.level];
        // 崖壁向画幅外延伸，最外侧的岩层只作背景。
        for x in [-X, X] {
            let side = if x < 0 { 6 } else { 325 };
            for j in -Y..=Y {
                if b.at(P::new(x, j)) == Some(b.mats.stone) {
                    let top = pos(P::new(x, j)).1 - 6;
                    self.rect(side, top, 22, 13, shade);
                    if b.at(P::new(x, j - 1)) != Some(b.mats.stone) {
                        self.rect(side, top, 22, 1, edge);
                    }
                    self.rect(side, top + 12, 22, 1, INK);
                }
            }
        }
        for x in -X..=X {
            if b.at(P::new(x, Y)) == Some(b.mats.stone) {
                self.rect(pos(P::new(x, Y)).0 - 6, 216, 12, 5, shade);
            }
        }
        for j in -Y..=Y {
            for i in -X..=X {
                let v = P::new(i, j);
                let (x, y) = pos(v);
                if b.at(v) == Some(b.mats.stone) {
                    let q = (i * i * 13 + j * 17 + i * j).rem_euclid(7);
                    let tint = shade + q as u32 * 0x020203;
                    self.rect(x - 6, y - 6, 13, 13, INK);
                    self.rect(x - 6, y - 6, 12, 12, tint);
                    self.rect(x - 5, y - 5, 10, 1, tint + 0x111827);
                    self.rect(x - 5, y + 3, 9, 2, shade);
                    self.rect(x - 4 + q, y - 2 + q % 4, 3, 1, INK);
                    if b.at(P::new(i, j - 1)) != Some(b.mats.stone) {
                        self.rect(x - 6, y - 6, 13, 3, 0x255664);
                        self.rect(x - 6, y - 6, 13, 1, edge);
                        self.rect(x - 5 + q, y - 5, 2, q + 1, 0x39848a);
                        self.rect(x + 2, y - 7 - q % 3, 1, 2 + q % 3, edge);
                        if q == 1 {
                            self.diamond(x + 1, y - 10, 2, GOLD);
                        }
                    }
                    if q == 4 && j >= 2 {
                        self.diamond(x, y, 2, 0x3c6390);
                        self.dot(x, y, edge);
                    }
                } else {
                    if j >= -3 || i.abs() < 5 {
                        self.dot(x - 6, y - 6, 0x648295);
                    }
                    if b.at(v) == Some(b.mats.ice) {
                        self.rect(x - 6, y - 6, 13, 13, 0x157dba);
                        self.rect(x - 5, y - 5, 11, 10, 0x63daea);
                        self.rect(x - 5, y - 5, 11, 2, 0xe2ffff);
                        self.line((x - 4, y + 2), (x, y - 2), 0xbaffff);
                        self.line((x, y + 3), (x + 3, y), 0xa0faff);
                    }
                }
                if b.goal(v) {
                    self.box_line(x - 6, y - 6, 13, 0x865337);
                    self.box_line(x - 5, y - 5, 11, GOLD);
                    if b.at(v) != Some(b.mats.ice) {
                        self.diamond(x, y, 2, GOLD);
                    }
                }
            }
        }
        let glow = if (t * 4.).sin() > 0. { 0xffffff } else { MINT };
        if let Some(Anchor(v)) = s.hover {
            let (x, y) = pos(v);
            self.box_line(x - 6, y - 6, 13, 0xa3bccc);
        }
        let drops = b.preview();
        let within = |p: P| p.x.abs() <= X && p.y.abs() <= Y;
        if b.running && !s.inspect {
            // 出手前显示本拍的运动轨迹。画面读固定步进度，不影响结算。
            if let Some(i) = (b.cursor..N).find(|&i| b.water(i)) {
                let d = drops[i];
                if within(d.to) {
                    let (tx, ty) = pos(d.to);
                    let col = if d.mark.bad() { RED } else { MINT };
                    for j in 0..=12 {
                        let u = ((b.ticks as f32 + 1.) * 0.1 - j as f32 * 0.019).max(0.);
                        let x = (330. + (tx - 330) as f32 * u) as i32;
                        let y = (136. + (ty - 136) as f32 * u - 95. * u * (1. - u)) as i32;
                        self.diamond(x, y, if j == 0 { 2 } else { 0 }, col);
                    }
                }
            }
        }
        if b.score() == N {
            for i in 0..28 {
                let (x, y) = pos(drops[i % N].to);
                let phase = (t * 0.63 + i as f32 * 0.37).fract();
                let dx = (i * 11 % 23) as i32 - 11;
                if y > 51 + (phase * 38.) as i32 {
                    self.diamond(
                        x + dx,
                        y - (phase * 38.) as i32,
                        if phase < 0.12 { 1 } else { 0 },
                        if i % 3 == 0 { GOLD } else { MINT },
                    );
                }
            }
        }
        if s.inspect {
            for i in 0..N {
                let a = b.world(b.pattern.trace(i, s.sel));
                let d = b.world(b.pattern.trace(i, s.sel + 1));
                if within(a) {
                    let (x, y) = pos(a);
                    self.box_line(x - 4, y - 4, 9, 0xcb94ff);
                }
                if within(d) {
                    let (x, y) = pos(d);
                    self.diamond(x, y, 3, MINT);
                }
                if i == s.probe && within(a) && within(d) {
                    self.line(pos(a), pos(d), GOLD);
                }
            }
        } else {
            for (i, d) in drops.iter().enumerate() {
                let (x, y) = pos(P::new(d.to.x.clamp(-X, X), d.to.y.clamp(-Y, Y)));
                if d.mark == Mark::Spent {
                    continue;
                }
                if d.mark.bad() {
                    self.rect(x - 4, y - 4, 9, 9, 0x622f42);
                    for n in -3..=3 {
                        self.rect(x + n, y + n, 2, 1, RED);
                        self.rect(x + n, y - n, 2, 1, RED);
                    }
                } else {
                    let ok = d.mark == Mark::Hit;
                    let col = if ok { MINT } else { BLUE };
                    self.rect(x - 4, y - 4, 9, 9, if ok { 0x176761 } else { 0x244c79 });
                    self.box_line(x - 4, y - 4, 9, col);
                    self.diamond(x, y, if i == s.probe { 2 } else { 1 }, col);
                }
            }
        }
        let (x, y) = pos(b.anchor);
        for (axis, c) in [(P::new(1, 0), GOLD), (P::new(0, 1), 0xda98ff)] {
            let at = b.world(axis);
            if within(at) {
                let end = pos(at);
                self.line((x, y), end, c);
                self.diamond(end.0, end.1, 1, c);
            }
        }
        self.diamond(x, y, 3, INK);
        self.diamond(x, y, 2, GOLD);
        self.dot(x, y, INK);
        let target = drops[s.probe].to;
        if within(target) {
            let (x, y) = pos(target);
            for dx in [-1, 1] {
                for dy in [-1, 1] {
                    self.line((x + 7 * dx, y + 7 * dy), (x + 4 * dx, y + 7 * dy), glow);
                    self.line((x + 7 * dx, y + 7 * dy), (x + 7 * dx, y + 4 * dy), glow);
                }
            }
        }
        if let Some((i, mark)) = b.last {
            let f = (s.now - s.pulse) * 4.;
            let (x, y) = pos(drops[i].to);
            if f < 1. && within(drops[i].to) {
                for j in 0..8 {
                    let theta = j as f32 * 0.7854;
                    self.diamond(
                        x + ((5. + 12. * f) * theta.cos()) as i32,
                        y + ((5. + 12. * f) * theta.sin()) as i32,
                        1,
                        if mark.bad() { RED } else { MINT },
                    );
                }
            }
        }
    }
}

pub fn draw(p: &mut Canvas, s: &Studio, t: f32) {
    p.rect(0, 0, 512, 336, INK);
    p.grove(t, s.b.level);
    p.terrain(s, t);
    p.rect(6, 32, 341, 14, 0x142239);
    p.rect(6, 221, 341, 2, 0x254059);
    p.rect(0, 0, 512, 32, 0x101d32);
    p.rect(0, 31, 512, 1, 0x36516a);
    for (r, c) in [
        (12, 0x183e53),
        (9, MINT),
        (7, 0x153455),
        (4, GOLD),
        (2, 0xfff4c8),
    ] {
        p.diamond(18, 16, r, c);
    }
    p.plate(352, 33, 154, 190, 0x36516a, 0x111f35);
    p.rect(360, 56, 139, 1, 0x283f59);
    p.rect(360, 139, 139, 1, 0x283f59);
    p.rect(360, 182, 139, 1, 0x283f59);
    for i in 0..N {
        let x = 362 + i as i32 * 17;
        p.plate(
            x,
            201,
            14,
            14,
            if s.probe == i {
                GOLD
            } else if s.hover == Some(Inspect(i)) {
                MINT
            } else {
                0x396281
            },
            INK,
        );
        if s.b.water(i) {
            p.diamond(x + 6, 207, 4, BLUE);
            p.rect(x + 5, 204, 2, 3, 0xd8ffff);
        } else {
            p.rect(x + 3, 207, 8, 2, 0x345169)
        }
    }
    p.rect(0, 225, 512, 111, 0x0d192c);
    p.rect(0, 295, 512, 1, 0x243d57);
    for k in KEYS {
        let a = k.action;
        let (x, y, w, h) = (k.x, k.y, k.w, k.h);
        let hot = s.hover == Some(a);
        let active = match a {
            Select(i) => i == s.sel,
            Map(i) => s.b.level == i,
            Hint => s.hint,
            Run => true,
            _ => false,
        };
        let (edge, fill) = if hot {
            (GOLD, 0x365071)
        } else if a == Run {
            (MINT, 0x126963)
        } else if active {
            (MINT, 0x164552)
        } else {
            (0x304b68, 0x182c45)
        };
        p.plate(x, y, w, h, edge, fill);
        if let Map(i) = a {
            if s.cleared[i] {
                p.rect(x + 4, y + h - 2, w - 8, 2, GOLD);
            }
        }
        if let Select(i) = a {
            let cx = x + w / 2;
            let cy = y + 8;
            let c = if s.b.pattern.values[s.b.pattern.order[i]] != 0 {
                GOLD
            } else {
                BLUE
            };
            match s.b.pattern.order[i] {
                0 => {
                    p.box_line(cx - 4, cy - 4, 8, c);
                    p.rect(cx - 6, cy - 1, 6, 2, fill);
                    p.diamond(cx - 4, cy - 1, 2, c);
                }
                1 => {
                    p.line((cx - 6, cy), (cx + 6, cy), c);
                    p.line((cx + 3, cy - 3), (cx + 6, cy), c);
                    p.line((cx + 3, cy + 3), (cx + 6, cy), c);
                }
                2 => {
                    p.rect(cx, cy - 4, 1, 9, c);
                    for d in [-1, 1] {
                        p.line((cx + d * 3, cy - 3), (cx + d * 6, cy), c);
                        p.line((cx + d * 3, cy + 3), (cx + d * 6, cy), c);
                    }
                }
                3 => {
                    for i in 0..3 {
                        p.rect(cx - 7 + i * 3, cy + 3 - i * 3, 8, 2, c);
                    }
                }
                4 => {
                    p.rect(cx - 6, cy + 3, 13, 1, c);
                    for i in -1..=1 {
                        p.diamond(cx + 5 * i, cy - 3, 1, c);
                        p.rect(cx + 5 * i, cy, 1, 2, c);
                    }
                }
                _ => {
                    for i in -7..=7 {
                        p.rect(cx + i, cy - 3 + i * i / 8, 1, 2, c);
                    }
                }
            }
            if s.dragging == Some(i) {
                p.rect(x + 2, y + h - 3, w - 4, 2, GOLD);
            }
        }
        if a == Shape {
            for i in 0..N {
                let v = s.b.pattern.sample(i);
                p.rect(x + 20 + v.x * 3, y + 2 + v.y * 2, 2, 2, GOLD);
            }
        }
    }
}
