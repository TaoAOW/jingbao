//! 一个极小的 xorshift64 伪随机数发生器。
//!
//! 元胞自动机每个格子、每个 tick 都要掷骰子，用标准库那套太慢，
//! 也不想为这点需求再引入 `rand`。这里 20 行足够，而且**可复现**：
//! 同一个种子跑出来的沙盘演化完全一致，便于调试。

#[derive(Debug, Clone)]
pub struct Rng {
    state: u64,
}

impl Rng {
    pub fn new(seed: u64) -> Self {
        // 种子为 0 会让 xorshift 卡死在 0
        Self {
            state: if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed },
        }
    }

    #[inline(always)]
    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.state = x;
        (x >> 32) as u32
    }

    /// 返回 `[0, n)`；`n == 0` 时返回 0。
    #[inline(always)]
    #[allow(dead_code)]
    pub fn below(&mut self, n: u32) -> u32 {
        if n == 0 {
            0
        } else {
            self.next_u32() % n
        }
    }

    /// 返回 `[0.0, 1.0)`。
    #[inline(always)]
    pub fn unit(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 / 16_777_216.0
    }

    /// 以概率 `p` 返回 true。
    #[inline(always)]
    pub fn chance(&mut self, p: f32) -> bool {
        if p >= 1.0 {
            true
        } else if p <= 0.0 {
            false
        } else {
            self.unit() < p
        }
    }

    /// 抛硬币（用于左右对称的随机偏好）。
    #[inline(always)]
    pub fn coin(&mut self) -> bool {
        self.next_u32() & 1 == 1
    }

    /// 返回 `-1` 或 `1`。
    #[inline(always)]
    pub fn sign(&mut self) -> isize {
        if self.coin() {
            1
        } else {
            -1
        }
    }
}
