//! ASCII 元素编码 —— 元素定义的「加码 / 解码」。
//!
//! 元素是数据不是代码：一个元素 = 一行以 `/` 开头的文本，字段按固定顺序用
//! `/` 分隔。权威规范见 `docs/ASCII元素规范.md`，本模块是它的 Rust 实现。
//!
//! 调试工具「元素可视化」维护着一份**同规范的同构移植**，两边都以本文档 +
//! 相同的往返测试为准，任何一边跑不过就说明编码漂移了。
//!
//! 格式速览（17 个字段，行尾默认字段可省略，`-` = 默认）：
//!
//! ```text
//! /name/state/color/density/cv/fall/move/slide/disp/life/into/flamm/acid/hard/cond/glow/tags
//! /sand/powder/C4B078/1600/22/2/1/0.75/0/0/air/0/0.1/0.2/0/0/mineral,granular
//! ```

/// 一条元素记录的解析结果。默认值必须与 `engine::material::MaterialDef::default()`
/// 完全一致（`defaults_sync` 测试盯着这一点）。
#[derive(Debug, Clone, PartialEq)]
pub struct ElementSpec {
    pub name: String,
    /// 规范化后的物态名（`solid` / `powder` / `liquid` / `gas` / `empty`）。
    pub state: String,
    pub color: [u8; 3],
    pub density: f32,
    pub color_variance: u8,
    pub fall_speed: u8,
    pub move_chance: f32,
    pub slide: f32,
    pub dispersion: u8,
    pub lifetime: u16,
    /// 寿命耗尽变成什么；空串 = 真空（`air`）。
    pub lifetime_into: String,
    pub flammability: f32,
    pub acid_resist: f32,
    pub hardness: f32,
    pub conductive: bool,
    pub glow: f32,
    pub tags: Vec<String>,
}

impl Default for ElementSpec {
    fn default() -> Self {
        Self {
            name: String::new(),
            state: "solid".to_string(),
            color: [255, 0, 255], // 洋红 = 忘了填色的警报色
            density: 1000.0,
            color_variance: 0,
            fall_speed: 1,
            move_chance: 1.0,
            slide: 0.6,
            dispersion: 0,
            lifetime: 0,
            lifetime_into: String::new(),
            flammability: 0.0,
            acid_resist: 0.0,
            hardness: 0.5,
            conductive: false,
            glow: 0.0,
            tags: Vec::new(),
        }
    }
}

/// 保留名：内置真空的别名，不能用来定义元素。
const RESERVED: [&str; 3] = ["air", "empty", "void"];

/// 解码一行。`line` 必须是一条元素记录（空行 / 注释由调用方跳过），
/// 解析失败返回带原因的错误 —— **不悄悄截断、不静默猜**。
pub fn parse_line(line: &str) -> Result<ElementSpec, String> {
    let raw = line.trim();
    if raw.is_empty() || raw.starts_with('#') {
        return Err("不是元素记录（空行或注释）".to_string());
    }
    if raw.chars().any(|c| c.is_ascii_whitespace()) {
        return Err(format!("记录行必须是纯 ASCII、不能含空格：{raw:?}"));
    }
    if !raw.starts_with('/') {
        return Err("元素记录必须以 '/' 开头".to_string());
    }

    let fields: Vec<&str> = raw.split('/').collect();
    // fields[0] 是行首 '/' 之前的空串；行尾允许一个空段（有人习惯写行尾 '/'）
    let mut n = fields.len() - 1;
    if n > 0 && fields[fields.len() - 1].is_empty() {
        n -= 1;
    }
    if n < 1 {
        return Err("至少要有 /name".to_string());
    }
    if n > 17 {
        return Err(format!("字段太多：{n} 个（最多 17 个）"));
    }
    let f = |i: usize| -> Option<&str> {
        if i > n {
            return None; // 行尾省略的字段 = 默认
        }
        let v = fields[i];
        if v.is_empty() || v == "-" {
            None
        } else {
            Some(v)
        }
    };

    let mut spec = ElementSpec::default();

    // 1. name —— 必填
    let name = f(1).ok_or("第 1 个字段 name 是必填的")?;
    if !is_ident(name) {
        return Err(format!("元素名 {name:?} 不合法（应为 [A-Za-z_][A-Za-z0-9_]*）"));
    }
    if RESERVED.contains(&name) {
        return Err(format!("{name:?} 是内置真空的保留名，不能用来定义元素"));
    }
    spec.name = name.to_string();

    // 2. state —— 允许别名，规范化后存储
    if let Some(v) = f(2) {
        spec.state = normalize_state(v)?;
    }

    // 3. color —— RRGGBB
    if let Some(v) = f(3) {
        spec.color = parse_color(v)?;
    }

    // 4. density —— 有限小数
    if let Some(v) = f(4) {
        spec.density = parse_f32(v, "density")?;
    }

    // 5..9, 10 —— 整数档
    if let Some(v) = f(5) {
        spec.color_variance = parse_u8_range(v, "cv", 0, 255)?;
    }
    if let Some(v) = f(6) {
        spec.fall_speed = parse_u8_range(v, "fall", 1, 15)?;
    }
    if let Some(v) = f(7) {
        spec.move_chance = parse_prob(v, "move")?;
    }
    if let Some(v) = f(8) {
        spec.slide = parse_prob(v, "slide")?;
    }
    if let Some(v) = f(9) {
        spec.dispersion = parse_u8_range(v, "disp", 0, 15)?;
    }
    if let Some(v) = f(10) {
        let n = v.parse::<u64>().map_err(|_| format!("life 应为 0..65535 的整数，收到 {v:?}"))?;
        spec.lifetime = u16::try_from(n).map_err(|_| format!("life 越界：{n}（0..65535）"))?;
    }

    // 11. into —— 元素名，'-' 已在 f() 里被吸收成默认（空 = 真空）
    if let Some(v) = f(11) {
        if !is_ident(v) {
            return Err(format!("into 应为元素名，收到 {v:?}"));
        }
        spec.lifetime_into = v.to_string();
    }

    // 12..14, 16 —— 概率档
    if let Some(v) = f(12) {
        spec.flammability = parse_prob(v, "flamm")?;
    }
    if let Some(v) = f(13) {
        spec.acid_resist = parse_prob(v, "acid")?;
    }
    if let Some(v) = f(14) {
        spec.hardness = parse_prob(v, "hard")?;
    }
    if let Some(v) = f(16) {
        spec.glow = parse_prob(v, "glow")?;
    }

    // 15. cond —— 0/1 或 false/true
    if let Some(v) = f(15) {
        spec.conductive = match v {
            "0" | "false" | "no" => false,
            "1" | "true" | "yes" => true,
            _ => return Err(format!("cond 应为 0/1 或 false/true，收到 {v:?}")),
        };
    }

    // 17. tags —— 逗号分隔
    if let Some(v) = f(17) {
        spec.tags = v
            .split(',')
            .filter(|t| !t.is_empty())
            .map(|t| t.to_string())
            .collect();
    }

    Ok(spec)
}

/// 加码：把元素序列化成**规范形式**（见规范 §4）。
/// `parse_line(to_line(spec)) == spec` 且 `to_line(parse_line(line)) == line`。
pub fn to_line(spec: &ElementSpec) -> String {
    let d = ElementSpec::default();
    let into = if spec.lifetime_into.is_empty() {
        "air".to_string()
    } else {
        spec.lifetime_into.clone()
    };
    let tags = spec.tags.join(",");

    // 17 个字段的具体值 + 「是否等于默认」的标记
    let values = [
        (spec.name.clone(), false),
        (spec.state.clone(), false),
        (format!("{:02X}{:02X}{:02X}", spec.color[0], spec.color[1], spec.color[2]), false),
        (fmt_f32(spec.density), spec.density.to_bits() == d.density.to_bits()),
        (spec.color_variance.to_string(), spec.color_variance == d.color_variance),
        (spec.fall_speed.to_string(), spec.fall_speed == d.fall_speed),
        (fmt_f32(spec.move_chance), spec.move_chance.to_bits() == d.move_chance.to_bits()),
        (fmt_f32(spec.slide), spec.slide.to_bits() == d.slide.to_bits()),
        (spec.dispersion.to_string(), spec.dispersion == d.dispersion),
        (spec.lifetime.to_string(), spec.lifetime == d.lifetime),
        (into, spec.lifetime_into.is_empty()),
        (fmt_f32(spec.flammability), spec.flammability.to_bits() == d.flammability.to_bits()),
        (fmt_f32(spec.acid_resist), spec.acid_resist.to_bits() == d.acid_resist.to_bits()),
        (fmt_f32(spec.hardness), spec.hardness.to_bits() == d.hardness.to_bits()),
        (
            if spec.conductive { "1".to_string() } else { "0".to_string() },
            spec.conductive == d.conductive,
        ),
        (fmt_f32(spec.glow), spec.glow.to_bits() == d.glow.to_bits()),
        (tags, spec.tags == d.tags),
    ];

    // 找到最后一个「非默认」字段；name/state/color（前三个）永远写。
    let mut last = 2usize;
    for i in 3..17 {
        if !values[i].1 {
            last = i;
        }
    }

    let mut out = String::from("/");
    for (i, (v, _)) in values.iter().enumerate().take(last + 1) {
        if i > 0 {
            out.push('/');
        }
        out.push_str(v);
    }
    out
}

/// 解码整份文本里的所有元素记录；注释与空行跳过，错误逐条带行号返回。
///
/// 主项目里的加载路径走 `script/mod.rs`（要往加载状态里写），
/// 自检走自己的循环，所以这个便捷函数只被测试和「元素可视化」的同构移植使用。
#[cfg_attr(not(test), allow(dead_code))]
pub fn parse_multi(text: &str) -> Vec<Result<ElementSpec, (usize, String)>> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        out.push(parse_line(line).map_err(|e| (i + 1, e)));
    }
    out
}

// ---------------------------------------------------------------------------
// 小工具
// ---------------------------------------------------------------------------

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn normalize_state(s: &str) -> Result<String, String> {
    let v = match s.to_ascii_lowercase().as_str() {
        "empty" | "air" | "void" | "none" => "empty",
        "powder" | "granular" | "sand" | "dust" => "powder",
        "liquid" | "fluid" | "water" | "molten" => "liquid",
        "gas" | "vapor" | "vapour" | "smoke" | "fume" => "gas",
        "solid" | "static" | "wall" | "rock" => "solid",
        other => return Err(format!("未知物态 {other:?}（solid/powder/liquid/gas/empty）")),
    };
    Ok(v.to_string())
}

fn parse_color(s: &str) -> Result<[u8; 3], String> {
    if s.len() != 6 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("color 应为 6 位十六进制 RRGGBB，收到 {s:?}"));
    }
    let v = u32::from_str_radix(s, 16).map_err(|_| format!("color 解析失败：{s:?}"))?;
    Ok([((v >> 16) & 0xFF) as u8, ((v >> 8) & 0xFF) as u8, (v & 0xFF) as u8])
}

fn parse_f32(s: &str, what: &str) -> Result<f32, String> {
    let v: f32 = s.parse().map_err(|_| format!("{what} 应为数字，收到 {s:?}"))?;
    if !v.is_finite() {
        return Err(format!("{what} 必须是有限数字，收到 {s:?}"));
    }
    Ok(v)
}

fn parse_prob(s: &str, what: &str) -> Result<f32, String> {
    let v = parse_f32(s, what)?;
    if !(0.0..=1.0).contains(&v) {
        return Err(format!("{what} 应在 0..1 之间，收到 {v}"));
    }
    Ok(v)
}

fn parse_u8_range(s: &str, what: &str, lo: u8, hi: u8) -> Result<u8, String> {
    let v: u8 = s.parse().map_err(|_| format!("{what} 应为 {lo}..{hi} 的整数，收到 {s:?}"))?;
    if v < lo || v > hi {
        return Err(format!("{what} 越界：{v}（{lo}..{hi}）"));
    }
    Ok(v)
}

/// f32 的最短可往返十进制表示（Rust 的 `{}` 本身就保证这一点）。
fn fmt_f32(v: f32) -> String {
    format!("{v}")
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const STONE: &str = "/stone/solid/706E6A/2600/16/1/1/0.6/0/0/air/0/0.35/0.8/0/0/mineral";
    const SAND: &str = "/sand/powder/C4B078/1600/22/2/1/0.75/0/0/air/0/0.1/0.2/0/0/mineral,granular";
    const SNOW: &str = "/snow/powder/ECF4FF/300/14/1/0.55/0.85";
    const FIRE: &str = "/fire/gas/FF9628/2/64/1/0.55/0.6/0/45/smoke/0/0/0.5/0/1/hot,burning";
    const WATER: &str = "/water/liquid/346EC4/1000/10/2/1/1/8/0/air/0/0/0.5/0/0/liquid,wet";

    fn roundtrip(line: &str) {
        let spec = parse_line(line).expect("parse");
        let enc = to_line(&spec);
        assert_eq!(enc, line, "规范形式不相等");
        let spec2 = parse_line(&enc).expect("re-parse");
        assert_eq!(spec2, spec, "往返不一致");
    }

    #[test]
    fn canonical_lines_roundtrip() {
        for line in [STONE, SAND, SNOW, FIRE, WATER] {
            roundtrip(line);
        }
    }

    #[test]
    fn all_repo_element_files_roundtrip() {
        // 仓库里的 scripts/elements/*.txt 就是规范的示例：每一行都必须
        // 恰好等于自己的规范形式。找不到目录时跳过（打包产物里没有 scripts）。
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/elements");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return;
        };
        let mut files: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        files.sort();
        assert!(!files.is_empty(), "scripts/elements 存在但为空");
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap_or_else(|e| panic!("读 {} 失败：{e}", f.display()));
            for (i, line) in text.lines().enumerate() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let spec =
                    parse_line(line).unwrap_or_else(|e| panic!("{}:{}: {e}", f.display(), i + 1));
                let enc = to_line(&spec);
                assert_eq!(enc, line, "{}:{}: 不是规范形式", f.display(), i + 1);
                let spec2 = parse_line(&enc).expect("往返解析");
                assert_eq!(spec2, spec, "{}:{}: 往返不一致", f.display(), i + 1);
            }
        }
    }

    #[test]
    fn defaults_and_omission() {
        let spec = parse_line("/mud/powder/5E4830/1500/12/1/0.85/0.3").expect("parse");
        assert_eq!(spec.name, "mud");
        assert_eq!(spec.state, "powder");
        assert_eq!(spec.color, [0x5E, 0x48, 0x30]);
        assert_eq!(spec.density, 1500.0);
        assert_eq!(spec.fall_speed, 1); // 默认
        assert_eq!(spec.move_chance, 0.85);
        assert_eq!(spec.slide, 0.3);
        assert_eq!(spec.dispersion, 0); // 默认
        assert_eq!(spec.lifetime, 0); // 默认
        assert!(spec.lifetime_into.is_empty());
        assert_eq!(spec.hardness, 0.5); // 默认
        assert!(!spec.conductive);
        assert!(spec.tags.is_empty());
        // 默认值的编码：只有 name/state/color + 非默认字段
        let enc = to_line(&spec);
        assert_eq!(enc, "/mud/powder/5E4830/1500/12/1/0.85/0.3");
    }

    #[test]
    fn dash_means_default() {
        let spec = parse_line("/x/solid/FF00FF/1000/0/1/1/0.6/0/0/-/0/0/0.5/0/0").expect("parse");
        assert_eq!(spec.color, [255, 0, 255]);
        assert_eq!(spec.density, 1000.0);
        assert!(spec.lifetime_into.is_empty());
        // 全是默认值 → 规范形式只有 name/state/color
        assert_eq!(to_line(&spec), "/x/solid/FF00FF");
    }

    #[test]
    fn state_aliases_normalize() {
        let spec = parse_line("/a/granular/000000").expect("parse");
        assert_eq!(spec.state, "powder");
        assert_eq!(to_line(&spec), "/a/powder/000000");
    }

    #[test]
    fn errors_are_loud() {
        assert!(parse_line("no-slash").is_err());
        assert!(parse_line("/bad name/solid/000000").is_err());
        assert!(parse_line("/9bad/solid/000000").is_err());
        assert!(parse_line("/air/solid/000000").is_err()); // 保留名
        assert!(parse_line("/x/blah/000000").is_err()); // 未知物态
        assert!(parse_line("/x/solid/12345").is_err()); // 颜色位数
        assert!(parse_line("/x/solid/GGGGGG").is_err()); // 非十六进制
        assert!(parse_line("/x/solid/000000/1000/999").is_err()); // cv 越界
        assert!(parse_line("/x/solid/000000/1000/0/0/0/1.5").is_err()); // move 越界
        assert!(parse_line("/x/solid/000000/1000/0/0/0/1/0/20").is_err()); // disp 越界
        assert!(parse_line("/x/solid/000000/1000/0/0/0/1/0/0/0/0/0/0/0/0/2").is_err()); // cond 非法
        let err = parse_line("/x/solid/000000/1/2/3/4/5/6/7/8/9/10/11/12/13/14/15/16/17")
            .unwrap_err();
        assert!(err.contains("太多"), "{err}");
    }

    #[test]
    fn trailing_slash_tolerated() {
        let a = parse_line("/snow/powder/ECF4FF/300/14/1/0.55/0.85").expect("no slash");
        let b = parse_line("/snow/powder/ECF4FF/300/14/1/0.55/0.85/").expect("trailing slash");
        assert_eq!(a, b);
    }

    #[test]
    fn multi_parses_files() {
        let text = "#! element-ascii v1\n\n/stone/solid/706E6A/2600/16\n# 注释\n/bad/solid/0\n";
        let out = parse_multi(text);
        assert_eq!(out.len(), 2);
        assert!(out[0].is_ok());
        let (line_no, _) = out[1].as_ref().unwrap_err();
        assert_eq!(*line_no, 5);
    }

    /// 默认值必须与内核 `MaterialDef::default()` 完全一致——编码的默认
    /// 和内核的默认是同一个事实，不能让它们悄悄分叉。
    #[test]
    fn defaults_sync_with_material_def() {
        let d = crate::engine::material::MaterialDef::default();
        let s = ElementSpec::default();
        assert_eq!(s.color, d.color);
        assert_eq!(s.density, d.density);
        assert_eq!(s.color_variance, d.color_variance);
        assert_eq!(s.fall_speed, d.fall_speed);
        assert_eq!(s.move_chance, d.move_chance);
        assert_eq!(s.slide, d.slide);
        assert_eq!(s.dispersion, d.dispersion);
        assert_eq!(s.lifetime, d.lifetime);
        assert!(s.lifetime_into.is_empty() && d.lifetime_into.is_empty());
        assert_eq!(s.flammability, d.flammability);
        assert_eq!(s.acid_resist, d.acid_resist);
        assert_eq!(s.hardness, d.hardness);
        assert_eq!(s.conductive, d.conductive);
        assert_eq!(s.glow, d.glow);
    }
}
