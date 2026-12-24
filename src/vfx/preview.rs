//! 无头预览：把粒子层渲染成连拍图（contact sheet）。
//!
//! 这是「用眼睛验收」的工具，不是游戏功能。用法：
//!
//! ```cmd
//! cargo run -- --vfx-sheet            :: 写到 _tmp/vfx/
//! cargo run -- --vfx-sheet D:\out     :: 写到指定目录
//! ```
//!
//! 输出每个场景一张 PNG：3 列 × 2 行，每格是同一时刻的整幅画面，按时间顺序排列。
//! 和游戏里**走同一份绘制代码**（[`crate::render::paint_cells`] +
//! [`super::Vfx::draw`]），所以预览里是什么样，游戏里就是什么样。
//!
//! 场景尽量用**真实世界**：读 `scripts/maps/world.txt`，自动挑一块水晶多 /
//! 岩浆多的窗口。这样预览里的构图就是游戏里真会出现的构图，
//! 而不是我手搓一个「更漂亮但不存在的」测试场。
//!
//! 这也是参考项目 pixelfx 的核心工作流：不让 AI 靠「我记得挺好看」交付，
//! 而是渲染、看、改、再渲染。差别只是它用 Node，我们用 Rust 无头跑。

use std::path::{Path, PathBuf};

use crate::engine::{Grid, MaterialDef, MaterialRegistry};
use crate::look::Look;
use crate::render::{paint_cells, Viewport};

use super::{png, Vfx};

const W: usize = 200;
const H: usize = 120;

/// 场景。前几个来自真实地图，`Fire` / `Shadow` 是手搭的
/// （地图里没有「正在烧的火」，也没有一块专门用来看长影的柱子）。
#[derive(Clone, Copy)]
enum Scene {
    Cave,
    Hell,
    Shadow,
    Fire,
}

impl Scene {
    fn name(self) -> &'static str {
        match self {
            Scene::Cave => "cave",
            Scene::Hell => "hell",
            Scene::Shadow => "shadow",
            Scene::Fire => "fire",
        }
    }
}

/// 入口。返回成功的场景数。
pub fn run(mats: &MaterialRegistry, look: &Look, outdir: &Path) -> i32 {
    let defs = mats.defs();
    if let Err(e) = std::fs::create_dir_all(outdir) {
        eprintln!("[vfx-sheet] 建目录失败 {}：{e}", outdir.display());
        return 1;
    }

    let map = load_map();
    println!(
        "[vfx-sheet] 输出目录：{}（地图：{}，外观：{}）",
        outdir.display(),
        if map.is_some() { "已加载" } else { "没找到，退回手搭场景" },
        look.name
    );

    let mut ok = 0;
    for scene in [Scene::Cave, Scene::Hell, Scene::Shadow, Scene::Fire] {
        match render_scene(mats, defs, look, map.as_deref(), scene, outdir) {
            Ok(n) => {
                println!("  {:<6} {} × {} → {} 个粒子", scene.name(), W, H, n);
                ok += 1;
            }
            Err(e) => eprintln!("  {:<6} 失败：{e}", scene.name()),
        }
    }
    ok
}

/// 渲染一个场景：模拟 1.6 秒，沿途抓 6 帧，拼成一张图。
fn render_scene(
    mats: &MaterialRegistry,
    defs: &[MaterialDef],
    look: &Look,
    map: Option<&[Vec<char>]>,
    scene: Scene,
    outdir: &Path,
) -> Result<usize, String> {
    let (mut grid, refill, world_y) = build_scene(mats, defs, map, scene)?;
    let view = Viewport {
        x: 0.0,
        y: 0.0,
        w: W,
        h: H,
        zoom: 1.0,
    };
    let mut vfx = Vfx::default();

    // 6 帧，跨 1.6 秒。间隔取 0.25 秒左右：太密看不出节奏，太稀看不出连续。
    let capture_at: [f32; 6] = [0.15, 0.40, 0.65, 0.90, 1.15, 1.40];
    let mut frames: Vec<Vec<u8>> = Vec::with_capacity(capture_at.len());
    let dt = 1.0 / 60.0;
    let mut t = 0.0f32;
    let mut next = 0usize;

    while next < capture_at.len() {
        // 火会自己烧完，所以每帧把「火源格子」重新点一次 —— 预览要的是稳定画面，
        // 不是让火真的烧成灰。真实地图里的岩浆/水晶不会消失，不需要补。
        if let Some(ref fire) = refill {
            let fid = mats.id_or_void("fire");
            for &(x, y) in fire.iter() {
                grid.set(defs, x, y, fid);
            }
        }
        vfx.step(&grid, defs, &view, dt);
        t += dt;

        if t >= capture_at[next] {
            frames.push(shot(&grid, defs, look, &view, &vfx, t, world_y));
            next += 1;
        }
    }

    let (sheet, sw, sh) = contact_sheet(&frames);
    let path = outdir.join(format!("{}.png", scene.name()));
    std::fs::write(&path, png::encode_rgba(sw, sh, &sheet))
        .map_err(|e| format!("写 {} 失败：{e}", path.display()))?;
    Ok(vfx.parts.len())
}

/// 渲染一帧到 RGBA 缓冲。
fn shot(
    grid: &Grid,
    defs: &[MaterialDef],
    look: &Look,
    view: &Viewport,
    vfx: &Vfx,
    t: f32,
    world_y: i32,
) -> Vec<u8> {
    let mut data = vec![0u8; W * H * 4];
    let mut glow = crate::render::GlowBuf::default();
    // 预览只渲染几帧，没有限流的必要：每帧都从零重建一次光照。
    let mut light = crate::light::LightField::default();
    paint_cells(grid, defs, look, view, &mut data, &mut glow, &mut light, t, world_y);
    vfx.draw(&mut data, view);
    data
}

/// 把 6 帧拼成 3×2 的连拍图，每格放大 3 倍（最近邻，保持硬边）。
fn contact_sheet(frames: &[Vec<u8>]) -> (Vec<u8>, usize, usize) {
    const S: usize = 3;
    const GAP: usize = 2;
    let cols = 3;
    let rows = frames.len().div_ceil(cols);
    let cw = W * S;
    let ch = H * S;
    let sw = cols * cw + (cols + 1) * GAP;
    let sh = rows * ch + (rows + 1) * GAP;
    let mut out = vec![0u8; sw * sh * 4];
    // 背景填成深灰，让画面边界看得清
    for p in out.chunks_exact_mut(4) {
        p.copy_from_slice(&[24, 24, 28, 255]);
    }

    for (i, frame) in frames.iter().enumerate() {
        let cx = GAP + (i % cols) * (cw + GAP);
        let cy = GAP + (i / cols) * (ch + GAP);
        for y in 0..ch {
            let sy = y / S;
            for x in 0..cw {
                let sx = x / S;
                let si = (sy * W + sx) * 4;
                let di = ((cy + y) * sw + (cx + x)) * 4;
                out[di..di + 4].copy_from_slice(&frame[si..si + 4]);
            }
        }
    }
    (out, sw, sh)
}

// ---------------------------------------------------------------------------
// 场景构建
// ---------------------------------------------------------------------------

/// 造一个场景。返回网格 + 需要每帧重新点燃的格子（只有火堆有）。
fn build_scene(
    mats: &MaterialRegistry,
    defs: &[MaterialDef],
    map: Option<&[Vec<char>]>,
    scene: Scene,
) -> Result<(Grid, Option<Vec<(usize, usize)>>, i32), String> {
    match scene {
        Scene::Fire => {
            let (g, f) = build_fire(mats, defs);
            Ok((g, f, 0))
        }
        Scene::Cave => {
            let map = map.ok_or("没有地图，跳过真实场景")?;
            let (g, y) = build_from_map(mats, defs, map, "crystal")?;
            Ok((g, None, y))
        }
        Scene::Hell => {
            let map = map.ok_or("没有地图，跳过真实场景")?;
            let (g, y) = build_from_map(mats, defs, map, "lava")?;
            Ok((g, None, y))
        }
        Scene::Shadow => {
            let (g, f) = build_shadow(mats, defs);
            Ok((g, f, 0))
        }
    }
}

/// 手搭的「长影」场景：平地 + 一根高柱 + 一个矮台阶。
///
/// 太阳在左上（`sun_x/sun_y = -1,-1`）时，柱子和台阶应该在地面上拖出
/// **斜向右下**的影子 —— 方向光这一层唯一能用眼睛直接验收的画面就是它。
/// 影子如果朝右下、越远越淡，就说明「按光线顺序扫一遍」的递推是对的。
fn build_shadow(
    mats: &MaterialRegistry,
    defs: &[MaterialDef],
) -> (Grid, Option<Vec<(usize, usize)>>) {
    let mut g = Grid::new(W, H);
    let stone = mats.id_or_void("stone");
    let ground = 78usize;
    for y in ground..H {
        for x in 0..W {
            g.set(defs, x, y, stone);
        }
    }
    // 一根 8 格宽的柱子
    for y in 14..ground {
        for x in 96..104 {
            g.set(defs, x, y, stone);
        }
    }
    // 左边一个矮台阶：两段影子会连起来
    for y in 62..ground {
        for x in 30..48 {
            g.set(defs, x, y, stone);
        }
    }
    (g, None)
}

/// 手搭的火堆：石地 + 柴 + 柴上的一排火。
fn build_fire(mats: &MaterialRegistry, defs: &[MaterialDef]) -> (Grid, Option<Vec<(usize, usize)>>) {
    let mut g = Grid::new(W, H);
    let stone = mats.id_or_void("stone");
    let wood = mats.id_or_void("wood");
    g.fill_rect(defs, 0, 100, W as i32 - 1, H as i32 - 1, stone);
    g.fill_rect(defs, 62, 96, 138, 99, wood);
    let fire = mats.id_or_void("fire");
    let mut cells = Vec::new();
    for x in 74..128 {
        // 火苗高低不齐，不要一条直线
        let top = 93 - ((x * 7) % 3);
        for y in top..96 {
            g.set(defs, x, y as usize, fire);
            cells.push((x, y as usize));
        }
    }
    (g, Some(cells))
}

/// 从真实地图里挑一块窗口。目标字符决定挑什么：
/// * `crystal`：水晶 / 辉光石 / 荧光菇最多的窗口（洞穴）
/// * `lava`：岩浆 / 灰烬 / 地狱岩最多的窗口（地狱）
/// * `surface`：地表附近石头最多的窗口 —— **看斜射光和长影子就靠它**
fn build_from_map(
    mats: &MaterialRegistry,
    defs: &[MaterialDef],
    map: &[Vec<char>],
    target: &str,
) -> Result<(Grid, i32), String> {
    let mh = map.len();
    let mw = map.iter().map(|r| r.len()).max().unwrap_or(0);
    if mw < W + 8 || mh < H + 8 {
        return Err("地图太小".into());
    }

    let interesting = |c: char| match target {
        "crystal" => matches!(c, 'c' | 'G' | 'u'),
        "lava" => matches!(c, 'l' | 'x' | 'H'),
        // 地表场景要的是**起伏**：石头越多的地方越可能是坡 / 崖 / 洞口。
        _ => c != '.',
    };

    // 粗扫：步长 32 格，统计窗口内目标格子的数量，挑最密的一块。
    //
    // 洞穴只在**上半部**找：新地图把水晶/辉光石集中到了地狱和矿脉，
    // 不限高度的话「水晶最多的窗口」会直接挑中地狱，预览就看不到洞穴了。
    let (y_from, y_to) = match target {
        "crystal" => (mh * 12 / 100, mh * 62 / 100),
        "lava" => (mh * 72 / 100, mh),
        // 地表：先找「地表线」（第一行有 20% 以上非空气），窗口把它放在中上部，
        // 这样画面里既有天、又有坡和洞口。
        _ => {
            let mut line = mh / 3;
            for (i, r) in map.iter().enumerate() {
                if r.iter().filter(|&&c| c != '.').count() * 5 >= r.len() {
                    line = i;
                    break;
                }
            }
            (line.saturating_sub(H * 45 / 100), (line + H * 55 / 100).min(mh))
        }
    };

    // 打分：洞穴/地狱数目标格子；地表数「轮廓」—— 石头和空气相邻的地方越多，
    // 越可能是有坡、有崖、有洞口的那一段，也就越能看出影子。
    let solid_at = |x: usize, y: usize| -> bool {
        map.get(y).and_then(|r| r.get(x)).map(|&c| c != '.').unwrap_or(false)
    };
    let score = |x: usize, y: usize| -> usize {
        let mut n = 0;
        for yy in (y..(y + H).min(mh)).step_by(4) {
            let row = &map[yy];
            for xx in (x..(x + W).min(mw)).step_by(4) {
                let Some(&c) = row.get(xx) else { continue };
                if target == "surface" {
                    if solid_at(xx, yy)
                        && (!solid_at(xx.saturating_sub(4), yy)
                            || !solid_at(xx + 4, yy)
                            || !solid_at(xx, yy + 4)
                            || yy < 4
                            || !solid_at(xx, yy - 4))
                    {
                        n += 1;
                    }
                } else if interesting(c) {
                    n += 1;
                }
            }
        }
        n
    };
    let mut best = (0usize, 0usize, y_from);
    let mut y = y_from;
    while y + H <= y_to {
        let mut x = 0;
        while x + W <= mw {
            let n = score(x, y);
            if n > best.0 {
                best = (n, x, y);
            }
            x += 32;
        }
        y += 32;
    }

    let (_, bx, by) = best;
    let mut g = Grid::new(W, H);
    for j in 0..H {
        for i in 0..W {
            let ch = map[by + j].get(bx + i).copied().unwrap_or('.');
            let name = name_of(ch);
            let id = if name == "air" { 0 } else { mats.id_or_void(name) };
            g.set(defs, i, j, id);
        }
    }
    g.mark_all_active();
    Ok((g, by as i32))
}

/// 地图字符 → 元素名。和 `scripts/terraingen.py` 的 `CHAR_OF` 保持一致。
fn name_of(c: char) -> &'static str {
    match c {
        '#' => "stone",
        's' => "sand",
        'w' => "water",
        'l' => "lava",
        'o' => "oil",
        'a' => "acid",
        'W' => "wood",
        'p' => "plant",
        'g' => "gunpowder",
        'v' => "virus",
        '*' => "snow",
        'i' => "ice",
        'm' => "moss",
        'T' => "vine",
        'u' => "mushroom",
        'd' => "mud",
        'c' => "crystal",
        'G' => "glowstone",
        'S' => "sandstone",
        'x' => "ash",
        'H' => "hellrock",
        'C' => "copper",
        'F' => "iron",
        'Y' => "gold",
        'Q' => "cloud",
        _ => "air",
    }
}

/// 读 `scripts/maps/world.txt`，去掉注释行与空行，得到字符矩阵。
fn load_map() -> Option<Vec<Vec<char>>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/maps/world.txt");
    let text = std::fs::read_to_string(&path).ok()?;
    let rows: Vec<Vec<char>> = text
        .lines()
        // 地图行有 3200 个字符；注释 / meta / palette 行都短得多。
        // **不能按「是不是以 # 开头」筛** —— 世界最左一列就是石头，正好是 '#'
        // （这个坑踩过一次：筛完只剩 30 行 meta，地图「加载失败」）。
        .filter(|l| l.chars().count() > 200)
        .map(|l| l.chars().collect())
        .collect();
    if rows.len() < H + 8 {
        return None;
    }
    Some(rows)
}

/// 给 `main` 用的默认输出目录。
///
/// 用 `records/`（和 pixelfx 的约定一致）：它是**给人看的证据**，
/// 不进发行包（`pack.ps1` 只复制 scripts / assets / docs / README）。
pub fn default_outdir() -> PathBuf {
    PathBuf::from("records").join("vfx")
}
