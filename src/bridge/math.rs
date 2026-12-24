//! 织桥的解析几何：整数仿射、拱形修正、面板坐标。
//!
//! 这一层**不认识世界、井、角色和 UI**（任务书第 4 节的边界）。
//! 它只做一件事：把「局部样本点」经变换序列变成「桥面坐标」。所有输入输出
//! 都是格索引整数，浮点只出现在最后取屏幕位置那一层。
//!
//! 约定（任务书 2.1）：列向量，先变换 A 再变换 B 得 `B A`。

use std::fmt;

/// 格索引向量。x 向右、y 向下。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Vec2i {
    pub x: i32,
    pub y: i32,
}

impl Vec2i {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

impl fmt::Display for Vec2i {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({},{})", self.x, self.y)
    }
}

/// 整数仿射：`p' = A p + t`，`A = [[a, b], [c, d]]`。
///
/// 用 `i64` 做中间量并检查溢出（任务书 4：「取矩阵积和曲线分子时用足够宽的
/// 有符号整数并检查溢出」）。`apply` 返回 `Option`，溢出就是 `None`，
/// 让调用方决定这是「参数错误」还是「越界」。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Affine2i {
    pub a: i32,
    pub b: i32,
    pub c: i32,
    pub d: i32,
    pub tx: i32,
    pub ty: i32,
}

impl Affine2i {
    pub const IDENTITY: Self = Self {
        a: 1,
        b: 0,
        c: 0,
        d: 1,
        tx: 0,
        ty: 0,
    };

    pub const fn new(a: i32, b: i32, c: i32, d: i32, tx: i32, ty: i32) -> Self {
        Self { a, b, c, d, tx, ty }
    }

    /// 纯平移。
    pub const fn translate(tx: i32, ty: i32) -> Self {
        Self {
            a: 1,
            b: 0,
            c: 0,
            d: 1,
            tx,
            ty,
        }
    }

    /// 线性部分作用在点上（不含平移）。
    pub fn linear(&self, p: Vec2i) -> Option<Vec2i> {
        let x = self.a as i64 * p.x as i64 + self.b as i64 * p.y as i64;
        let y = self.c as i64 * p.x as i64 + self.d as i64 * p.y as i64;
        to_vec2i(x, y)
    }

    /// `p' = A p + t`。
    pub fn apply(&self, p: Vec2i) -> Option<Vec2i> {
        let x = self.a as i64 * p.x as i64 + self.b as i64 * p.y as i64 + self.tx as i64;
        let y = self.c as i64 * p.x as i64 + self.d as i64 * p.y as i64 + self.ty as i64;
        to_vec2i(x, y)
    }

    /// `self` 作用在 `other` 的结果上：`(self ∘ other)(p) = self(other(p))`。
    ///
    /// 任务书说「先做 A 再做 B 得到 BA」，所以「依次应用 `[A, B]`」应该写成
    /// `B.compose(A)`。重载方向搞反是本项目里最容易犯又最难发现的错误，
    /// 所以只在测试里用 `compose_seq` 明写一次。
    pub fn compose(&self, other: &Self) -> Option<Self> {
        let a = self.a as i64 * other.a as i64 + self.b as i64 * other.c as i64;
        let b = self.a as i64 * other.b as i64 + self.b as i64 * other.d as i64;
        let c = self.c as i64 * other.a as i64 + self.d as i64 * other.c as i64;
        let d = self.c as i64 * other.b as i64 + self.d as i64 * other.d as i64;
        let tx = self.a as i64 * other.tx as i64 + self.b as i64 * other.ty as i64 + self.tx as i64;
        let ty = self.c as i64 * other.tx as i64 + self.d as i64 * other.ty as i64 + self.ty as i64;
        Some(Self {
            a: i32::try_from(a).ok()?,
            b: i32::try_from(b).ok()?,
            c: i32::try_from(c).ok()?,
            d: i32::try_from(d).ok()?,
            tx: i32::try_from(tx).ok()?,
            ty: i32::try_from(ty).ok()?,
        })
    }

    /// 线性部分的行列式。`|det| = 1` 才是整格可逆的（任务书「代数具有后果」）。
    pub fn det(&self) -> i64 {
        self.a as i64 * self.d as i64 - self.b as i64 * self.c as i64
    }

    /// 按顺序应用一串变换：`seq([A, B])(p) = B(A(p))`。
    pub fn compose_seq(seq: &[Self]) -> Option<Self> {
        let mut acc = Self::IDENTITY;
        for m in seq {
            acc = m.compose(&acc)?;
        }
        Some(acc)
    }
}

fn to_vec2i(x: i64, y: i64) -> Option<Vec2i> {
    Some(Vec2i::new(i32::try_from(x).ok()?, i32::try_from(y).ok()?))
}

// ---------------------------------------------------------------------------
// 本关的两张卡（任务书 2.1）
// ---------------------------------------------------------------------------

/// 基础卡：四分之一转 + 平移到左桥头。
///
/// `R = [[0, 1], [-1, 0]]`，`T = (1, 0)`：`L = Rp + T`。
pub const CARD_BASE: Affine2i = Affine2i::new(0, 1, -1, 0, 1, 0);

/// 镜像卡：关于 x = 6.5 的左右镜像，`B = (13, 0)`。
///
/// `M = [[-1, 0], [0, 1]]`：`D = M(Rp + T) + B`。
pub const CARD_MIRROR: Affine2i = Affine2i::new(-1, 0, 0, 1, 13, 0);

/// 左侧平面点：`L = R p + T`。
pub fn plane_left(p: Vec2i) -> Option<Vec2i> {
    CARD_BASE.apply(p)
}

/// 右侧平面点：`D = M (R p + T) + B`。**复用左侧变换**，不复制任何库存/进度。
pub fn plane_right(p: Vec2i) -> Option<Vec2i> {
    let l = plane_left(p)?;
    CARD_MIRROR.apply(l)
}

/// 按侧别取平面点。`side` 为 true 表示右岸。
pub fn plane_point(p: Vec2i, right: bool) -> Option<Vec2i> {
    if right {
        plane_right(p)
    } else {
        plane_left(p)
    }
}

// ---------------------------------------------------------------------------
// 拱形修正（任务书 2.2）
// ---------------------------------------------------------------------------

/// 拱形参数错误。**不是**「落点被占」，是「参数本身不成立」。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchError {
    /// 端点顺序反了或重合：`b <= a`。
    BadSpan,
    /// 查询的 x 不在 `[a, b]` 内。
    OutsideSpan,
    /// 中间量溢出。
    Overflow,
}

impl fmt::Display for ArchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArchError::BadSpan => write!(f, "拱形端点无效（要求 b > a）"),
            ArchError::OutsideSpan => write!(f, "x 不在拱形区间内"),
            ArchError::Overflow => write!(f, "拱形计算溢出"),
        }
    }
}

/// 通用拱形：端点 `a`、`b` 固定，顶点高 `h`，返回 `x` 处的抬升量。
///
/// ```text
/// rise = (4·h·(x−a)·(b−x) + (b−a)²/2) div (b−a)²
/// ```
///
/// **整数除法**，且是「加半个分母后向下取整」。两端点处分子为 0，抬升恰好为 0。
/// 用整数而不是浮点，是因为同一份曲线要在 Rust、Python、验收 JSON 三处
/// 得到逐格一致的结果（任务书：「避免语言之间的浮点舍入差异」）。
pub fn arch_rise(a: i32, b: i32, h: i32, x: i32) -> Result<i32, ArchError> {
    if b <= a {
        return Err(ArchError::BadSpan);
    }
    if x < a || x > b {
        return Err(ArchError::OutsideSpan);
    }
    let span = (b - a) as i64;
    let den = span * span;
    let u = (x - a) as i64;
    let v = (b - x) as i64;
    let num = 4 * (h as i64) * u * v;
    let rise = (num + den / 2).div_euclid(den);
    i32::try_from(rise).map_err(|_| ArchError::Overflow)
}

/// 平面点经拱形修正后的候选格：`target = (x, y − rise)`。
pub fn arch_target(a: i32, b: i32, h: i32, p: Vec2i) -> Result<Vec2i, ArchError> {
    let rise = arch_rise(a, b, h, p.x)?;
    let y = p
        .y
        .checked_sub(rise)
        .ok_or(ArchError::Overflow)?;
    Ok(Vec2i::new(p.x, y))
}

/// 本关默认桥面候选区间 `[1, 12]`。
pub const BRIDGE_SPAN: (i32, i32) = (1, 12);

/// 本关默认拱形：在 `[1, 12]` 上按 `h` 抬升。
pub fn bridge_target(h: i32, p: Vec2i) -> Result<Vec2i, ArchError> {
    arch_target(BRIDGE_SPAN.0, BRIDGE_SPAN.1, h, p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn affine_checks_match_acceptance_data() {
        // docs/bridge-cases.json 的 affine_checks
        let cases = [
            (Vec2i::new(0, 0), Vec2i::new(1, 0), Vec2i::new(12, 0)),
            (Vec2i::new(2, 3), Vec2i::new(4, -2), Vec2i::new(9, -2)),
            (Vec2i::new(-3, 0), Vec2i::new(1, 3), Vec2i::new(12, 3)),
        ];
        for (p, l, r) in cases {
            assert_eq!(plane_left(p), Some(l), "左侧变换 p={p}");
            assert_eq!(plane_right(p), Some(r), "右侧变换 p={p}");
        }
    }

    #[test]
    fn cards_have_unit_determinant() {
        assert_eq!(CARD_BASE.det(), 1);
        assert_eq!(CARD_MIRROR.det(), -1);
        assert_eq!(CARD_BASE.compose(&CARD_MIRROR).unwrap().det(), -1);
    }

    /// 「先做 A 再做 B 得到 BA」：点 (1,0) 先右移 2 再逆时针转 90°，
    /// 在 y 向下的屏幕里落在 (0,−3)；调换次序得到 (2,−1)。任务书原文。
    #[test]
    fn compose_order_matters() {
        let shift = Affine2i::translate(2, 0);
        // 屏幕 y 向下，数学逆时针 90°： (x, y) ↦ (y, −x)
        let rot = Affine2i::new(0, 1, -1, 0, 0, 0);
        let p = Vec2i::new(1, 0);

        let shift_then_rot = rot.compose(&shift).unwrap();
        assert_eq!(shift_then_rot.apply(p), Some(Vec2i::new(0, -3)));

        let rot_then_shift = shift.compose(&rot).unwrap();
        assert_eq!(rot_then_shift.apply(p), Some(Vec2i::new(2, -1)));
    }

    #[test]
    fn arch_rows_match_acceptance_data() {
        // 任务书 2.2 的表格：h=0..3，从 x=1 到 12 的 y 序列
        let expect: [[i32; 12]; 4] = [
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            [0, 0, -1, -1, -1, -1, -1, -1, -1, -1, 0, 0],
            [0, -1, -1, -2, -2, -2, -2, -2, -2, -1, -1, 0],
            [0, -1, -2, -2, -3, -3, -3, -3, -2, -2, -1, 0],
        ];
        for (h, row) in expect.iter().enumerate() {
            for (i, want) in row.iter().enumerate() {
                let x = 1 + i as i32;
                let got = arch_rise(1, 12, h as i32, x).unwrap();
                // 表里写的是**桥面 y**（抬升取负），`arch_rise` 给的是抬升量本身。
                assert_eq!(-got, *want, "h={h} x={x}");
            }
        }
    }

    #[test]
    fn arch_endpoints_have_zero_rise_and_errors_are_explicit() {
        assert_eq!(arch_rise(1, 12, 3, 1), Ok(0));
        assert_eq!(arch_rise(1, 12, 3, 12), Ok(0));
        assert_eq!(arch_rise(5, 5, 2, 5), Err(ArchError::BadSpan));
        assert_eq!(arch_rise(1, 12, 2, 0), Err(ArchError::OutsideSpan));
        assert_eq!(arch_rise(1, 12, 2, 13), Err(ArchError::OutsideSpan));
    }

    /// 换锚点：同一条曲线的解析式与「把区间整体平移」等价。
    #[test]
    fn arch_is_invariant_under_span_translation() {
        for shift in [-7, 0, 11] {
            for x in 1..=12 {
                let base = arch_rise(1, 12, 3, x).unwrap();
                let moved = arch_rise(1 + shift, 12 + shift, 3, x + shift).unwrap();
                assert_eq!(base, moved, "shift={shift} x={x}");
            }
        }
    }
}
