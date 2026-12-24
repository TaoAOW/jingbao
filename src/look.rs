//! 外观表（look）—— 把「明暗怎么变成颜色」从代码里搬进一份文本。
//!
//! # 这一层是干什么的
//!
//! 渲染层每格都会先算出一个**明暗系数** `lum`（1.0 = 没有遮挡的受光面，
//! 0.4 左右 = 深处 / 背光 / 贴着洞口的暗角），然后要回答一个问题：
//!
//! > 明暗 0.73 的这块石头，屏幕上该是什么颜色？
//!
//! 以前（v0.4）这个问题的答案是代码里的一串魔数：`0.07 * 空气邻居数`、
//! `1.0 - 深度 * 0.0010`、`(1.0 - ds) * 0.08` 的冷暖偏移……
//! 想调一次「地下再冷一点」，得改 Rust、重编译、再开窗口。
//!
//! 现在答案是一张**表**：`scripts/palette/look.txt` 里若干行 `明暗 颜色`，
//! 中间线性插值。于是「画面气质」变成了一份可 diff、可热重载（`F5`）的资产，
//! 和元素 / 音效 / UI 面板一样是文本。
//!
//! # 为什么是这张表，不是一张 256 格的调色板
//!
//! 雨世界的做法是：每个像素存「第几列、第几层、有没有光」，运行时查一张
//! 32 列 × 8 行 = 256 格的调色板；整个游戏的静态美术都在这 256 格里。
//! 它成立的前提是**每一个格子都是美术手画的**，作者有时间一格一格调。
//!
//! 晶胞的格子是**模拟状态**（28 个元素），没人会去手画 28 × 8 = 224 个色值，
//! 而且元素还会一直加。所以这里只抄它的**结构**，抄法是把它参数化：
//!
//! * 表里写的是「光」——每个明暗档位的光的颜色（含色温）；
//! * 元素的固有色仍然是元素自己的（`scripts/elements/*.txt` 的 `color` 字段）；
//! * 两者相乘 = 这一格最终的颜色。
//!
//! 于是有效调色板 = 「表里的档数 × 元素数」，而人只需要维护表里那几行。
//! 加一个元素不用动外观表，换一次天光不用动元素表 —— 这是两个正交的轴。
//!
//! # 语义速览
//!
//! | 键 | 含义 | 默认 |
//! |---|---|---|
//! | `gain` | 整体曝光（表里的颜色统一乘它；> 1 才能超过材质本色） | `1.0` |
//! | `ao` | 每个空气邻居压暗多少（接触阴影 / 洞穴轮廓） | `0.07` |
//! | `rim_up` | 朝上的面露出时，明暗加多少（光从天上来） | `0.0` |
//! | `rim_side` | 侧面露出时加多少（通常是负的） | `0.0` |
//! | `rim_down` | 朝下的面露出时加多少（自遮挡，负的） | `0.0` |
//! | `mottle` | 大尺度斑驳（岩层 / 苔痕）的强度倍率 | `1.0` |
//! | `grain` | 逐格颗粒噪声的强度倍率 | `1.0` |
//! | `depth_start` | 从第几行（世界坐标 y）开始算「深度」 | `168` |
//! | `depth_slope` | 每深一格压暗多少 | `0.001` |
//! | `depth_floor` | 最深能压到几成（0.5 = 最多压掉一半） | `0.5` |
//! | `sky_top` | 天顶色 | `080A14` |
//! | `sky_horizon` | 靠近地表的天色 | `2A3046` |
//! | `sky_curve` | 天空渐变的曲线指数（2.0 = 靠近地表才亮起来） | `2.0` |
//! | `posterize` | 把明暗**量化**到档位（雨世界那种硬阶梯） | `false` |
//! | `ambient` | 完全照不到光的地方留下多少环境光（0 = 纯黑） | `0.30` |
//! | `cave` | 洞穴空气的底色（受光部分乘 `ambient..1`） | `1E2232` |
//! | `water_dim` | 光进一格水要扣几档强度 | `2` |
//! | `sun_x` / `sun_y` | 太阳在哪个方向（`-1,-1` = 左上方；`0,0` = 关掉方向光） | `-1 / -1` |
//! | `sun_len` | 影子多长（格）：过后多少格恢复到满强度 | `22` |
//! | `bounce` | 漫射光权重 0..1（越大影子越淡） | `0.35` |
//! | `sky_shadow` | 影子里的天空保留多少亮度（1 = 天空不受影子影响） | `0.72` |
//!
//! `### ramp` 小节里一行一档：`<明暗系数> <RRGGBB>`，按明暗系数升序。

use std::path::Path;

/// 影子长度的上限（格）。再长也没有意义 —— 光本身只能走 64 格。
pub const SUN_LEN_MAX: u8 = 64;

/// 调色阶的一档：明暗系数 `x` 处，光的颜色是 `rgb`。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stop {
    /// 明暗系数（1.0 = 无遮挡的受光面）。
    pub x: f32,
    /// 这一档「光」的颜色。最终颜色 = 材质固有色 × 它（× `gain`）。
    pub rgb: [u8; 3],
}

/// 一套外观。
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    /// 这套外观的名字（`look.txt` 里 `### look <名字>` 的 `<名字>`）。
    pub name: String,
    /// 明暗 → 光色。至少两档，`x` 严格递增。
    pub ramp: Vec<Stop>,
    pub gain: f32,
    pub ao: f32,
    pub mottle: f32,
    pub grain: f32,
    /// 朝上的面露出时，明暗加多少（光从天上来）。
    pub rim_up: f32,
    /// 侧面露出时，明暗加多少（负 = 压暗）。
    pub rim_side: f32,
    /// 朝下的面露出时，明暗加多少（负 = 自遮挡）。
    pub rim_down: f32,
    pub depth_start: f32,
    pub depth_slope: f32,
    pub depth_floor: f32,
    pub sky_top: [u8; 3],
    pub sky_horizon: [u8; 3],
    pub sky_curve: f32,
    pub posterize: bool,
    /// 完全照不到光的地方留下多少环境光（0 = 纯黑，0.3 = 还看得见轮廓）。
    pub ambient: f32,
    /// 洞穴里空气的底色（受光部分乘 `ambient..1` 的比例）。
    pub cave: [u8; 3],
    /// 光进一格水要扣几档强度（越大，水下越暗）。
    pub water_dim: u8,
    /// 太阳在哪个方向：`(-1, -1)` = 光从左上来（默认）。
    ///
    /// 这是**朝太阳看**的方向，不是光线的传播方向（光线朝反方向走）。
    /// `(0, 0)` = 关掉方向光，退回纯漫射天光。
    pub sun_x: i8,
    pub sun_y: i8,
    /// 影子的长度（格）：影子过后多少格恢复到满强度。
    pub sun_len: u8,
    /// 漫射光（从开口绕进来的光）的权重 0..1。
    ///
    /// 直射光有影子，漫射光没有 —— 这个数就是「影子有多黑」：
    /// 1.0 = 影子被绕射光完全填平（等于没有方向光），0.0 = 影子纯黑。
    pub bounce: f32,
    /// 落在影子里的**天空**保留多少亮度（0..1）。
    ///
    /// 天空是背景板，它不会因为前面立了根柱子就变黑 —— 全部按光照压暗的话，
    /// 空中会出现一整块黑影，看起来像贴图坏了。所以天空单独用这个比例：
    /// 1.0 = 天空完全不受影子影响，0.7 = 影子里暗三成。
    pub sky_shadow: f32,
}

impl Default for Look {
    /// **中性外观**：等价于「去掉所有色偏之后」的老观感，也是文件缺失时的兜底。
    ///
    /// 拉一条从暗到亮的灰阶，`light(x) ≈ x`（亮的顶端略微压缩，像胶片的高光滚降）。
    /// 它不是最好看的一套，而是**最不带主观判断**的一套 —— 出问题时退回这里，
    /// 看到的就只是材质本色 + 明暗，没有额外的风格化。
    fn default() -> Self {
        Self {
            name: "neutral".to_string(),
            ramp: vec![
                Stop { x: 0.40, rgb: [0x66, 0x66, 0x66] },
                Stop { x: 0.80, rgb: [0xCC, 0xCC, 0xCC] },
                Stop { x: 1.15, rgb: [0xFF, 0xFF, 0xFF] },
            ],
            gain: 1.0,
            ao: 0.07,
            mottle: 1.0,
            grain: 1.0,
            rim_up: 0.0,
            rim_side: 0.0,
            rim_down: 0.0,
            depth_start: 168.0,
            depth_slope: 0.001,
            depth_floor: 0.5,
            sky_top: [8, 10, 20],
            sky_horizon: [42, 48, 70],
            sky_curve: 2.0,
            posterize: false,
            ambient: 0.30,
            cave: [0x1E, 0x22, 0x32],
            water_dim: 2,
            sun_x: -1,
            sun_y: -1,
            sun_len: 22,
            bounce: 0.35,
            sky_shadow: 0.72,
        }
    }
}

impl Look {
    /// 明暗系数 → 这一格该乘上去的「光」。
    ///
    /// 返回 0..≈4 的浮点 RGB。表两头之外取端点值（不外推 —— 外推会在
    /// 极暗处变成负色、极亮处爆白，这两种都是「看起来像 bug」的画面）。
    pub fn light(&self, lum: f32) -> [f32; 3] {
        let lum = if self.posterize { self.snap(lum) } else { lum };
        let r = &self.ramp;
        let n = r.len();
        // 区间定位。档数很小（通常 3~8），线性扫描比二分更省事也更快。
        let (a, b, t) = if lum <= r[0].x {
            (0, 0, 0.0)
        } else if lum >= r[n - 1].x {
            (n - 1, n - 1, 0.0)
        } else {
            let mut i = 0usize;
            while i + 1 < n && lum >= r[i + 1].x {
                i += 1;
            }
            let span = r[i + 1].x - r[i].x;
             (i, i + 1, if span > 0.0 {(lum - r[i].x) / span} else {0.0})
        };
        let mut out = [0.0f32; 3];
        for c in 0..3 {
            let ca = r[a].rgb[c] as f32 / 255.0;
            let cb = r[b].rgb[c] as f32 / 255.0;
            out[c] = (ca + (cb - ca) * t) * self.gain;
        }
        out
    }

    /// 量化到最近的档位（`posterize = true` 时生效）。
    fn snap(&self, lum: f32) -> f32 {
        let mut best = self.ramp[0].x;
        let mut bestd = f32::INFINITY;
        for s in &self.ramp {
            let d = (s.x - lum).abs();
            if d < bestd {
                bestd = d;
                best = s.x;
            }
        }
        best
    }

    /// 天空色：`k` 从 0（天顶）到 1（贴近地表）。
    ///
    /// 曲线在 `sky_curve` 里，所以「什么时候亮起来」也是可调的 ——
    /// 2.0 是「只有靠近地平线的一小段才亮」，1.0 是从头到尾线性。
    pub fn sky(&self, k: f32) -> [u8; 3] {
        let k = k.clamp(0.0, 1.0).powf(self.sky_curve.max(0.01));
        let mut out = [0u8; 3];
        for c in 0..3 {
            let a = self.sky_top[c] as f32;
            let b = self.sky_horizon[c] as f32;
            out[c] = (a + (b - a) * k).clamp(0.0, 255.0) as u8;
        }
        out
    }

    /// 深度衰减系数（世界坐标 `world_y` 处）。
    pub fn depth_shade(&self, world_y: f32) -> f32 {
        let depth = (world_y - self.depth_start).max(0.0);
        (1.0 - depth * self.depth_slope).clamp(self.depth_floor, 1.0)
    }
}

// ---------------------------------------------------------------------------
// 解码
// ---------------------------------------------------------------------------

/// 从 `scripts/palette/` 读外观表。
///
/// 找不到文件 / 解不开都返回 `Err`，**由调用方决定怎么办**（启动时告警 + 用默认，
/// 热重载时保留旧的外观）。这里不吞错误：一份写坏的资产必须让人知道。
pub fn load(dir: &Path) -> Result<Look, String> {
    let path = dir.join("look.txt");
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("读不到 {}（{e}）", path.display()))?;
    decode(&text).map_err(|e| format!("{}：{e}", path.display()))
}

/// 解码整份文件，返回 `active` 指定的那套外观（没有 `active` 就用第一套）。
pub fn decode(text: &str) -> Result<Look, String> {
    let (looks, active) = decode_all(text)?;
    match active {
        Some(name) => looks
            .into_iter()
            .find(|l| l.name == name)
            .ok_or_else(|| format!("active = {name:?}，但文件里没有这一套外观")),
        None => Ok(looks.into_iter().next().expect("decode_all 保证至少一套")),
    }
}

/// 解码指定名字的那套外观（自检用它把每一套都过一遍）。
#[allow(dead_code)]
pub fn decode_named(text: &str, name: &str) -> Result<Look, String> {
    let (looks, _) = decode_all(text)?;
    looks
        .into_iter()
        .find(|l| l.name == name)
        .ok_or_else(|| format!("没有名为 {name:?} 的外观"))
}

fn decode_all(text: &str) -> Result<(Vec<Look>, Option<String>), String> {
    let mut looks: Vec<Look> = Vec::new();
    let mut active: Option<String> = None;
    // 当前正在装配的那一套；`None` = 还没进入任何 `### look` 小节。
    let mut cur: Option<Builder> = None;

    for (i, raw) in text.lines().enumerate() {
        let ln = i + 1;
        let line = raw.trim();
        // **先判小节标题**：`### look` 也以 `#` 开头，顺序反了就会被注释规则吞掉
        //（这个坑第一次就被自检逮住了：文件里所有 `### look` 都变成了注释，
        // 于是第一行键值对就报「不在任何小节里」）。
        let mut is_section = false;
        if let Some(rest) = line.strip_prefix("###") {
            is_section = true;
            let rest = rest.trim();
            let mut it = rest.split_whitespace();
            match it.next() {
                Some("look") => {
                    let name = it.next().ok_or_else(|| at(ln, "### look 后面要跟名字"))?;
                    if it.next().is_some() {
                        return Err(at(ln, "### look 只接受一个名字"));
                    }
                    if let Some(b) = cur.take() {
                        looks.push(b.finish()?);
                    }
                    if looks.iter().any(|l| l.name == name) {
                        return Err(at(ln, format!("外观 {name:?} 定义了两次")));
                    }
                    cur = Some(Builder::new(name));
                }
                Some("ramp") => {
                    if it.next().is_some() {
                        return Err(at(ln, "### ramp 不带参数"));
                    }
                    let b = cur.as_mut().ok_or_else(|| at(ln, "### ramp 必须写在某个 ### look 里面"))?;
                    b.in_ramp = true;
                }
                Some(other) => {
                    return Err(at(ln, format!("不认识的小节 ### {other}（只有 look / ramp）")));
                }
                None => return Err(at(ln, "### 后面要写小节名")),
            }
        }
        if is_section {
            continue;
        }

        // 空行与注释（`#!` 开头的版本行也算注释）。
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        // `active` 是文件级的，允许写在第一个 `### look` 之前 —— 那也是最自然的写法。
        if !cur.as_ref().is_some_and(|b| b.in_ramp) {
            if let Some((key, val)) = line.split_once('=') {
                if key.trim() == "active" {
                    active = Some(val.trim().to_string());
                    continue;
                }
            }
        }

        let b = cur
            .as_mut()
            .ok_or_else(|| at(ln, "这一行不在任何 ### look 小节里"))?;

        if b.in_ramp {
            b.push_stop(line).map_err(|e| at(ln, e))?;
            continue;
        }

        let (key, val) = split_kv(line).map_err(|e| at(ln, e))?;
        b.set(key, val).map_err(|e| at(ln, e))?;
    }

    if let Some(b) = cur.take() {
        looks.push(b.finish()?);
    }
    if looks.is_empty() {
        return Err("文件里一套外观都没有（至少要有一个 ### look <名字>）".to_string());
    }
    Ok((looks, active))
}

fn at(ln: usize, msg: impl Into<String>) -> String {
    format!("第 {ln} 行：{}", msg.into())
}

fn split_kv(line: &str) -> Result<(&str, &str), String> {
    let (k, v) = line
        .split_once('=')
        .ok_or_else(|| format!("应该是 `键 = 值` 的形式：{line:?}"))?;
    Ok((k.trim(), v.trim()))
}

/// 一套外观的装配中状态。
struct Builder {
    look: Look,
    in_ramp: bool,
}

impl Builder {
    fn new(name: &str) -> Self {
        Self {
            look: Look {
                name: name.to_string(),
                ramp: Vec::new(),
                ..Look::default()
            },
            in_ramp: false,
        }
    }

    fn set(&mut self, key: &str, val: &str) -> Result<(), String> {
        let l = &mut self.look;
        match key {
            "gain" => l.gain = parse_f32(val, "gain")?,
            "ao" => l.ao = parse_f32(val, "ao")?,
            "mottle" => l.mottle = parse_f32(val, "mottle")?,
            "grain" => l.grain = parse_f32(val, "grain")?,
            "rim_up" => l.rim_up = parse_f32(val, "rim_up")?,
            "rim_side" => l.rim_side = parse_f32(val, "rim_side")?,
            "rim_down" => l.rim_down = parse_f32(val, "rim_down")?,
            "depth_start" => l.depth_start = parse_f32(val, "depth_start")?,
            "depth_slope" => l.depth_slope = parse_f32(val, "depth_slope")?,
            "depth_floor" => l.depth_floor = parse_f32(val, "depth_floor")?,
            "sky_top" => l.sky_top = parse_color(val, "sky_top")?,
            "sky_horizon" => l.sky_horizon = parse_color(val, "sky_horizon")?,
            "sky_curve" => l.sky_curve = parse_f32(val, "sky_curve")?,
            "posterize" => l.posterize = parse_bool(val)?,
            "ambient" => l.ambient = parse_f32(val, "ambient")?,
            "cave" => l.cave = parse_color(val, "cave")?,
            "water_dim" => l.water_dim = parse_u8(val, "water_dim")?,
            "sun_x" => l.sun_x = parse_i8(val, "sun_x")?.clamp(-1, 1),
            "sun_y" => l.sun_y = parse_i8(val, "sun_y")?.clamp(-1, 1),
            "sun_len" => l.sun_len = parse_u8(val, "sun_len")?,
            "bounce" => l.bounce = parse_f32(val, "bounce")?,
            "sky_shadow" => l.sky_shadow = parse_f32(val, "sky_shadow")?,
            other => {
                return Err(format!(
                    "不认识的键 {other:?}（可用：gain / ao / mottle / grain / \
                     rim_up / rim_side / rim_down / \
                     depth_start / depth_slope / depth_floor / sky_top / sky_horizon / \
                     sky_curve / posterize / ambient / cave / water_dim / \
                     sun_x / sun_y / sun_len / bounce / sky_shadow）"
                ))
            }
        }
        Ok(())
    }

    fn push_stop(&mut self, line: &str) -> Result<(), String> {
        let mut it = line.split_whitespace();
        let xs = it.next().ok_or("ramp 行要写 `<明暗系数> <RRGGBB>`")?;
        let cs = it.next().ok_or("ramp 行少了颜色")?;
        if it.next().is_some() {
            return Err(format!("ramp 行只能有两个字段：{line:?}"));
        }
        let x = parse_f32(xs, "明暗系数")?;
        if x <= 0.0 {
            return Err(format!("明暗系数必须 > 0：{x}"));
        }
        let rgb = parse_color(cs, "ramp 颜色")?;
        if let Some(prev) = self.look.ramp.last() {
            if x <= prev.x {
                return Err(format!(
                    "ramp 的明暗系数必须严格递增：{} 后面的 {x} 没有变大",
                    prev.x
                ));
            }
        }
        self.look.ramp.push(Stop { x, rgb });
        Ok(())
    }

    fn finish(mut self) -> Result<Look, String> {
        if self.look.ramp.len() < 2 {
            return Err(format!(
                "外观 {:?} 的 ### ramp 至少要有两档（现在 {} 档）",
                self.look.name,
                self.look.ramp.len()
            ));
        }
        // 夹到有意义的范围：这些值直接乘进每个像素，离谱的取值会静默毁掉整张画面。
        let l = &mut self.look;
        l.gain = l.gain.clamp(0.05, 4.0);
        l.ao = l.ao.clamp(0.0, 0.5);
        l.mottle = l.mottle.clamp(0.0, 4.0);
        l.grain = l.grain.clamp(0.0, 4.0);
        l.rim_up = l.rim_up.clamp(-0.6, 0.6);
        l.rim_side = l.rim_side.clamp(-0.6, 0.6);
        l.rim_down = l.rim_down.clamp(-0.6, 0.6);
        l.depth_slope = l.depth_slope.clamp(0.0, 0.05);
        l.depth_floor = l.depth_floor.clamp(0.0, 1.0);
        l.sky_curve = l.sky_curve.clamp(0.05, 8.0);
        l.ambient = l.ambient.clamp(0.0, 1.0);
        l.water_dim = l.water_dim.clamp(1, 8);
        l.sun_len = l.sun_len.clamp(0, SUN_LEN_MAX);
        l.bounce = l.bounce.clamp(0.0, 1.0);
        l.sky_shadow = l.sky_shadow.clamp(0.0, 1.0);
        Ok(self.look)
    }
}

fn parse_f32(s: &str, what: &str) -> Result<f32, String> {
    let v: f32 = s
        .parse()
        .map_err(|_| format!("{what} {s:?} 不是数字"))?;
    if !v.is_finite() {
        return Err(format!("{what} 必须是有限小数：{s:?}"));
    }
    Ok(v)
}

fn parse_u8(s: &str, what: &str) -> Result<u8, String> {
    s.parse::<u8>()
        .map_err(|_| format!("{what} {s:?} 应该是 0..255 的整数"))
}

fn parse_i8(s: &str, what: &str) -> Result<i8, String> {
    s.parse::<i8>()
        .map_err(|_| format!("{what} {s:?} 应该是 -128..127 的整数"))
}

fn parse_bool(s: &str) -> Result<bool, String> {
    match s.to_ascii_lowercase().as_str() {
        "true" | "1" | "on" | "yes" => Ok(true),
        "false" | "0" | "off" | "no" => Ok(false),
        other => Err(format!("布尔值 {other:?} 认不出来（true / false）")),
    }
}

fn parse_color(s: &str, what: &str) -> Result<[u8; 3], String> {
    let t = s.trim();
    let hex = if let Some(rest) = t.strip_prefix('#') { rest } else { t };
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("{what} {s:?} 不是 6 位十六进制颜色（例如 FFD06E）"));
    }
    let b = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).expect("已校验过是十六进制");
    Ok([b(0), b(2), b(4)])
}

// ---------------------------------------------------------------------------
// 编码（往返校验用）
// ---------------------------------------------------------------------------

/// 把一套外观写回规范文本。**用途只有一个**：自检里的往返校验。
///
/// 游戏永远不写这个文件 —— 和元素 ASCII 是同一条原则：资产的方向是
/// 「文本 → 程序」，反方向写出去的东西一旦格式漂移，就会变成两个事实来源。
pub fn encode(l: &Look) -> String {
    let mut s = String::new();
    s.push_str("#! look-ascii v1\n");
    s.push_str(&format!("active = {}\n\n", l.name));
    s.push_str(&format!("### look {}\n", l.name));
    let mut kv = |k: &str, v: String| s.push_str(&format!("{k} = {v}\n"));
    kv("gain", fmt_f32(l.gain));
    kv("ao", fmt_f32(l.ao));
    kv("mottle", fmt_f32(l.mottle));
    kv("grain", fmt_f32(l.grain));
    kv("rim_up", fmt_f32(l.rim_up));
    kv("rim_side", fmt_f32(l.rim_side));
    kv("rim_down", fmt_f32(l.rim_down));
    kv("depth_start", fmt_f32(l.depth_start));
    kv("depth_slope", fmt_f32(l.depth_slope));
    kv("depth_floor", fmt_f32(l.depth_floor));
    kv("sky_top", fmt_color(l.sky_top));
    kv("sky_horizon", fmt_color(l.sky_horizon));
    kv("sky_curve", fmt_f32(l.sky_curve));
    kv("posterize", if l.posterize { "true".into() } else { "false".into() });
    kv("ambient", fmt_f32(l.ambient));
    kv("cave", fmt_color(l.cave));
    kv("water_dim", l.water_dim.to_string());
    kv("sun_x", l.sun_x.to_string());
    kv("sun_y", l.sun_y.to_string());
    kv("sun_len", l.sun_len.to_string());
    kv("bounce", fmt_f32(l.bounce));
    kv("sky_shadow", fmt_f32(l.sky_shadow));
    s.push_str("\n### ramp\n");
    for st in &l.ramp {
        s.push_str(&format!("{} {}\n", fmt_f32(st.x), fmt_color(st.rgb)));
    }
    s
}

fn fmt_f32(v: f32) -> String {
    let s = format!("{v}");
    if s.contains('.') {
        s
    } else {
        format!("{s}.0")
    }
}

fn fmt_color(c: [u8; 3]) -> String {
    format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> &'static str {
        "#! look-ascii v1\nactive = dusk\n\n### look dusk\ngain = 1.1\nao = 0.05\n\
         sky_top = 0A0E1C\n\n### ramp\n0.4 3A4258\n0.8 C8C4B4\n1.1 FFE4B4\n"
    }

    #[test]
    fn decode_basic() {
        let l = decode(sample()).unwrap();
        assert_eq!(l.name, "dusk");
        assert!((l.gain - 1.1).abs() < 1e-6);
        assert!((l.ao - 0.05).abs() < 1e-6);
        assert_eq!(l.ramp.len(), 3);
        assert_eq!(l.sky_top, [0x0A, 0x0E, 0x1C]);
    }

    #[test]
    fn roundtrip() {
        let l = decode(sample()).unwrap();
        let again = decode(&encode(&l)).unwrap();
        assert_eq!(l, again);
    }

    #[test]
    fn light_is_monotone() {
        let l = Look::default();
        let mut prev = -1.0;
        let mut x = 0.0f32;
        while x <= 1.5 {
            let g = l.light(x)[1];
            assert!(g >= prev - 1e-6, "light 应该随明暗单调不减");
            prev = g;
            x += 0.05;
        }
    }

    #[test]
    fn bad_inputs_are_errors() {
        // 缺 ramp
        assert!(decode("### look a\ngain = 1\n").is_err());
        // x 不递增
        assert!(decode("### look a\n### ramp\n0.8 CCCCCC\n0.4 666666\n").is_err());
        // 未知键
        assert!(decode("### look a\nglow = 3\n### ramp\n0.4 666666\n0.8 CCCCCC\n").is_err());
        // 颜色长度不对
        assert!(decode("### look a\n### ramp\n0.4 66\n0.8 CCCCCC\n").is_err());
        // active 指向不存在的名字
        assert!(decode("active = nope\n### look a\n### ramp\n0.4 666666\n0.8 CCCCCC\n").is_err());
    }
}
