//! 术式蓝图只有形状和运算。安装面、地形、库存和执行光标均属于试验场。
use super::{
    lab::{Cells, MatSet, MemGrid},
    math::{self, Affine2i as Mat, Vec2i as P},
};
use crate::engine::ID_VOID;

pub const N: usize = 8;
pub const X: i32 = 11;
pub const Y: i32 = 6;
pub const LEVELS: [&str; 3] = ["月泉断桥", "风井冰梯", "斜壁栈道"];
pub const BASES: [&str; 6] = ["东向", "北向", "西向", "南向", "西北斜", "东北斜"];
pub const SHAPES: [&str; 3] = ["折枝", "直线", "双列"];
pub const KINDS: [&str; 6] = ["旋转", "平移", "镜像", "剪切", "投影", "拱线"];
const TAGS: [&str; 6] = ["turn", "move", "mirror", "shear", "project", "arch"];
const START: [P; 3] = [P::new(-3, 1), P::new(1, 3), P::new(3, 4)];
// 关卡目标独立于变换实现，避免公式算错后关卡仍能自证正确。
const GOALS: [[(i32, i32); N]; 3] = [
    [
        (-3, 1),
        (-2, 0),
        (-1, 0),
        (0, 0),
        (1, 0),
        (2, 1),
        (2, 0),
        (2, -1),
    ],
    [
        (1, 3),
        (0, 2),
        (0, 1),
        (0, 0),
        (0, -1),
        (1, -2),
        (0, -2),
        (-1, -2),
    ],
    [
        (3, 4),
        (2, 2),
        (1, 1),
        (0, 0),
        (-1, -1),
        (-2, -1),
        (-2, -2),
        (-2, -3),
    ],
];

fn turn(n: i32) -> Mat {
    match n.rem_euclid(4) {
        1 => Mat::new(0, 1, -1, 0, 0, 0),
        2 => Mat::new(-1, 0, 0, -1, 0, 0),
        3 => Mat::new(0, -1, 1, 0, 0, 0),
        _ => Mat::IDENTITY,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pattern {
    pub shape: usize,
    pub order: [usize; 6],
    pub values: [i32; 6],
}
impl Default for Pattern {
    fn default() -> Self {
        Self {
            shape: 0,
            order: [0, 1, 2, 3, 4, 5],
            values: [0; 6],
        }
    }
}
impl Pattern {
    pub fn sample(&self, k: usize) -> P {
        let k = k as i32;
        match self.shape {
            1 => P::new(0, k),
            2 => P::new(k / 4, k % 4),
            _ => P::new((k - 5).max(0), k.min(5)),
        }
    }
    fn card(&self, kind: usize) -> Mat {
        let v = self.values[kind];
        match kind {
            0 => turn(v),
            1 => Mat::translate(v, 0),
            2 if v == 1 => Mat::new(-1, 0, 0, 1, 0, 0),
            3 => Mat::new(1, v, 0, 1, 0, 0),
            4 if v == 1 => Mat::new(1, 0, 0, 0, 0, 0),
            _ => Mat::IDENTITY,
        }
    }
    pub fn selected_matrix(&self, i: usize) -> Mat {
        self.card(self.order[i])
    }
    pub fn matrix(&self, n: usize) -> Mat {
        let mut a = Mat::IDENTITY;
        for &kind in &self.order[..n.min(5)] {
            a = self.card(kind).compose(&a).expect("有界整数变换");
        }
        a
    }
    pub fn trace(&self, k: usize, n: usize) -> P {
        let p = self.matrix(n).apply(self.sample(k)).unwrap();
        if n >= 6 && (0..=5).contains(&p.x) {
            math::arch_target(0, 5, self.values[5], p).unwrap()
        } else {
            p
        }
    }
    pub fn change(&mut self, i: usize, d: i32) {
        let kind = self.order[i];
        let (a, b) = bounds(kind);
        let v = &mut self.values[kind];
        *v = (*v + d - a).rem_euclid(b - a + 1) + a;
    }
    pub fn reorder(&mut self, i: usize, j: usize) {
        // 拱线是非线性步骤，恒在仿射链之后。
        if i.max(j) >= 5 {
            return;
        }
        if i < j {
            self.order[i..=j].rotate_left(1)
        }
        if i > j {
            self.order[j..=i].rotate_right(1)
        }
    }
    pub fn encode(&self) -> String {
        let mut data = format!("JINGBAO 1 {}\n", self.shape);
        for &kind in &self.order {
            data += &format!("{} {}\n", TAGS[kind], self.values[kind]);
        }
        data
    }
    pub fn parse(text: &str) -> Option<Self> {
        let mut data = text.split_whitespace();
        if data.next()? != "JINGBAO" || data.next()? != "1" {
            return None;
        }
        let mut p = Self {
            shape: data.next()?.parse().ok()?,
            ..Self::default()
        };
        if p.shape >= SHAPES.len() {
            return None;
        }
        let mut seen = [false; 6];
        for i in 0..6 {
            let name = data.next()?;
            let j = TAGS.iter().position(|t| *t == name)?;
            let val = data.next()?.parse().ok()?;
            let (lo, hi) = bounds(j);
            if seen[j] || !(lo..=hi).contains(&val) || (j == 5) != (i == 5) {
                return None;
            }
            seen[j] = true;
            p.order[i] = j;
            p.values[j] = val;
        }
        data.next().is_none().then_some(p)
    }
}
fn bounds(kind: usize) -> (i32, i32) {
    match kind {
        0 | 5 => (0, 3),
        1 => (-6, 6),
        3 => (-2, 2),
        _ => (0, 1),
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Mark {
    Free,
    Hit,
    Outside,
    Blocked,
    Overlap,
    Spent,
}
impl Mark {
    pub fn bad(self) -> bool {
        matches!(self, Self::Blocked | Self::Outside | Self::Overlap)
    }
    pub fn text(self) -> &'static str {
        match self {
            Self::Free => "偏离槽位",
            Self::Hit => "对准",
            Self::Outside => "越界",
            Self::Blocked => "岩石占位",
            Self::Overlap => "落点重合",
            Self::Spent => "已冻结",
        }
    }
}
#[derive(Copy, Clone)]
pub struct Drop {
    pub to: P,
    pub mark: Mark,
}
pub struct Board {
    pub level: usize,
    pub basis: usize,
    pub anchor: P,
    pub pattern: Pattern,
    pub mats: MatSet,
    grid: MemGrid,
    pub placed: [Option<P>; N],
    pub cold: usize,
    pub running: bool,
    pub cursor: usize,
    pub ticks: u32,
    pub last: Option<(usize, Mark)>,
}
impl Board {
    pub fn new(m: MatSet) -> Self {
        let mut b = Self {
            level: 0,
            basis: 0,
            anchor: START[0],
            pattern: Pattern::default(),
            mats: m,
            grid: MemGrid::new(2 * X + 1 + N as i32, 2 * Y + 1),
            placed: [None; N],
            cold: N,
            running: false,
            cursor: 0,
            ticks: 0,
            last: None,
        };
        b.retry();
        b
    }
    pub fn map(&mut self, level: usize) {
        self.level = level;
        self.anchor = START[level];
        self.basis = 0;
        self.retry();
    }
    pub fn retry(&mut self) {
        self.placed = [None; N];
        self.cold = N;
        self.running = false;
        self.cursor = 0;
        self.ticks = 0;
        self.last = None;
        self.grid.cells.fill(ID_VOID);
        for x in -X..=X {
            for y in -Y..=Y {
                let stone = match self.level {
                    0 => (x <= -4 || x >= 3) && y >= 1 || (x.abs() <= 1 && y >= 2),
                    1 => (x.abs() >= 3 && y >= -4) || y >= 4 || (x == 2 && y <= -1),
                    _ => y >= 5 || (x <= -3 && y >= -3) || (x >= -2 && x <= 2 && y >= x + 3),
                };
                if stone {
                    self.grid.set(x + X, y + Y, self.mats.stone)
                }
            }
        }
        for k in 0..N {
            self.grid.set(2 * X + 1 + k as i32, 0, self.mats.water);
        }
    }
    pub fn basis_matrix(&self) -> Mat {
        match self.basis {
            4 => Mat::new(-1, 0, -1, 1, 0, 0),
            5 => Mat::new(1, 0, -1, 1, 0, 0),
            i => turn(i as i32),
        }
    }
    pub fn world(&self, local: P) -> P {
        let p = self.basis_matrix().apply(local).unwrap();
        P::new(self.anchor.x + p.x, self.anchor.y + p.y)
    }
    pub fn goal(&self, p: P) -> bool {
        GOALS[self.level].contains(&(p.x, p.y))
    }
    pub fn at(&self, p: P) -> Option<u16> {
        if p.x.abs() > X || p.y.abs() > Y {
            return None;
        }
        self.grid.get(p.x + X, p.y + Y)
    }
    pub fn water(&self, k: usize) -> bool {
        self.grid.get(2 * X + 1 + k as i32, 0) == Some(self.mats.water)
    }
    pub fn score(&self) -> usize {
        GOALS[self.level]
            .iter()
            .filter(|&&(x, y)| self.at(P::new(x, y)) == Some(self.mats.ice))
            .count()
    }
    pub fn preview(&self) -> [Drop; N] {
        let mut out = [Drop {
            to: P::default(),
            mark: Mark::Outside,
        }; N];
        for k in 0..N {
            let to = self.placed[k].unwrap_or_else(|| self.world(self.pattern.trace(k, 6)));
            let mark = if self.placed[k].is_some() {
                Mark::Spent
            } else if self.at(to).is_none() {
                Mark::Outside
            } else if self.at(to) == Some(self.mats.stone) {
                Mark::Blocked
            } else if self.at(to) != Some(ID_VOID) || out[..k].iter().any(|d| d.to == to) {
                Mark::Overlap
            } else if self.goal(to) {
                Mark::Hit
            } else {
                Mark::Free
            };
            out[k] = Drop { to, mark };
        }
        out
    }
    // 一拍只取一滴。相同目标按源编号排序，后续水滴留在原槽。
    pub fn step(&mut self) -> bool {
        let Some(k) = (self.cursor..N).find(|&i| self.water(i)) else {
            self.running = false;
            self.cursor = 0;
            return false;
        };
        let d = self.preview()[k];
        self.last = Some((k, d.mark));
        let ok = matches!(d.mark, Mark::Hit | Mark::Free) && self.cold > 0;
        if ok {
            self.grid.set(2 * X + 1 + k as i32, 0, ID_VOID);
            self.grid.set(d.to.x + X, d.to.y + Y, self.mats.ice);
            self.cold -= 1;
            self.placed[k] = Some(d.to);
        }
        self.cursor = k + 1;
        if self.cursor == N || self.cold == 0 || !(self.cursor..N).any(|i| self.water(i)) {
            self.cursor = 0;
            self.running = false;
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn board() -> Board {
        Board::new(MatSet {
            water: 1,
            ice: 2,
            stone: 3,
            wire: 4,
            spark: 5,
            tail: 6,
        })
    }
    #[test]
    fn one_stamp_three_surfaces() {
        let mut b = board();
        let p = Pattern::parse(include_str!("../../blueprints/moon.rune")).unwrap();
        for (level, basis) in [0, 1, 4].into_iter().enumerate() {
            b.map(level);
            b.basis = basis;
            b.pattern = p;
            assert!(b.preview().iter().all(|d| d.mark == Mark::Hit));
            for k in 0..N {
                assert!(b.step());
                assert_eq!(b.score(), k + 1);
            }
            assert_eq!(b.cold, 0);
            assert_eq!(b.pattern, p);
        }
    }
    #[test]
    fn order_matters_and_arch_stays_last() {
        let mut p = Pattern::default();
        p.values = [1, 2, 0, 0, 0, 0];
        assert_eq!(p.trace(0, 6), P::new(2, 0));
        p.reorder(0, 1);
        assert_eq!(p.trace(0, 6), P::new(0, -2));
        p.reorder(5, 1);
        assert_eq!(p.order[5], 5);
        assert_eq!(Pattern::parse(&p.encode()), Some(p));
    }
    #[test]
    fn projection_preserves_losers_and_retry_keeps_design() {
        let mut b = board();
        b.pattern.values[4] = 1;
        let d = b.preview();
        assert_eq!(d[1].mark, Mark::Overlap);
        assert_eq!(b.pattern.matrix(5).det(), 0);
        assert!(b.step());
        assert!(!b.step());
        assert!(b.water(1));
        assert_eq!(b.cold, N - 1);
        let p = b.pattern.encode();
        b.retry();
        assert_eq!(b.pattern.encode(), p);
        assert_eq!(b.cold, N);
    }
    #[test]
    fn no_spend_outside_or_in_rock() {
        let mut b = board();
        for a in [P::new(0, 4), P::new(0, 8)] {
            b.retry();
            b.anchor = a;
            assert!(!b.step());
            assert!(b.water(0));
            assert_eq!(b.cold, N);
        }
    }
    #[test]
    fn corrupt_blueprint_rejected() {
        let s = Pattern::default().encode();
        for bad in [
            s.replace("arch", "move"),
            s.replace("move 0", "move 999"),
            s.replace("turn", "fan"),
            s.replace("JINGBAO 1", "JINGBAO 2"),
            s + "water 8",
        ] {
            assert!(Pattern::parse(&bad).is_none());
        }
    }
}
