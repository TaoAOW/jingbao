//! 无 GPU 的物理自检。
//!
//! 用 `--selftest` 启动就只跑这里：加载**真实的** `scripts/`，
//! 然后在纯 CPU 上推进元胞自动机，检查一批物理不变量。
//!
//! 为什么值得单独做这件事：这个项目的正确性几乎全在 `sim.rs` 的隐式规则里
//! ——「液体应该找平」「不该有悬空的粒子」「质量应该守恒」。这些东西
//! 用眼睛盯截图是发现不了的（或者要盯很久），但写成断言只要几毫秒。
//!
//! 用法：
//!
//! ```text
//! cargo run -- --selftest           # 跑全部场景
//! cargo run -- --selftest --verbose # 额外打印液面剖面
//! ```

use std::path::Path;

use pyo3::prelude::*;

use crate::engine::sim::{self, PyRequest};
use crate::engine::{Grid, MaterialId, World, ID_VOID};
use crate::rng::Rng;
use crate::script::{self, ScriptRuntime};

struct Report {
    passed: u32,
    failed: u32,
    failures: Vec<String>,
}

impl Report {
    fn new() -> Self {
        Self {
            passed: 0,
            failed: 0,
            failures: Vec::new(),
        }
    }

    fn check(&mut self, name: &str, ok: bool, detail: String) {
        if ok {
            self.passed += 1;
            println!("  [PASS] {name}  {detail}");
        } else {
            self.failed += 1;
            self.failures.push(format!("{name}: {detail}"));
            println!("  [FAIL] {name}  {detail}");
        }
    }
}

struct Harness<'a> {
    world: World,
    rt: &'a ScriptRuntime,
    rng: Rng,
    reqs: Vec<PyRequest>,
}

impl<'a> Harness<'a> {
    fn new(rt: &'a ScriptRuntime, w: usize, h: usize) -> Self {
        Self {
            world: World {
                grid: Grid::new(w, h),
                mats: rt.mats.clone(),
                // 自检不测音频和 UI 的运行时行为；场景 7/8 直接看 `rt` 上的
                // **加载期**注册结果（WAV 字节、UI 面板模型）。
                audio: crate::audio::Audio::new(),
                ui: crate::ui::UiModel::default(),
                sprites: crate::sprite::SpriteWorld::new(),
                spells: crate::spell::SpellWorld::default(),
                requests: Vec::new(),
                keys: crate::engine::Keys::default(),
                cursor: None,
                hud: String::new(),
            },
            rt,
            rng: Rng::new(0xC0FF_EE12),
            reqs: Vec::new(),
        }
    }

    fn id(&self, name: &str) -> MaterialId {
        self.world
            .mats
            .id(name)
            .unwrap_or_else(|| panic!("脚本里没有元素 {name:?}"))
    }

    fn step(&mut self, n: usize) {
        for _ in 0..n {
            self.reqs.clear();
            let World { grid, mats, .. } = &mut self.world;
            sim::step(
                grid,
                mats.defs(),
                &self.rt.reactions,
                &self.rt.slots,
                &mut self.rng,
                &mut self.reqs,
                usize::MAX,
                true,
            );
        }
    }

    /// 推进 `n` 步，返回期间「被移动的格子次数」总和。
    ///
    /// 这是判断沙盘**是否真的静下来**的唯一可靠指标：光看活跃 chunk 数会被
    /// halo 干扰，而 `moved` 直接反映有没有无用功。
    fn step_counted(&mut self, n: usize) -> u64 {
        let mut total = 0u64;
        for _ in 0..n {
            self.reqs.clear();
            let World { grid, mats, .. } = &mut self.world;
            total += sim::step(
                grid,
                mats.defs(),
                &self.rt.reactions,
                &self.rt.slots,
                &mut self.rng,
                &mut self.reqs,
                usize::MAX,
                true,
            )
            .moved;
        }
        total
    }

    fn paint(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, name: &str) {
        let id = self.id(name);
        let World { grid, mats, .. } = &mut self.world;
        grid.fill_rect(mats.defs(), x0, y0, x1, y1, id);
    }

    /// 围一圈石头盆：底部 4 行 + 左右各 3 列。
    fn build_basin(&mut self) {
        let w = self.world.grid.w as i32;
        let h = self.world.grid.h as i32;
        self.paint(0, h - 4, w - 1, h - 1, "stone");
        self.paint(0, 0, 2, h - 1, "stone");
        self.paint(w - 3, 0, w - 1, h - 1, "stone");
    }

    fn count_of(&self, name: &str) -> usize {
        let id = self.id(name);
        self.world.grid.count(id)
    }

    /// 每列中该元素最靠上的那一格（y 越小越高）。
    fn surface(&self, name: &str) -> Vec<Option<usize>> {
        let id = self.id(name);
        let g = &self.world.grid;
        (0..g.w)
            .map(|x| (0..g.h).find(|&y| g.get(x, y) == id))
            .collect()
    }

    /// 悬空格：该格是 `name`，正下方却是真空 —— 说明它本该掉下去。
    fn floating(&self, name: &str) -> usize {
        let id = self.id(name);
        let g = &self.world.grid;
        let mut n = 0;
        for y in 0..g.h.saturating_sub(1) {
            for x in 0..g.w {
                if g.get(x, y) == id && g.get(x, y + 1) == ID_VOID {
                    n += 1;
                }
            }
        }
        n
    }

    /// 被液体包裹的真空泡数量（四邻域全是该液体）。
    fn trapped_bubbles(&self, name: &str) -> usize {
        let id = self.id(name);
        let g = &self.world.grid;
        let mut n = 0;
        for y in 1..g.h.saturating_sub(1) {
            for x in 1..g.w.saturating_sub(1) {
                if g.get(x, y) != ID_VOID {
                    continue;
                }
                if g.get(x - 1, y) == id
                    && g.get(x + 1, y) == id
                    && g.get(x, y - 1) == id
                    && g.get(x, y + 1) == id
                {
                    n += 1;
                }
            }
        }
        n
    }

    fn active_chunks(&self) -> usize {
        self.world.grid.active_chunk_count()
    }

    fn total_chunks(&self) -> usize {
        self.world.grid.chunk_count()
    }

    /// 把一片区域画成 ASCII，诊断用。
    fn dump(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> String {
        let g = &self.world.grid;
        let names: Vec<String> = self.world.mats.names();
        let mut out = String::new();
        out.push_str("      ");
        for x in x0..=x1 {
            out.push(if x % 10 == 0 {
                char::from_digit((x / 10 % 10) as u32, 10).unwrap_or(' ')
            } else {
                ' '
            });
        }
        out.push('\n');
        for y in y0..=y1 {
            out.push_str(&format!("{y:>4}  "));
            for x in x0..=x1 {
                let n = names
                    .get(g.get(x, y) as usize)
                    .map(|s| s.as_str())
                    .unwrap_or("?");
                out.push(match n {
                    "air" => ' ',
                    "stone" => '#',
                    "sand" => ':',
                    "water" => '~',
                    "oil" => 'o',
                    "acid" => 'a',
                    "lava" => '@',
                    "fire" => '*',
                    "smoke" => '.',
                    "steam" => '%',
                    "wood" => 'W',
                    "plant" => 'p',
                    "virus" => 'v',
                    _ => '?',
                });
            }
            out.push('\n');
        }
        out
    }
}

fn profile_string(surface: &[Option<usize>]) -> String {
    let vals: Vec<i32> = surface.iter().filter_map(|v| v.map(|y| y as i32)).collect();
    if vals.is_empty() {
        return "(空)".into();
    }
    // 把每列的液面高度压缩成一行字符，方便肉眼看「阶梯」
    surface
        .iter()
        .map(|v| match v {
            None => ' ',
            Some(_) => {
                let top = vals.iter().copied().min().unwrap();
                let bottom = vals.iter().copied().max().unwrap();
                if bottom == top {
                    '='
                } else {
                    let t = (*v).unwrap() as i32;
                    let k = (t - top) * 9 / (bottom - top);
                    "123456789=".chars().nth(k as usize).unwrap_or('=')
                }
            }
        })
        .collect()
}

pub fn run(scripts_dir: &Path, verbose: bool) -> i32 {
    script::prepare_python();

    let rt = match script::bootstrap(scripts_dir) {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("[selftest] 脚本加载失败：{e}");
            return 2;
        }
    };

    println!("晶胞物理自检 —— 世界 120x80，元素表来自 {}", scripts_dir.display());
    println!(
        "脚本产出：{} 元素 / {} 反应 / {} 行为 / {} 钩子\n",
        rt.mats.len().saturating_sub(1),
        rt.reactions.total(),
        rt.behaviors.len(),
        rt.hook_count()
    );

    let mut r = Report::new();

    // =====================================================================
    // 场景 0：ASCII 元素编码 —— 每个 txt 都能解码、都是规范形式、往返一致，
    //         而且元素表与 txt 一一对应
    // =====================================================================
    println!("[场景 0] ASCII 元素编码（scripts/elements/*.txt）");
    {
        let files = script::collect_element_files(scripts_dir);
        let mut lines = 0usize;
        let mut errors: Vec<String> = Vec::new();
        let mut txt_names: Vec<String> = Vec::new();
        for f in &files {
            let text = std::fs::read_to_string(f).unwrap_or_else(|e| {
                errors.push(format!("读 {} 失败：{e}", f.display()));
                String::new()
            });
            for (i, raw) in text.lines().enumerate() {
                let line = raw.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                lines += 1;
                match crate::element_ascii::parse_line(line) {
                    Ok(spec) => {
                        txt_names.push(spec.name.clone());
                        let enc = crate::element_ascii::to_line(&spec);
                        if enc != line {
                            errors.push(format!("{}:{} 不是规范形式", f.display(), i + 1));
                        }
                        match crate::element_ascii::parse_line(&enc) {
                            Ok(spec2) if spec2 == spec => {}
                            _ => errors.push(format!("{}:{} 往返不一致", f.display(), i + 1)),
                        }
                    }
                    Err(e) => errors.push(format!("{}:{} {e}", f.display(), i + 1)),
                }
            }
        }
        let mut names: Vec<String> = rt
            .mats
            .defs()
            .iter()
            .filter(|d| d.id != ID_VOID)
            .map(|d| d.name.clone())
            .collect();
        names.sort();
        txt_names.sort();
        r.check(
            "ASCII 元素全部可解码且往返一致",
            errors.is_empty(),
            if errors.is_empty() {
                format!("{lines} 行")
            } else {
                errors.join("；")
            },
        );
        r.check(
            "ASCII 元素数量 >= 28",
            lines >= 28,
            format!("{lines} 行"),
        );
        r.check(
            "元素表与 txt 一一对应",
            names == txt_names,
            format!("元素表 {} 个 / txt {lines} 行", names.len()),
        );
    }

    // =====================================================================
    // 场景 0.5：外观表 —— 能解码、往返一致、明暗单调、坏输入必须报错
    // =====================================================================
    //
    // 外观表是「整张画面的配色由一张表决定」的那张表（见 src/look.rs）。
    // 它出错的症状和其它资产一样：**不报错，只是画面悄悄变丑**。
    // 所以这里盯四件事：解析得住、写回再读不漂移、明暗不倒挂、坏输入不静默通过。
    println!("[场景 0.5] 外观表（scripts/palette/look.txt）");
    {
        let path = scripts_dir.join("palette").join("look.txt");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        match crate::look::decode(&text) {
            Ok(l) => {
                r.check(
                    "外观表可解码",
                    true,
                    format!("{} · {} 档光", l.name, l.ramp.len()),
                );
                // 往返：encode → decode 必须原样回来。格式一漂移，热重载就会
                // 出现「同一份文件两次读出来的观感不一样」这种最难查的 bug。
                let back = crate::look::decode(&crate::look::encode(&l));
                let same = matches!(&back, Ok(b) if b == &l);
                r.check(
                    "外观表往返一致",
                    same,
                    match &back {
                        Ok(b) => format!("{} 档", b.ramp.len()),
                        Err(e) => e.clone(),
                    },
                );
                // 明暗单调：亮处的光不能比暗处更暗，否则画面会出现「反相」的
                // 鬼影（越深越亮），这在一张地图上看不出来，得靠断言。
                let mut mono = true;
                let mut prev = -1.0f32;
                let mut x = 0.2f32;
                while x <= 1.3 {
                    let g = l.light(x)[1];
                    if g < prev - 1e-4 {
                        mono = false;
                        break;
                    }
                    prev = g;
                    x += 0.05;
                }
                r.check("外观表的明暗单调不减", mono, String::new());
                // 文件里所有预置都要能单独解出来（active 只决定用哪一套）
                let names: Vec<&str> = text
                    .lines()
                    .filter_map(|ln| ln.trim().strip_prefix("### look "))
                    .map(str::trim)
                    .collect();
                let all_ok = !names.is_empty()
                    && names.iter().all(|n| crate::look::decode_named(&text, n).is_ok());
                r.check(
                    "外观表的每一套都能解出来",
                    all_ok && names.contains(&l.name.as_str()),
                    format!("{} 套：{}", names.len(), names.join(" / ")),
                );
            }
            Err(e) => r.check("外观表可解码", false, e),
        }

        // 坏输入必须报错。这四条都是「不报错就会静默毁掉整张画面」的写法。
        let bad = [
            ("缺 ramp", "### look a\ngain = 1\n"),
            ("x 不递增", "### look a\n### ramp\n0.8 CCCCCC\n0.4 666666\n"),
            ("未知键", "### look a\nglow = 3\n### ramp\n0.4 666666\n0.8 CCCCCC\n"),
            ("颜色长度错", "### look a\n### ramp\n0.4 66\n0.8 CCCCCC\n"),
        ];
        let missed: Vec<&str> = bad
            .iter()
            .filter(|(_, src)| crate::look::decode(src).is_ok())
            .map(|(why, _)| *why)
            .collect();
        r.check(
            "外观表的坏输入都会报错",
            missed.is_empty(),
            if missed.is_empty() {
                format!("{} 类", bad.len())
            } else {
                missed.join(" / ")
            },
        );

        // 兜底外观必须是「中性」的：文件缺失时画面不该突然变成某种风格。
        let d = crate::look::Look::default();
        let g = d.light(0.8)[1];
        r.check(
            "内置默认外观是中性的",
            (g - 0.8).abs() < 0.02,
            format!("light(0.8) = {g:.3}"),
        );
    }

    // =====================================================================
    // 场景 0.6：光照传播 —— 光从开口进来、沿洞道衰减、固体挡光
    // =====================================================================
    //
    // 这一层的症状同样是「不报错、只是画面悄悄变错」：光穿墙、光不衰减、
    // 或者根本进不了洞，都不会让任何东西崩掉，只会让洞穴看起来像贴纸。
    println!("[场景 0.6] 光照传播（src/light.rs）");
    {
        use crate::engine::Grid;
        let defs = rt.mats.defs();
        // 这个场景量的是**漫射光**（沿洞道渗进来的那一层），所以把方向光关掉，
        // 免得影子的衰减混进测量里 —— 方向光在场景 0.7 单独测。
        let look = crate::look::Look {
            sun_x: 0,
            sun_y: 0,
            ..crate::look::Look::default()
        };
        let stone = rt.mats.id_or_void("stone");

        // 一块 60×40 的板子：y=10 铺一层石头，只留左边 9 列不铺，
        // 也就是「一个带缺口的屋顶」。缺口在左上，光只能从那里漏下去。
        let (w, h) = (60usize, 40usize);
        let mut g = Grid::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let solid = y == 10 && x > 8;
                g.set(defs, x, y, if solid { stone } else { ID_VOID });
            }
        }
        let mut lf = crate::light::LightField::default();
        lf.rebuild(&g, defs, &look, 0, 0, w, h);

        let sky = lf.lit(30, 3);
        let near = lf.lit(6, 20);
        let far = lf.lit(55, 20);

        println!("  光照：露天 {sky:.2} / 屋里靠缺口 {near:.2} / 屋里最远 {far:.2}");
        r.check(
            "露天的空气是满强度",
            (sky - 1.0).abs() < 0.011,
            format!("{sky:.2}"),
        );
        r.check(
            "光能穿过缺口进到屋里（屋里 > 0）",
            near > 0.05 && far > 0.0,
            format!("近 {near:.2} / 远 {far:.2}"),
        );
        r.check(
            "离缺口越远越暗（沿洞道衰减）",
            near > far + 0.05,
            format!("近 {near:.2} / 远 {far:.2}"),
        );
        // 固体挡光，但它自己要被照亮：取**正上方**那一格的光。
        let roof_top = lf.lit(30, 9); // 屋顶上面的空气（露天）
        let roof_cell = lf.lit(30, 10); // 屋顶那一格石头
        let under = lf.lit(30, 11); // 屋顶下面的空气
        r.check(
            "石头的受光面取正上方空气的光",
            (roof_cell - roof_top).abs() < 0.02,
            format!("石头 {roof_cell:.2} / 上方空气 {roof_top:.2}"),
        );
        r.check(
            "光不会穿墙（屋顶下面的空气不是满光）",
            under > 0.0 && under < roof_top - 0.2,
            format!("屋顶下 {under:.2} / 露天 {roof_top:.2}"),
        );
    }

    // =====================================================================
    // 场景 0.7：精灵图集（scripts/sprites/*.txt）
    // =====================================================================
    //
    // 图集的症状同样是「不报错、只是画错」：调色板注释没剥掉、帧没对齐、
    // 透明字符被当成实色 —— 都不会崩，只会让精灵变成一团马赛克。
    println!("[场景 0.7] 精灵图集（src/sprite/atlas.rs）");
    {
        let sample = "### meta\nfps = 6\n\n### palette\n'.' = none\n'o' = #112233   # 行尾注释\n'=' = #445566\n\n### frame idle_0\n.o.\n.o.\n\n### frame idle_1\n...\n.o.\n";
        match crate::sprite::atlas::parse("sample", sample) {
            Ok(a) => {
                r.check(
                    "图集解析出 2 帧",
                    a.frames.len() == 2,
                    format!("{} 帧", a.frames.len()),
                );
                r.check(
                    "帧尺寸取整张图集的最大宽高",
                    a.w == 3 && a.h == 2,
                    format!("{}x{}", a.w, a.h),
                );
                r.check(
                    "帧名按 <clip>_<n> 自动分组",
                    a.clips() == vec!["idle".to_string()],
                    format!("{:?}", a.clips()),
                );
                // (1,0) 是 'o' → #112233 不透明；调色板行尾的注释必须被剥掉
                r.check(
                    "调色板生效且行尾注释被剥掉",
                    a.frames[0].rgba[4] == 0x11
                        && a.frames[0].rgba[5] == 0x22
                        && a.frames[0].rgba[6] == 0x33
                        && a.frames[0].rgba[7] == 255,
                    format!("{:?}", &a.frames[0].rgba[4..8]),
                );
                r.check(
                    "'.' 是透明（alpha = 0）",
                    a.frames[0].rgba[3] == 0,
                    format!("{}", a.frames[0].rgba[3]),
                );
            }
            Err(e) => r.check("图集能解析", false, e),
        }

        let bad = "### palette\n'o' = #112233\n### frame a\n.oX.\n";
        r.check(
            "调色板里没定义的字符必须报错",
            crate::sprite::atlas::parse("bad", bad).is_err(),
            "期望 Err".to_string(),
        );
    }

    // =====================================================================
    // 场景 0.8：方向光（太阳）—— 影子落在背光侧，并且会随距离恢复
    // =====================================================================
    //
    // 这一层最容易「看起来对、其实错了」：影子方向反了、影子无限长、
    // 或者影子压根没出现（被漫射光填平了）。三种都不会报错。
    println!("[场景 0.8] 方向光与影子（src/light.rs 的 direct_pass）");
    {
        use crate::engine::Grid;
        let defs = rt.mats.defs();
        let stone = rt.mats.id_or_void("stone");
        let look = crate::look::Look {
            sun_x: -1,
            sun_y: -1,
            sun_len: 22,
            bounce: 0.35,
            ..crate::look::Look::default()
        };

        // 一块悬在空中的石头（4×2），四周全是空气。
        let (w, h) = (80usize, 60usize);
        let mut g = Grid::new(w, h);
        for y in 20..22 {
            for x in 38..42 {
                g.set(defs, x, y, stone);
            }
        }
        let mut lf = crate::light::LightField::default();
        lf.rebuild(&g, defs, &look, 0, 0, w, h);

        // 太阳在左上 → 光朝右下走 → 影子落在方块的**右下方**。
        let up_left = lf.lit(34, 16); // 方块左上方：晒得到
        let below = lf.lit(44, 24); // 方块右下方：影子最黑处
        let far = lf.lit(58, 38); // 再沿光线走 14 格：应该恢复了一些
        println!("  光照：左上(晒到) {up_left:.2} / 右下(影子) {below:.2} / 更远 {far:.2}");
        r.check(
            "背光侧（右下）比受光侧（左上）明显暗",
            below < up_left - 0.2,
            format!("{below:.2} vs {up_left:.2}"),
        );
        r.check(
            "影子沿光线方向逐渐恢复（不是无限长的一条黑带）",
            far > below + 0.05 && far < up_left + 0.01,
            format!("近 {below:.2} → 远 {far:.2} → 晒到 {up_left:.2}"),
        );
    }

    // =====================================================================
    // 场景 0.9：材质影响精灵（水浮 / 岩浆烧死）
    // =====================================================================
    //
    // 这一层没有血量、没有伤害判定：精灵只是「被介质改变运动」，以及
    // 「在岩浆/火里待久了会死」。死掉时会在原地留 9 格火 —— 那 9 格火
    // 是 `step` 攒成事件、由调用方写进网格的（`SpriteWorld::ignite`）。
    println!("[场景 0.9] 材质影响精灵（src/sprite/mod.rs）");
    {
        use crate::engine::Grid;
        let defs = rt.mats.defs();
        let stone = rt.mats.id_or_void("stone");
        let water = rt.mats.id_or_void("water");
        let lava = rt.mats.id_or_void("lava");
        let (w, h) = (48usize, 36usize);

        let atlas = crate::sprite::Atlas {
            name: "t".into(),
            w: 1,
            h: 1,
            fps: 8.0,
            frames: vec![crate::sprite::atlas::Frame {
                name: "idle_0".into(),
                clip: "idle".into(),
                rgba: vec![255, 255, 255, 255],
            }],
        };
        let def = crate::sprite::SpriteDef {
            name: "t".into(),
            atlas: "t".into(),
            fps: 0.0,
            gravity: 520.0,
            walk: 0.0,
            jump: 0.0,
            size: (1.0, 1.0),
            step: 0.5,
            ai: crate::sprite::Ai::None,
            hp: 0.0,
            damage: 0.0,
            team: crate::sprite::Team::Neutral,
        };

        // ---- 水缸：底部石头，10..=30 行是水 ----
        let mut g = Grid::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let id = if y >= 31 {
                    stone
                } else if y >= 10 {
                    water
                } else {
                    ID_VOID
                };
                g.set(defs, x, y, id);
            }
        }
        let mut sw = crate::sprite::SpriteWorld::new();
        sw.set_assets(vec![atlas.clone()], vec![def.clone()]);
        let sid = sw.spawn("t", 20.0, 4.0).expect("水缸里生成精灵");
        for _ in 0..240 {
            sw.step(&g, defs, 1.0 / 60.0);
        }
        match sw.get(sid) {
            Some(s) => {
                r.check(
                    "掉进水里会浮起来（不会沉底）",
                    s.alive && s.y < 24.0,
                    format!("y = {:.1}（水面 10，缸底 31）", s.y),
                );
                r.check(
                    "泡在水里会置上 wet 标记（脚本用 w.sprite_in_water 读它）",
                    s.wet,
                    format!("wet = {}", s.wet),
                );
            }
            None => r.check("掉进水里会浮起来（不会沉底）", false, "精灵消失了".into()),
        }

        // ---- 岩浆：底部石头，20..=30 是岩浆 ----
        let mut g2 = Grid::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let id = if y >= 31 {
                    stone
                } else if y >= 20 {
                    lava
                } else {
                    ID_VOID
                };
                g2.set(defs, x, y, id);
            }
        }
        let mut sw2 = crate::sprite::SpriteWorld::new();
        sw2.set_assets(vec![atlas], vec![def]);
        let sid2 = sw2.spawn("t", 20.0, 14.0).expect("岩浆上生成精灵");
        let mut died_at = None;
        for i in 0..240 {
            sw2.step(&g2, defs, 1.0 / 60.0);
            let alive = sw2.get(sid2).is_some();
            if !alive {
                died_at = Some(i);
                break;
            }
        }
        r.check(
            "在岩浆里待久了会烧死",
            died_at.is_some(),
            format!("{} 步后死亡", died_at.map(|i| i as f64 / 60.0).unwrap_or(-1.0)),
        );
        r.check(
            "烧死时留下火（ignite 事件非空）",
            !sw2.ignite.is_empty(),
            format!("{} 格", sw2.ignite.len()),
        );
    }

    // =====================================================================
    // 场景 1.0：战斗（弹丸伤害 / 接触伤害）
    // =====================================================================
    //
    // 这一层最容易「看起来对、其实没接上」：弹丸能飞但打不到人、
    // 敌人贴脸却不掉血。两条都写成断言。
    println!("[场景 1.0] 战斗：弹丸与接触伤害（src/sprite/mod.rs）");
    {
        use crate::engine::Grid;
        let defs = rt.mats.defs();
        let stone = rt.mats.id_or_void("stone");
        let at = crate::sprite::Atlas {
            name: "c".into(),
            w: 1,
            h: 1,
            fps: 8.0,
            frames: vec![crate::sprite::atlas::Frame {
                name: "idle_0".into(),
                clip: "idle".into(),
                rgba: vec![255, 255, 255, 255],
            }],
        };
        let mk = |name: &str, team: crate::sprite::Team| crate::sprite::SpriteDef {
            name: name.into(),
            atlas: "c".into(),
            fps: 0.0,
            gravity: 520.0,
            walk: 0.0,
            jump: 0.0,
            size: (1.0, 1.0),
            step: 0.5,
            ai: crate::sprite::Ai::None,
            hp: 50.0,
            damage: 5.0,
            team,
        };

        // ---- 弹丸 ----
        let mut g = Grid::new(40, 30);
        for x in 0..40 {
            g.set(defs, x, 25, stone);
        }
        let mut sw = crate::sprite::SpriteWorld::new();
        sw.set_assets(
            vec![at.clone()],
            vec![
                mk("p", crate::sprite::Team::Player),
                mk("e", crate::sprite::Team::Enemy),
            ],
        );
        let _pid = sw.spawn("p", 10.0, 5.0).expect("玩家");
        let eid = sw.spawn("e", 10.0, 8.0).expect("敌人");
        let fired = sw.cast(0.0, 1.0, 220.0, 50.0, 0, [255, 255, 255]);
        for _ in 0..10 {
            sw.step(&g, defs, 1.0 / 60.0);
        }
        let e_dead = sw.get(eid).is_none();
        r.check(
            "火花弹能打死敌人（弹丸 → 阵营判定 → 扣血）",
            fired && e_dead,
            format!("fired={fired} enemy_dead={e_dead}"),
        );

        // ---- 接触伤害 ----
        let mut sw2 = crate::sprite::SpriteWorld::new();
        sw2.set_assets(
            vec![at],
            vec![
                mk("p", crate::sprite::Team::Player),
                mk("e", crate::sprite::Team::Enemy),
            ],
        );
        let pid2 = sw2.spawn("p", 10.0, 5.0).expect("玩家");
        let _ = sw2.spawn("e", 10.0, 5.0).expect("敌人"); // 直接叠在一起
        // 3 秒：出生有 1.5 秒保护，之后敌人 0.8 秒咬一口 —— 90 步（1.5s）
        // 恰好只够走完保护期，一滴血都不会掉（这条断言最初就是这么挂的）。
        for _ in 0..180 {
            sw2.step(&g, defs, 1.0 / 60.0);
        }
        let php = sw2.player_hp().map(|(h, _)| h).unwrap_or(0.0);
        r.check(
            "敌人贴脸会让玩家掉血（接触伤害 + 冷却）",
            pid2 != 0 && php < 50.0,
            format!("hp = {php:.0} / 50"),
        );
    }

    // =====================================================================
    // 场景 1.1：运行时注册精灵（AI 工坊造物）
    // =====================================================================
    //
    // 工坊的链路是：生成 ASCII 图集文本 → 运行时解析 → 注册类型 → spawn。
    // 最容易悄悄坏的是最后一步「F5 之后造物还在不在」——这里直接断言。
    println!("[场景 1.1] 运行时注册精灵（AI 工坊造物）");
    {
        let text = "### meta\nfps = 6\n\n### palette\n'.' = none\n'o' = #112233\n'=' = #ffffff\n\n### frame idle_0\n.o.\n.o.\n";
        let mut at = crate::sprite::atlas::parse("forged", text).expect("工坊图集能解析");
        at.name = "forged".into();
        let mut sw = crate::sprite::SpriteWorld::new();
        sw.add_runtime_atlas(at);
        sw.add_runtime_def(crate::sprite::SpriteDef {
            name: "forged".into(),
            atlas: "forged".into(),
            fps: 0.0,
            gravity: 520.0,
            walk: 0.0,
            jump: 0.0,
            size: (3.0, 2.0),
            step: 0.5,
            ai: crate::sprite::Ai::None,
            hp: 20.0,
            damage: 5.0,
            team: crate::sprite::Team::Enemy,
        });
        let id = sw.spawn("forged", 5.0, 5.0);
        r.check(
            "运行时注册的精灵能生成",
            id.is_some(),
            format!("id = {id:?}"),
        );
        // 模拟 F5：磁盘上并没有 forged 这个定义，重载只能靠运行时保留。
        sw.reload(Vec::new(), Vec::new());
        r.check(
            "热重载不会清掉工坊造物（运行时资产单独留底）",
            sw.def("forged").is_some() && id.map(|i| sw.get(i).is_some()).unwrap_or(false),
            "reload 后定义与实例都还在".to_string(),
        );
    }

    // =====================================================================
    // 场景 1.2：受击反馈（伤害数字 / 闪白 / 抖屏 / 顿帧）
    // =====================================================================
    //
    // 「打击感」最容易做成自嗨：数字没冒、闪白没置、抖屏为 0。
    // 这四条断言把反馈链路上的每一环都钉住。
    println!("[场景 1.2] 受击反馈（伤害数字与打击感）");
    {
        use crate::engine::Grid;
        let defs = rt.mats.defs();
        let stone = rt.mats.id_or_void("stone");
        let at = crate::sprite::Atlas {
            name: "h".into(),
            w: 1,
            h: 1,
            fps: 8.0,
            frames: vec![crate::sprite::atlas::Frame {
                name: "idle_0".into(),
                clip: "idle".into(),
                rgba: vec![255, 255, 255, 255],
            }],
        };
        let mk = |name: &str, team: crate::sprite::Team| crate::sprite::SpriteDef {
            name: name.into(),
            atlas: "h".into(),
            fps: 0.0,
            gravity: 520.0,
            walk: 0.0,
            jump: 0.0,
            size: (1.0, 1.0),
            step: 0.5,
            ai: crate::sprite::Ai::None,
            hp: 50.0,
            damage: 5.0,
            team,
        };
        let mut g = Grid::new(40, 30);
        for x in 0..40 {
            g.set(defs, x, 25, stone);
        }
        let mut sw = crate::sprite::SpriteWorld::new();
        sw.set_assets(
            vec![at],
            vec![
                mk("p", crate::sprite::Team::Player),
                mk("e", crate::sprite::Team::Enemy),
            ],
        );
        let _pid = sw.spawn("p", 10.0, 5.0).expect("玩家");
        let eid = sw.spawn("e", 10.0, 8.0).expect("敌人");
        sw.cast(0.0, 1.0, 220.0, 12.0, 0, [255, 255, 255]);
        // events / hitstop 都是「本 tick」的：必须在命中那一步之后立刻读，
        // 多跑几步它们已经被下一步清掉了（这条最初就是这么挂的）。
        let mut bolt_amount = 0.0f32;
        let mut saw_bolt = false;
        let mut max_shake = 0.0f32;
        let mut max_hitstop = 0.0f32;
        let mut flashed = false;
        for _ in 0..10 {
            sw.step(&g, defs, 1.0 / 60.0);
            if let Some(e) = sw
                .events
                .iter()
                .find(|e| e.kind == crate::sprite::DamageKind::Bolt)
            {
                saw_bolt = true;
                bolt_amount = e.amount;
            }
            max_shake = max_shake.max(sw.shake);
            max_hitstop = max_hitstop.max(sw.hitstop);
            if sw.get(eid).map(|s| s.flash > 0.0).unwrap_or(false) {
                flashed = true;
            }
        }
        r.check(
            "命中产生 Bolt 类型事件（带数值）",
            saw_bolt && bolt_amount >= 11.0,
            format!("saw={saw_bolt} amount={bolt_amount}"),
        );
        r.check(
            "命中冒出伤害数字（值 = 12）",
            sw.floaters.iter().any(|f| f.value == 12),
            format!(
                "飘字 = {:?}",
                sw.floaters.iter().map(|f| f.value).collect::<Vec<_>>()
            ),
        );
        r.check(
            "命中让目标闪白、屏幕抖动、进入顿帧",
            flashed && max_shake > 0.0 && max_hitstop > 0.0,
            format!("flash={flashed} shake={max_shake:.2} hitstop={max_hitstop:.3}"),
        );
        // 不同伤害类型颜色必须不同（飘字靠颜色区分来源）
        let c1 = crate::sprite::DamageKind::Bolt.color();
        let c2 = crate::sprite::DamageKind::Fire.color();
        let c3 = crate::sprite::DamageKind::Contact.color();
        r.check(
            "不同伤害类型颜色不同",
            c1 != c2 && c2 != c3 && c1 != c3,
            format!("{c1:?} / {c2:?} / {c3:?}"),
        );
    }

    // =====================================================================
    // 场景 1.3：迈台阶 —— 能迈多高按「自身身高 × step 比例」算
    // =====================================================================
    //
    // 这条断言钉住的是「不同生物有不同腿长」：同一道 2 格高的台阶，
    // 6 格高的大个子（0.5 → 最多 3 格）直接走过去，
    // 2 格高的小个子（0.5 → 最多 1 格）被挡在原地。
    println!("[场景 1.3] 迈台阶：身高比例决定能迈多高（src/sprite/mod.rs）");
    {
        use crate::engine::Grid;
        let defs = rt.mats.defs();
        let stone = rt.mats.id_or_void("stone");
        let at = crate::sprite::Atlas {
            name: "s".into(),
            w: 1,
            h: 1,
            fps: 8.0,
            frames: vec![crate::sprite::atlas::Frame {
                name: "idle_0".into(),
                clip: "idle".into(),
                rgba: vec![255, 255, 255, 255],
            }],
        };
        let mk = |name: &str, w: f32, h: f32, step: f32| crate::sprite::SpriteDef {
            name: name.into(),
            atlas: "s".into(),
            fps: 0.0,
            gravity: 520.0,
            walk: 0.0,
            jump: 0.0,
            size: (w, h),
            step,
            ai: crate::sprite::Ai::None,
            hp: 0.0,
            damage: 0.0,
            team: crate::sprite::Team::Neutral,
        };

        // 地形：地面在 30 行；x >= 20 处起一个 2 格高的台阶（28..29 行是石头）。
        let build_ground = || {
            let mut g = Grid::new(48, 36);
            for y in 0..36 {
                for x in 0..48 {
                    let id = if y >= 30 {
                        stone
                    } else if y >= 28 && x >= 20 {
                        stone
                    } else {
                        ID_VOID
                    };
                    g.set(defs, x, y, id);
                }
            }
            g
        };

        // ---- 大个子：6 格高 × 0.5 → 最多迈 3 格 → 2 格台阶直接走过去 ----
        let g = build_ground();
        let mut sw = crate::sprite::SpriteWorld::new();
        sw.set_assets(vec![at.clone()], vec![mk("tall", 4.0, 6.0, 0.5)]);
        let sid = sw.spawn("tall", 8.0, 24.0).expect("大个子");
        for _ in 0..30 {
            sw.step(&g, defs, 1.0 / 60.0); // 先站稳
        }
        if let Some(s) = sw.get_mut(sid) {
            s.vx = 40.0;
        }
        for _ in 0..60 {
            sw.step(&g, defs, 1.0 / 60.0);
        }
        let tall = sw.get(sid);
        r.check(
            "大个子（6 格高）直接迈过 2 格台阶",
            tall.map(|s| s.x > 22.0 && s.grounded).unwrap_or(false),
            format!(
                "x = {:.1}，grounded = {}",
                tall.map(|s| s.x).unwrap_or(-1.0),
                tall.map(|s| s.grounded).unwrap_or(false)
            ),
        );

        // ---- 小个子：2 格高 × 0.5 → 最多迈 1 格 → 被同一道台阶挡住 ----
        let g2 = build_ground();
        let mut sw2 = crate::sprite::SpriteWorld::new();
        sw2.set_assets(vec![at], vec![mk("small", 2.0, 2.0, 0.5)]);
        let sid2 = sw2.spawn("small", 8.0, 28.0).expect("小个子");
        for _ in 0..30 {
            sw2.step(&g2, defs, 1.0 / 60.0);
        }
        if let Some(s) = sw2.get_mut(sid2) {
            s.vx = 40.0;
        }
        for _ in 0..60 {
            sw2.step(&g2, defs, 1.0 / 60.0);
        }
        let small = sw2.get(sid2);
        r.check(
            "小个子（2 格高）被 2 格台阶挡住（停下来，不是跳过去）",
            small.map(|s| s.x < 19.5 && s.vx == 0.0).unwrap_or(false),
            format!(
                "x = {:.1}，vx = {:.1}",
                small.map(|s| s.x).unwrap_or(-1.0),
                small.map(|s| s.vx).unwrap_or(-1.0)
            ),
        );

        // ---- 平地上行走不受影响（台阶逻辑不该吃掉普通移动） ----
        let mut g3 = Grid::new(48, 36);
        for y in 0..36 {
            for x in 0..48 {
                g3.set(defs, x, y, if y >= 30 { stone } else { ID_VOID });
            }
        }
        let mut sw3 = crate::sprite::SpriteWorld::new();
        sw3.set_assets(
            vec![crate::sprite::Atlas {
                name: "s".into(),
                w: 1,
                h: 1,
                fps: 8.0,
                frames: vec![crate::sprite::atlas::Frame {
                    name: "idle_0".into(),
                    clip: "idle".into(),
                    rgba: vec![255, 255, 255, 255],
                }],
            }],
            vec![mk("walk", 2.0, 2.0, 0.5)],
        );
        let sid3 = sw3.spawn("walk", 8.0, 28.0).expect("平地行走");
        for _ in 0..30 {
            sw3.step(&g3, defs, 1.0 / 60.0);
        }
        if let Some(s) = sw3.get_mut(sid3) {
            s.vx = 40.0;
        }
        for _ in 0..60 {
            sw3.step(&g3, defs, 1.0 / 60.0);
        }
        let walker = sw3.get(sid3);
        r.check(
            "平地上普通行走不受影响",
            walker.map(|s| s.x > 30.0 && s.grounded).unwrap_or(false),
            format!(
                "x = {:.1}，grounded = {}",
                walker.map(|s| s.x).unwrap_or(-1.0),
                walker.map(|s| s.grounded).unwrap_or(false)
            ),
        );
    }

    // =====================================================================
    // 场景 1.4：法术（火球 / 天雷 / 冰锥 / 毒气 / 树木 / 黑洞）
    // =====================================================================
    println!("[场景 1.4] 法术：火球 / 天雷 / 冰锥 / 毒气 / 树木 / 黑洞");
    {
        use crate::engine::Grid;
        let defs = rt.mats.defs();
        let stone = rt.mats.id_or_void("stone");
        let fire = rt.mats.id_or_void("fire");
        let ice = rt.mats.id("ice").unwrap_or(fire);
        let wood = rt.mats.id("wood").unwrap_or(ice);
        let plant = rt.mats.id("plant").unwrap_or(wood);
        let virus = rt.mats.id("virus").unwrap_or(fire);
        let mut g = Grid::new(80, 40);
        for x in 0..80 {
            g.set(defs, x, 30, stone);
        }

        let mut sp = crate::spell::SpellWorld::default();
        sp.fire_id = fire;
        sp.ice_id = ice;
        sp.wood_id = wood;
        sp.plant_id = plant;
        sp.virus_id = virus;

        // 火球
        sp.cast_fireball(10.0, 5.0, 0.0, 1.0);
        let mut burned = 0usize;
        for _ in 0..150 {
            sp.step(&g, defs, 1.0 / 60.0);
            burned += std::mem::take(&mut sp.ignite).len();
            for (x, y, id) in std::mem::take(&mut sp.paint) {
                if x >= 0 && y >= 0 && (x as usize) < g.w && (y as usize) < g.h {
                    g.set(defs, x as usize, y as usize, id);
                }
            }
            std::mem::take(&mut sp.clear);
        }
        r.check(
            "火球撞地爆炸并点燃一片",
            burned > 40 && sp.fireballs.is_empty(),
            format!("点燃 {burned} 格"),
        );

        // 天雷
        sp.cast_thunder(25.0, 29.0);
        sp.step(&g, defs, 1.0 / 60.0);
        let flash = sp.flash;
        let zaps = sp.zaps.len();
        let ign = std::mem::take(&mut sp.ignite).len();
        // 伤害也要断言：重写法术模块时「只保留了闪电视觉、漏了 hits」，
        // 表现就是「雷劈下来不掉血」—— 这条断言就是防它再回来。
        let bolt_hit = sp
            .hits
            .iter()
            .any(|h| h.4 == crate::sprite::DamageKind::Bolt && h.3 >= 60.0);
        r.check(
            "天雷：闪光 + 燃烧 + 造成伤害",
            flash > 0.5 && zaps > 0 && ign > 10 && bolt_hit,
            format!("flash={flash:.2} zaps={zaps} 点燃={ign} 伤害={bolt_hit}"),
        );

        // 冰锥：从地面往上长
        sp.cast_spike(40.0, 29.0);
        let mut ice_n = 0usize;
        for _ in 0..40 {
            sp.step(&g, defs, 1.0 / 60.0);
            ice_n += std::mem::take(&mut sp.paint).len();
            std::mem::take(&mut sp.clear);
            std::mem::take(&mut sp.ignite);
        }
        r.check("大冰锥：从地面长出一根冰刺", ice_n > 40, format!("{ice_n} 格冰"));

        // 毒气团
        sp.hits.clear();
        sp.paint.clear();
        sp.cast_gas(55.0, 20.0);
        let gas_n = sp.paint.len();
        for _ in 0..30 {
            sp.step(&g, defs, 1.0 / 60.0);
        }
        let gas_hits = sp.hits.iter().filter(|h| h.4 == crate::sprite::DamageKind::Acid).count();
        r.check(
            "毒气团：喷出毒雾并持续伤害",
            gas_n > 90 && gas_hits == 2,
            format!("{gas_n} 格毒气，30 步内 {gas_hits} 次伤害"),
        );

        // 生长树木
        sp.cast_tree(65.0, 29.0);
        let mut tree_n = 0usize;
        for _ in 0..90 {
            sp.step(&g, defs, 1.0 / 60.0);
            tree_n += std::mem::take(&mut sp.paint).len();
            std::mem::take(&mut sp.clear);
            std::mem::take(&mut sp.ignite);
        }
        r.check("生长树木：长出树干与树冠", tree_n > 40, format!("{tree_n} 格木头/叶子"));

        // 小黑洞：清空格子
        sp.cast_hole(30.0, 29.0);
        let mut cleared = 0usize;
        for _ in 0..70 {
            sp.step(&g, defs, 1.0 / 60.0);
            cleared += std::mem::take(&mut sp.clear).len();
            std::mem::take(&mut sp.paint);
            std::mem::take(&mut sp.ignite);
        }
        r.check("小黑洞：把范围里的元素清掉", cleared > 100, format!("清掉 {cleared} 格"));
    }

    // 场景 1：液体必须找平
    // =====================================================================
    println!("[场景 1] 一团水从左上角落下，应该铺成水平液面");
    {
        let mut h = Harness::new(&rt, 120, 80);
        h.build_basin();
        h.paint(4, 4, 40, 40, "water");
        let before = h.count_of("water");
        h.step(4000);

        let surface = h.surface("water");
        let tops: Vec<usize> = surface.iter().filter_map(|v| *v).collect();
        let spread = tops.iter().max().unwrap() - tops.iter().min().unwrap();
        let flat_cols = tops.len();
        let expected_cols = 37usize; // 水的初始宽度
        let after = h.count_of("water");

        println!("  水面剖面: {}", profile_string(&surface));
        println!(
            "  有水的列 {} / 预期 {}，液面高低差 {} 格，活跃 chunk {}/{}, 悬空格 {}",
            flat_cols,
            expected_cols,
            spread,
            h.active_chunks(),
            h.total_chunks(),
            h.floating("water")
        );

        r.check(
            "水质量守恒",
            before == after,
            format!("{before} -> {after}"),
        );
        // 液面落差：真实流体在盆里应几乎水平。允许 3 格（元胞近似 + 石头边界）
        r.check(
            "液面找平（高低差 <= 3 格）",
            spread <= 3,
            format!("实际 {spread} 格"),
        );
        // 铺开宽度应接近初始宽度（体积守恒）
        r.check(
            "水体铺开（覆盖列数 >= 初始宽度）",
            flat_cols >= expected_cols,
            format!("{flat_cols} 列"),
        );
        r.check(
            "无悬空水格",
            h.floating("water") == 0,
            format!("悬空 {}", h.floating("water")),
        );
        r.check(
            "无被水包裹的真空泡",
            h.trapped_bubbles("water") == 0,
            format!("气泡 {}", h.trapped_bubbles("water")),
        );

        // ---------------------------------------------------------------
        // 关键判据：沙盘是否**真的**静下来了。
        //
        // 只数活跃 chunk 不够 —— halo 会让它偏高；`moved` 才直接反映
        // 「有没有在做无用功」。这条曾经抓到过一个很隐蔽的 bug：
        // 液体横向滑行不要求「真的找得到落差」，于是水面上每一格都在
        // 左右横跳，池子看起来是平的，但永远静不下来。
        // ---------------------------------------------------------------
        let idle_moves = h.step_counted(300);
        let per_step = idle_moves as f64 / 300.0;
        println!(
            "  静置 300 步累计移动 {idle_moves} 次（{per_step:.1} 次/步），活跃 chunk {}/{}",
            h.active_chunks(),
            h.total_chunks()
        );
        // 判据说明：
        //
        // 液面上的「单格凸起」与「台阶边缘」在**局部完全同构**，任何纯局部
        // 规则都区分不了（理由见 sim.rs 里 liquid() 的注释），所以必然有少量
        // 凸起在表面上左右游走。这是元胞液体的固有抖动，Noita / Powder Toy
        // 同样存在，无法消除、只能压幅度。
        //
        // 要卡的不是「必须为 0」，而是**量级**：健康状态是个位数到几十次/步
        // （凸起数量级），坏掉的时候是每步几百次（整池水翻腾）。
        r.check(
            "静置后只有残余抖动（平均 <= 40 次/步）",
            per_step <= 40.0,
            format!("{per_step:.1} 次/步"),
        );
        r.check(
            "静置后无悬空水格",
            h.floating("water") == 0,
            format!("悬空 {}", h.floating("water")),
        );
        r.check(
            "静置后无真空泡",
            h.trapped_bubbles("water") == 0,
            format!("气泡 {}", h.trapped_bubbles("water")),
        );

        if verbose {
            println!("\n  --- 世界下半部分（y 40..79）---");
            print!("{}", h.dump(0, 40, 119, 79));
            println!("  --- 最后 8 步各自的移动次数 ---");
            for _ in 0..8 {
                let m = h.step_counted(1);
                print!(" {m}");
            }
            println!();
        }
    }

    // =====================================================================
    // 场景 2：粉末落下并成堆
    // =====================================================================
    println!("\n[场景 2] 一块沙从空中落下，应该堆在盆底并且质量守恒");
    {
        let mut h = Harness::new(&rt, 120, 80);
        h.build_basin();
        h.paint(20, 5, 60, 25, "sand");
        let before = h.count_of("sand");
        h.step(4000);
        let after = h.count_of("sand");
        let floating = h.floating("sand");
        println!(
            "  沙 {before} -> {after}，悬空 {}，活跃 chunk {}/{}",
            floating,
            h.active_chunks(),
            h.total_chunks()
        );
        r.check("沙质量守恒", before == after, format!("{before} -> {after}"));
        r.check("沙全部落地", floating == 0, format!("悬空 {floating}"));
        let idle = h.step_counted(300);
        println!("  静置 300 步期间累计移动 {idle} 次（应当为 0）");
        r.check(
            "沙堆静置后完全停止（300 步内 0 次移动）",
            idle == 0,
            format!("{idle} 次"),
        );
        r.check(
            "沙堆收敛",
            h.active_chunks() * 4 <= h.total_chunks(),
            format!("{}/{}", h.active_chunks(), h.total_chunks()),
        );
    }

    // =====================================================================
    // 场景 3：油水按密度分层
    // =====================================================================
    println!("\n[场景 3] 油和水混在一起，最终油应该浮在上面");
    {
        let mut h = Harness::new(&rt, 120, 80);
        h.build_basin();
        h.paint(10, 30, 60, 50, "water");
        h.paint(10, 30, 60, 50, "oil"); // 油盖在水的位置上，之后会互相置换
        h.paint(11, 31, 59, 49, "water");
        h.step(5000);

        let oil = h.surface("oil");
        let oil_tops: Vec<f32> = oil.iter().filter_map(|v| v.map(|y| y as f32)).collect();
        let water_bottoms: Vec<f32> = (0..h.world.grid.w)
            .filter_map(|x| {
                (0..h.world.grid.h)
                    .rev()
                    .find(|&y| {
                        let id = h.id("water");
                        h.world.grid.get(x, y) == id
                    })
                    .map(|y| y as f32)
            })
            .collect();
        let oil_mean = mean(&oil_tops);
        let water_mean = mean(&water_bottoms);
        println!("  油平均高度 {oil_mean:.1}，水层底 {water_mean:.1}（y 越小越高）");
        println!("  油液面: {}", profile_string(&oil));
        r.check(
            "油浮在水面之上",
            oil_mean < water_mean,
            format!("油 {oil_mean:.1} < 水 {water_mean:.1}"),
        );
    }

    // =====================================================================
    // 场景 4：岩浆遇水
    // =====================================================================
    println!("\n[场景 4] 岩浆遇到水，应该生成石头和蒸汽");
    {
        let mut h = Harness::new(&rt, 120, 80);
        h.build_basin();
        h.paint(30, 60, 70, 70, "lava");
        h.paint(30, 40, 70, 55, "water");
        let stone_before = h.count_of("stone");
        h.step(1500);
        let stone_after = h.count_of("stone");
        let steam = h.count_of("steam");
        let smoke = h.count_of("smoke");
        println!(
            "  石头 {stone_before} -> {stone_after}，蒸汽 {steam}，烟 {smoke}，水 {}",
            h.count_of("water")
        );
        r.check(
            "岩浆 + 水 生成石头",
            stone_after > stone_before,
            format!("+{}", stone_after - stone_before),
        );
    }

    // =====================================================================
    // 场景 5：寿命机制
    // =====================================================================
    println!("\n[场景 5] 火的寿命耗尽后应该变成烟，烟之后变成空气");
    {
        let mut h = Harness::new(&rt, 120, 80);
        h.paint(50, 40, 60, 45, "fire");
        let fire0 = h.count_of("fire");
        h.step(60); // 火的 lifetime = 45
        let fire1 = h.count_of("fire");
        let smoke1 = h.count_of("smoke");
        h.step(400); // 烟的 lifetime = 180
        let smoke2 = h.count_of("smoke");
        println!("  火 {fire0} -> {fire1}，烟 {smoke1} -> {smoke2}");
        r.check("火会自行耗尽", fire1 < fire0, format!("{fire0} -> {fire1}"));
        r.check("火变成烟", smoke1 > 0, format!("烟 {smoke1}"));
        r.check("烟会消散", smoke2 < smoke1, format!("{smoke1} -> {smoke2}"));
    }

    // =====================================================================
    // 场景 6：空世界不应该自己动起来
    // =====================================================================
    println!("\n[场景 6] 空世界跑 500 步，不应该产生任何写入");
    {
        let mut h = Harness::new(&rt, 120, 80);
        let stats = {
            let World { grid, mats, .. } = &mut h.world;
            sim::step(
                grid,
                mats.defs(),
                &h.rt.reactions,
                &h.rt.slots,
                &mut h.rng,
                &mut h.reqs,
                usize::MAX,
                true,
            )
        };
        let _ = stats;
        h.step(500);
        let live = h.world.grid.cells.iter().filter(|c| **c != ID_VOID).count();
        println!("  存活格 {live}，活跃 chunk {}/{}", h.active_chunks(), h.total_chunks());
        r.check("空世界保持空", live == 0, format!("存活 {live}"));
        r.check(
            "空世界全部休眠",
            h.active_chunks() == 0,
            format!("活跃 {}", h.active_chunks()),
        );
    }


    // =====================================================================
    // 场景 7：ASCII 音频 —— 记谱 → WAV 字节 → 播放队列
    // =====================================================================
    //
    // 这一组盯的是「Python 合成出来的 WAV 到底合不合法」。音频出问题时最难查：
    // 听不到声音可能是设备问题、可能是不合法、也可能是根本没排进队列。
    // 这里把「字节合不合法」和「队列有没有排上」分开验，出问题就能直接定位。
    println!("\n[场景 7] 音效：WAV 格式、时长、播放/停止队列");
    {
        let names = rt.audio.names();
        r.check(
            "音效已注册",
            names.len() >= 4,
            format!("{} 个：{}", names.len(), names.join(", ")),
        );

        // 逐个校验 WAV 头。Python 那边用 stdlib 的 `wave` 模块写的是标准
        // 44 字节 RIFF 头，所以 data 长度必须正好等于「总长 - 44」。
        let mut all_ok = true;
        let mut detail = String::new();
        for clip in &rt.audio.clips {
            match wav_info(&clip.wav) {
                None => {
                    all_ok = false;
                    detail.push_str(&format!("{}: 头不合法  ", clip.name));
                }
                Some((ch, rate, bits, data)) => {
                    let expect = clip.wav.len() - 44;
                    let ok = ch == 1
                        && rate == 44100
                        && bits == 16
                        && data == expect
                        && clip.duration > 0.0
                        && (data as f32 / (rate as f32 * 2.0) - clip.duration).abs() < 0.02;
                    if !ok {
                        all_ok = false;
                        detail.push_str(&format!(
                            "{}: ch={ch} rate={rate} bits={bits} data={data}/{expect} dur={:.3}  ",
                            clip.name, clip.duration
                        ));
                    }
                }
            }
        }
        r.check(
            "每个音效都是合法的 44.1kHz / 16bit / 单声道 WAV，且时长自洽",
            all_ok,
            detail,
        );

        // bgm 是一段 4 小节循环，应该明显比单发音效长
        let bgm = rt.audio.clip("bgm").map(|c| c.duration).unwrap_or(0.0);
        let bling = rt.audio.clip("bling").map(|c| c.duration).unwrap_or(0.0);
        r.check(
            "背景音乐比 UI 提示音长得多",
            bgm > 4.0 && bling < 1.0,
            format!("bgm {bgm:.3}s / bling {bling:.3}s"),
        );

        // 播放队列：play 排进去、stop 能撤掉。
        // 注意要克隆一份**已注册音效**的 Audio —— 空的 Audio 里什么都没有，
        // play 当然会返回 None（第一版就是这么写错的）。
        let mut a = rt.audio.clone();
        let v = a.play("boom", 1.0, 1.0, false);
        r.check("play 返回播放编号", v.is_some(), format!("{v:?}"));
        let q = a.drain();
        r.check(
            "队列里正好 1 条待播放，且参数原样保留",
            q.len() == 1 && q[0].name == "boom" && q[0].voice == v.unwrap(),
            format!("{:?}", q.iter().map(|r| (&r.name, r.voice)).collect::<Vec<_>>()),
        );

        let v2 = a.play("bgm", 0.5, 1.0, true).unwrap();
        let q2 = a.drain();
        r.check(
            "循环播放也走同一条路",
            q2.len() == 1 && q2[0].looping && q2[0].voice == v2,
            format!("{:?}", q2.iter().map(|r| (&r.name, r.looping)).collect::<Vec<_>>()),
        );
        a.stop(v2);
        r.check("stop 能停掉循环播放", a.drain_stops() == vec![v2], String::new());

        r.check(
            "播放不存在的音效返回 None（而不是静默成功）",
            a.play("查无此音", 1.0, 1.0, false).is_none(),
            String::new(),
        );
    }

    // =====================================================================
    // 场景 8：脚本 UI —— 面板声明、取值/夹值、事件
    // =====================================================================
    println!("\n[场景 8] 脚本 UI：面板、控件、取值与事件");
    {
        let panels: Vec<String> = rt.ui.panels.iter().map(|p| p.id.clone()).collect();
        r.check(
            "面板已声明",
            panels.len() >= 2,
            format!("{:?}", panels),
        );
        let total: usize = rt.ui.panels.iter().map(|p| p.widgets.len()).sum();
        r.check("控件总数合理", total >= 10, format!("{total} 个"));

        // 每种控件都得能在界面里找到，否则「声明了但没渲染」这类问题会漏掉
        let kinds: std::collections::HashSet<String> = rt
            .ui
            .panels
            .iter()
            .flat_map(|p| p.widgets.iter())
            .map(|w| format!("{:?}", w.kind))
            .collect();
        for want in ["Label", "Separator", "Button", "Toggle", "Stepper", "Slider", "Choice"] {
            r.check(
                &format!("{want} 控件存在"),
                kinds.contains(want),
                format!("{:?}", kinds),
            );
        }

        // 取值 / 夹值：步进器设 12 应该就是 12，设 999 应该被夹回 max
        let mut ui = crate::ui::UiModel::default();
        let mut panel = crate::ui::Panel {
            id: "t".into(),
            title: "测试".into(),
            x: 0.0,
            y: 0.0,
            width: 100.0,
            widgets: Vec::new(),
            always: false,
            shown: true,
        };
        let mut w = crate::ui::Widget::new(crate::ui::WidgetKind::Stepper, "s", "笔刷");
        w.min = 1.0;
        w.max = 32.0;
        w.step = 1.0;
        w.value = 6.0;
        panel.widgets.push(w);
        let mut t = crate::ui::Widget::new(crate::ui::WidgetKind::Toggle, "t", "暂停");
        t.min = 0.0;
        t.max = 1.0;
        panel.widgets.push(t);
        ui.add_panel(panel);

        r.check("取值", ui.set("s", 12.0) && ui.get("s") == Some(12.0), format!("{:?}", ui.get("s")));
        r.check(
            "超上限自动夹回",
            ui.set("s", 999.0) && ui.get("s") == Some(32.0),
            format!("{:?}", ui.get("s")),
        );
        r.check(
            "低于下限自动夹回",
            ui.set("s", -5.0) && ui.get("s") == Some(1.0),
            format!("{:?}", ui.get("s")),
        );
        r.check("设不存在的 uid 返回 false", !ui.set("没这个", 1.0), String::new());

        // 事件：点一下开关要产生一条事件，值取反
        ui.emit("t", 1.0);
        let evs = ui.drain_events();
        r.check(
            "点击产生事件且值正确",
            evs.len() == 1 && evs[0].uid == "t" && evs[0].value == 1.0,
            format!("{:?}", evs.iter().map(|e| (&e.uid, e.value)).collect::<Vec<_>>()),
        );
        r.check("事件取走后队列为空", ui.drain_events().is_empty(), String::new());

        // 显示文字：开关要带 [✓]，滑动条要带当前值
        ui.set("t", 1.0);
        let txt = ui.widget("t").map(|w| w.display()).unwrap_or_default();
        r.check("开关显示 [✓]", txt.contains("[✓]"), txt);
        let txt = ui.widget("s").map(|w| w.display()).unwrap_or_default();
        r.check("数值控件显示成整数", txt.contains("：1"), txt);
    }

    // =====================================================================
    // 场景 9：边界与不变量 —— 那些「不报错但会悄悄坏掉」的输入
    // =====================================================================
    //
    // 这一组来自一次外部评审。它指出的问题有个共同形状：
    // **同一个约束作者知道，但只在一个地方执行了。**
    //   * `dispersion` 夹了 15，`fall_speed` 没夹；
    //   * 图集的缓存失效做了，UI / 音频没做；
    //   * 元素的**名字**分支查表天然安全，**整数**分支完全没校验。
    // 一致性靠记忆维持迟早会漏，所以全部变成断言。
    println!("\n[场景 9] 边界与不变量：越界 id、上限夹取、缓存失效");
    {
        // ---- 10.1 越界元素 id 必须报错，而不是照写进去 ----
        //
        // 这是**唯一的崩溃入口**：越界 id 一旦进了网格，下一个 tick 的热循环
        // 会直接 `mats[id]` 索引（sim.rs 四处）→ panic。
        let boom = (rt.mats.len() as u16) + 100;
        Python::attach(|py| {
            let shared = crate::engine::SharedWorld::new(16, 16);
            {
                let mut w = shared.lock();
                w.mats = rt.mats.clone();
            }
            let pw = match crate::script::bindings::make_world(py, &shared) {
                Ok(w) => w,
                Err(e) => {
                    r.check("能构造 World 做边界测试", false, format!("{e}"));
                    return;
                }
            };

            // set(x, y, 越界 id 整数)
            let res = pw.call_method1(py, "set", (0i64, 0i64, boom));
            r.check(
                "w.set(x, y, 越界 id) 抛错而不是写进去",
                res.is_err(),
                match &res {
                    Ok(_) => "竟然成功了 —— 下一 tick 会 panic".to_string(),
                    Err(e) => format!("按预期报错：{e}"),
                },
            );

            // set_id(x, y, 越界 id)
            let res2 = pw.call_method1(py, "set_id", (0i64, 0i64, boom));
            r.check(
                "w.set_id(x, y, 越界 id) 抛错",
                res2.is_err(),
                match &res2 {
                    Ok(_) => "竟然成功了".to_string(),
                    Err(e) => format!("按预期报错：{e}"),
                },
            );

            // set_rect 批量写也要校验，而且要在**写之前**就整体校验
            let res3 = pw.call_method1(py, "set_rect", (0i64, 0i64, 1i64, 1i64, vec![boom; 4]));
            r.check(
                "w.set_rect 里的越界 id 抛错",
                res3.is_err(),
                match &res3 {
                    Ok(_) => "竟然成功了".to_string(),
                    Err(e) => format!("按预期报错：{e}"),
                },
            );

            let row = "#".repeat(16);
            let stone = rt.mats.id_or_void("stone");
            let invalid = pw.call_method1(py, "set_ascii_rows",
                (0, vec![row.clone(), ".".into()], vec![(b'#', stone)]));
            let bad_id = pw.call_method1(py, "set_ascii_rows",
                (0, vec![row.clone()], vec![(b'#', boom)]));
            r.check(
                "ASCII 地图行宽或 id 非法时整批不写",
                invalid.is_err() && bad_id.is_err() && shared.lock().grid.count(ID_VOID) == 256,
                String::new(),
            );
            let valid = pw.call_method1(py, "set_ascii_rows",
                (15, vec![row], vec![(b'#', stone)]));
            let correct = {
                let w = shared.lock();
                w.grid.count(stone) == 16 && w.grid.get(0, 15) == stone && w.grid.get(15, 15) == stone
            };
            r.check("ASCII 地图只写目标行", valid.is_ok() && correct, String::new());

            // 合法 id 必须仍然能用（别把修复写成误伤）
            let last = (rt.mats.len() as u16).saturating_sub(1);
            let ok = pw.call_method1(py, "set_id", (0i64, 0i64, last));
            r.check(
                "合法的最大 id 仍然可以写",
                ok.is_ok(),
                format!("id={last} 元素数={}", rt.mats.len()),
            );
        });

        // ---- 10.2 两个「一次能跨多少格」的上限必须对称 ----
        let mut max_fall = 0u8;
        let mut max_disp = 0u8;
        for d in rt.mats.defs() {
            max_fall = max_fall.max(d.fall_speed);
            max_disp = max_disp.max(d.dispersion);
        }
        r.check(
            "fall_speed 被夹在 15 以内（和 dispersion 对称）",
            max_fall <= 15,
            format!("最大 {max_fall}"),
        );
        r.check(
            "dispersion 被夹在 15 以内",
            max_disp <= 15,
            format!("最大 {max_disp}"),
        );

        // ---- 10.3 版本号会「凑巧相等」，所以热重载必须强制失效 ----
        //
        // 这条是**特征测试**：它断言 bug 的成因仍然存在。
        // 哪天改成「全局单调递增的版本号」了，这条会红，那时就该把
        // main.rs 里的 `ui_built.built = false` 换成新的机制 —— 而不是
        // 默默把它删掉。
        let v1 = {
            let mut m = crate::ui::UiModel::default();
            m.add_panel(crate::ui::Panel {
                id: "p".into(),
                title: "t".into(),
                x: 0.0,
                y: 0.0,
                width: 1.0,
                widgets: vec![],
                always: false,
                shown: true,
            });
            m.version
        };
        let v2 = {
            let mut m = crate::ui::UiModel::default();
            m.add_panel(crate::ui::Panel {
                id: "p".into(),
                title: "t".into(),
                x: 0.0,
                y: 0.0,
                width: 1.0,
                widgets: vec![],
                always: false,
                shown: true,
            });
            m.version
        };
        r.check(
            "两个独立 UiModel 的版本号确实会撞（所以热重载必须强制重建）",
            v1 == v2,
            format!("{v1} vs {v2} —— 撞号才是预期，说明 main.rs 的强制失效是必需的"),
        );

        let a1 = {
            let mut a = crate::audio::Audio::new();
            a.add(crate::audio::SoundClip {
                name: "x".into(),
                wav: vec![0u8; 44].into(),
                duration: 0.0,
            });
            a.version
        };
        let a2 = {
            let mut a = crate::audio::Audio::new();
            a.add(crate::audio::SoundClip {
                name: "x".into(),
                wav: vec![0u8; 44].into(),
                duration: 0.0,
            });
            a.version
        };
        r.check(
            "两个独立 Audio 的版本号也会撞（同上）",
            a1 == a2,
            format!("{a1} vs {a2}"),
        );

        // ---- 10.4 stop 的返回值必须真的表示「撤掉了东西」 ----
        let mut a = rt.audio.clone();
        let v = a.play("boom", 1.0, 1.0, false).unwrap();
        r.check("撤掉一条还没播的请求 → true", a.stop(v), String::new());
        r.check(
            "停一个根本没排过的编号 → false（不是恒真）",
            !a.stop(999_999),
            String::new(),
        );

        // ---- 10.5 Python 侧的颜色解析：最自然的写法不能挂 ----
        Python::attach(|py| {
            let engine = match py.import("engine") {
                Ok(m) => m,
                Err(e) => {
                    r.check("能导入 engine 模块", false, format!("{e}"));
                    return;
                }
            };
            let rgb = match engine.getattr("_rgb") {
                Ok(f) => f,
                Err(e) => {
                    r.check("engine._rgb 存在", false, format!("{e}"));
                    return;
                }
            };
            // "#00ff00" 是最容易踩的那个：用 lstrip("0x") 去前缀会把开头的 0 吃掉
            let cases: [(&str, (u8, u8, u8)); 4] = [
                ("#00ff00", (0, 255, 0)),
                ("#ff0000", (255, 0, 0)),
                ("#000000", (0, 0, 0)),
                ("0x00ff00", (0, 255, 0)),
            ];
            let mut bad = Vec::new();
            for (text, want) in cases {
                match rgb.call1((text,)).and_then(|c| c.extract::<(u8, u8, u8)>()) {
                    Ok(got) if got == want => {}
                    Ok(got) => bad.push(format!("{text} → {got:?}，期望 {want:?}")),
                    Err(e) => bad.push(format!("{text} 报错：{e}")),
                }
            }
            r.check(
                "颜色字符串解析（含 #00ff00 这种以 0 开头的）",
                bad.is_empty(),
                bad.join("；"),
            );
        });
    }



    finish_report(&r, verbose)
}

/// 解析 WAV 头，返回 `(声道数, 采样率, 位深, data 段长度)`。
/// 不是标准 44 字节 RIFF 头就返回 `None`。
fn wav_info(wav: &[u8]) -> Option<(u16, u32, u16, usize)> {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return None;
    }
    let channels = u16::from_le_bytes([wav[22], wav[23]]);
    let rate = u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]);
    let bits = u16::from_le_bytes([wav[34], wav[35]]);
    let data = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]) as usize;
    Some((channels, rate, bits, data))
}


fn finish_report(r: &Report, verbose: bool) -> i32 {
    println!("\n================================");
    println!("  通过 {} 项，失败 {} 项", r.passed, r.failed);
    if !r.failures.is_empty() {
        println!("  失败清单：");
        for f in &r.failures {
            println!("    - {f}");
        }
    }
    println!("================================");

    if verbose {
        println!("\n(verbose 模式：液面剖面 / ASCII 网格图已在各场景中打印)");
    }

    if r.failed == 0 {
        0
    } else {
        1
    }
}

fn mean(v: &[f32]) -> f32 {
    if v.is_empty() {
        0.0
    } else {
        v.iter().sum::<f32>() / v.len() as f32
    }
}
