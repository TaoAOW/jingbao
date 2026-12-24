//! 精灵图集（ASCII → 像素）。
//!
//! # 这是个什么东西
//!
//! 一张图集就是 `scripts/sprites/<名字>.txt` 里的一堆字符画，**不是 png**：
//!
//! ```text
//! ### meta
//! fps = 6
//!
//! ### palette
//! '.' = none
//! 'o' = #2c7a4b
//!
//! ### frame idle_0
//! ..ooooooo..
//! .oOOOOOOOo.
//! ```
//!
//! 解析规则（`docs/ASCII图集规范.md` 是权威版）：
//!
//! * `### meta` —— `键 = 值`，目前只认 `fps`；
//! * `### palette` —— `'字符' = #RRGGBB`（或 `none` 表示透明）；
//! * `### frame <名字>` —— 名字按 `<片段>_<序号>` 约定自动分组
//!   （`idle_0` / `idle_1` → 片段 `idle`）；
//! * 所有帧按**整张图集的最大宽 / 最大高**左上对齐，短的补透明。
//!
//! # 为什么解析放在 Rust 而不是 Python
//!
//! v0.2 之前是 `scripts/pixelart.py` 在 Python 侧解析、再把 RGBA 递给内核。
//! 那样热重载有个死角：Python 的 `sys.modules` 会缓存已经 import 过的模块，
//! 改了 `pixelart.py` 本身之后按 F5，模块不会重新执行 —— 改的解析逻辑不生效。
//!
//! 现在解析在内核：**每次 `bootstrap` 都重新读一遍 txt**，F5 必然生效；
//! Python 只负责「声明哪张图集 / 什么物理参数 / 什么行为」。
//! 这也和 ASCII 元素（`src/element_ascii.rs`）的做法保持一致。

use std::collections::HashMap;

/// 一帧：名字、所属片段、RGBA 像素。
#[derive(Clone, Debug)]
pub struct Frame {
    pub name: String,
    pub clip: String,
    /// 长度 = `w * h * 4`，A = 0 的像素就是透明。
    pub rgba: Vec<u8>,
}

/// 一张图集。
#[derive(Clone, Debug)]
pub struct Atlas {
    pub name: String,
    pub w: usize,
    pub h: usize,
    pub fps: f32,
    pub frames: Vec<Frame>,
}

impl Atlas {
    /// 某个片段里的帧序号；找不到就退回第 0 帧。
    pub fn clip_frames(&self, clip: &str) -> Vec<usize> {
        let v: Vec<usize> = self
            .frames
            .iter()
            .enumerate()
            .filter(|(_, f)| f.clip == clip)
            .map(|(i, _)| i)
            .collect();
        if v.is_empty() {
            vec![0]
        } else {
            v
        }
    }

    /// 有哪些片段（按出现顺序）。
    pub fn clips(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for f in &self.frames {
            if !out.iter().any(|c| c == &f.clip) {
                out.push(f.clip.clone());
            }
        }
        out
    }
}

/// 把 `_` 前的前缀当片段名：`idle_0` → `idle`；没有下划线就用整个名字。
fn clip_of(frame_name: &str) -> String {
    match frame_name.rsplit_once('_') {
        Some((head, tail)) if !head.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) => {
            head.to_string()
        }
        _ => frame_name.to_string(),
    }
}

fn parse_color(s: &str) -> Option<[u8; 4]> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("none") || s.is_empty() {
        return Some([0, 0, 0, 0]);
    }
    let hex = s.strip_prefix('#').unwrap_or(s);
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b, 255])
}

/// 解析 palette 的一行：`'o' = #2c7a4b   # 深绿描边`。
///
/// 注意键本身可能是 `=`（`'=' = #14251a` 是史莱姆的眼睛），
/// 所以**不能**简单地 `split_once('=')` —— 带引号的键要先按引号切。
fn parse_palette_line(line: &str) -> Option<(char, &str)> {
    let t = line.trim();
    if t.is_empty() {
        return None;
    }
    fn strip_comment<'a>(val: &'a str) -> &'a str {
        let val = val.trim();
        if let Some(rest) = val.strip_prefix('#') {
            match rest.find('#') {
                Some(i) => &val[..i + 1],
                None => val,
            }
        } else {
            val.split('#').next().unwrap_or(val).trim()
        }
    }
    if let Some(rest) = t.strip_prefix('\'').or_else(|| t.strip_prefix('"')) {
        let mut it = rest.chars();
        let ch = it.next()?;
        let after = it.as_str();
        let after = after
            .strip_prefix('\'')
            .or_else(|| after.strip_prefix('"'))
            .unwrap_or(after);
        let after = after.trim_start();
        let after = after.strip_prefix('=')?.trim_start();
        return Some((ch, strip_comment(after)));
    }
    let (k, v) = t.split_once('=')?;
    let ch = k.trim().chars().next()?;
    Some((ch, strip_comment(v)))
}

/// 解析一张图集。`label` 只用于报错（一般是文件名）。
pub fn parse(label: &str, text: &str) -> Result<Atlas, String> {
    let mut fps = 8.0f32;
    let mut palette: HashMap<char, [u8; 4]> = HashMap::new();
    palette.insert('.', [0, 0, 0, 0]);

    // 先原样收集，最后统一到最大宽高再转像素 —— 否则每帧尺寸不同，
    // 后面按 `w * h * 4` 取像素会错位。
    let mut raw_frames: Vec<(String, Vec<String>)> = Vec::new();
    let mut cur: Option<(String, Vec<String>)> = None;
    let mut in_meta = false;
    let mut in_palette = false;

    fn flush(cur: &mut Option<(String, Vec<String>)>, raw: &mut Vec<(String, Vec<String>)>) {
        if let Some((name, rows)) = cur.take() {
            if !rows.is_empty() {
                raw.push((name, rows));
            }
        }
    }

    for (lineno, raw) in text.lines().enumerate() {
        let line = raw.trim_end();
        if line.trim_start().starts_with("###") {
            flush(&mut cur, &mut raw_frames);
            in_meta = false;
            in_palette = false;
            let head = line.trim_start().trim_start_matches('#').trim();
            let mut it = head.splitn(2, char::is_whitespace);
            let kind = it.next().unwrap_or("").trim();
            let arg = it.next().unwrap_or("").trim().to_string();
            match kind {
                "meta" => in_meta = true,
                "palette" => in_palette = true,
                "frame" if !arg.is_empty() => cur = Some((arg, Vec::new())),
                _ => {}
            }
            continue;
        }
        if in_meta {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim() == "fps" {
                    if let Ok(f) = v.trim().parse::<f32>() {
                        if f > 0.0 {
                            fps = f;
                        }
                    }
                }
            }
        } else if in_palette {
            if let Some((ch, v)) = parse_palette_line(line) {
                match parse_color(v) {
                    Some(c) => {
                        palette.insert(ch, c);
                    }
                    None => {
                        return Err(format!(
                            "{label}:{}: 颜色 {:?} 看不懂（要 #RRGGBB 或 none）",
                            lineno + 1,
                            v
                        ))
                    }
                }
            }
        } else if let Some((name, rows)) = &mut cur {
            let _ = name;
            // 空行是**帧与帧之间的分隔**，不算像素行：透明用 '.' 表示，
            // 所以「空行」永远不是有意义的像素行（空格字符也没法进 palette）。
            if !line.is_empty() {
                rows.push(line.to_string());
            }
        }
    }
    flush(&mut cur, &mut raw_frames);

    if raw_frames.is_empty() {
        return Err(format!("{label}: 一帧都没有"));
    }

    let w = raw_frames
        .iter()
        .flat_map(|(_, rows)| rows.iter().map(|r| r.chars().count()))
        .max()
        .unwrap_or(0);
    let h = raw_frames
        .iter()
        .map(|(_, rows)| rows.len())
        .max()
        .unwrap_or(0);
    if w == 0 || h == 0 {
        return Err(format!("{label}: 帧里没有内容"));
    }

    let mut frames = Vec::with_capacity(raw_frames.len());
    for (name, rows) in raw_frames {
        let mut rgba = vec![0u8; w * h * 4];
        for (y, row) in rows.iter().enumerate() {
            for (x, ch) in row.chars().enumerate() {
                let c = match palette.get(&ch) {
                    Some(c) => *c,
                    None => {
                        return Err(format!(
                            "{label}: 帧 {name} 第 {} 行出现了没在 palette 里定义的字符 {ch:?}",
                            y + 1
                        ))
                    }
                };
                let o = (y * w + x) * 4;
                rgba[o..o + 4].copy_from_slice(&c);
            }
        }
        frames.push(Frame {
            name: name.clone(),
            clip: clip_of(&name),
            rgba,
        });
    }

    Ok(Atlas {
        name: String::new(),
        w,
        h,
        fps,
        frames,
    })
}
