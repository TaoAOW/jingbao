//! 晶胞 / Jingbao
//!
//! 一个 Noita 风格的像素元胞沙盒：**Rust + Bevy 做内核，Python 做胶水**。
//!
//! 启动顺序（这个顺序本身就是架构的一部分）：
//!
//! ```text
//!   prepare_python()            设置 PYTHONHOME / PATH，启动 CPython
//!        ↓
//!   bootstrap(scripts/)         执行脚本 → 元素表 / 反应表 / 钩子 / 配置
//!        ↓
//!   SharedWorld::new()          按配置建网格，把元素表装进去
//!        ↓
//!   App::run()                  Bevy 接管：模拟走 FixedUpdate，渲染走 Update
//! ```
//!
//! 脚本必须**先于** `App` 加载，因为世界尺寸、窗口大小、模拟频率都来自
//! `scripts/config.py`。这也是为什么 `main` 里看不到 `App::new()` 出现在最前面。

mod audio;
mod bench;
mod bridge;
mod ctl;
mod element_ascii;
mod engine;
mod input;
mod light;
mod look;
mod render;
mod rng;
mod script;
mod selftest;
mod spell;
mod sprite;
mod ui;
mod vfx;

use std::path::{Path, PathBuf};
use std::time::Instant;

use bevy::log::LogPlugin;
use bevy::prelude::*;
use bevy::window::{Window, WindowPlugin, WindowResolution};

use audio::render::{ensure_sound_assets, play_queued, reap_voices, stop_queued, SoundAssets};
use ctl::SimCtl;
use engine::sim::{self, PyRequest};
use engine::{SharedWorld, World as EngineWorld, WorldRequest, ID_VOID};
use input::{Brush, GameMode, Selection};
use script::Scripts;
use ui::render::{apply_ui_visibility, rebuild_ui, sync_ui_visuals, ui_interact, UiBuilt, UiOpen};

fn main() {
    // ------------------------------------------------------------------
    // 0. 无显卡模式：只跑物理自检，不进 Bevy
    // ------------------------------------------------------------------
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--selftest") {
        let verbose = args.iter().any(|a| a == "--verbose");
        let dir = script::locate_scripts_dir();
        std::process::exit(selftest::run(&dir, verbose));
    }

    configure_asset_root();
    // ------------------------------------------------------------------
    // 1. 解释器
    // ------------------------------------------------------------------
    script::prepare_python();

    // ------------------------------------------------------------------
    // 2. 加载脚本
    // ------------------------------------------------------------------
    let scripts_dir = script::locate_scripts_dir();
    let mut rt = match script::bootstrap(&scripts_dir) {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("[jingbao] 启动失败：{e}");
            std::process::exit(1);
        }
    };
    let cfg = rt.config.clone();
    // 外观表（scripts/palette/look.txt）：只影响画面的颜色，不进 World。
    // 读不到 / 写坏了就退回内置的中性外观，游戏照常跑。
    let look = rt.look.clone().unwrap_or_default();

    if args.iter().any(|a| a == "--bench") {
        if let Err(e) = bench::run(&rt, &look) {
            eprintln!("基准运行失败：{e}");
            std::process::exit(1);
        }
        return;
    }

    // ------------------------------------------------------------------
    // 2.2 织桥的无窗口验收：只算，不比
    // ------------------------------------------------------------------
    //
    // 期望值只在 `scripts/bridge_check.py` 里；二进制不打开验收 JSON，
    // 所以「偷偷把答案写进代码」这件事在这里做不到（任务书 5·A1）。
    if args.iter().any(|a| a == "--bridge-case") {
        std::process::exit(bridge::report::run(&args, &rt.mats));
    }
    if args
        .iter()
        .any(|a| a == "--bridge-affine" || a == "--bridge-clock")
    {
        std::process::exit(bridge::report::run(&args, &rt.mats));
    }

    // 练习场模式：`--bridge-lab` 进独立练习场，正常启动仍然进原沙盒。
    let tour = args.iter().any(|a| a == "--bridge-tour");
    let editor_tour = !tour && args.iter().any(|a| a == "--editor-tour");
    let editor = editor_tour || (!tour && args.iter().any(|a| a == "--spell-editor"));
    let lab_mode = editor || tour || args.iter().any(|a| a == "--bridge-lab");

    println!();
    println!("  晶胞 / Jingbao —— Noita 风格的像素元胞沙盒");
    println!("  脚本目录 : {}", scripts_dir.display());
    println!(
        "  脚本文件 : {} 个 · 元素文件(ASCII) : {} 个",
        rt.files.len(),
        rt.element_files
    );
    println!("  引擎配置 : {}", script::describe_config(&cfg));
    println!(
        "  脚本产出 : {} 个元素 / {} 条反应 / {} 个行为 / {} 个钩子",
        rt.mats.len().saturating_sub(1),
        rt.reactions.total(),
        rt.behaviors.len(),
        rt.hook_count()
    );
    println!(
        "  精灵资产 : {} 张图集 / {} 种类型",
        rt.sprite_atlases.len(),
        rt.sprite_defs.len()
    );
    println!(
        "  外观表   : {}（scripts/palette/look.txt，F5 热重载）",
        match &rt.look {
            Some(l) => format!("{} · {} 档光", l.name, l.ramp.len()),
            None => "缺省（内置中性外观）".to_string(),
        }
    );
    println!();
    for w in &rt.warnings {
        warn!("[脚本] {w}");
    }

    // ------------------------------------------------------------------
    // 2.5 无头预览：只渲染「精灵 / 粒子层」的连拍图，不进 Bevy、不占显卡
    // ------------------------------------------------------------------
    //
    // 这是给「用眼睛验收」用的：粒子好不好看，只能看图，不能靠自检断言。
    // 所以它和游戏共用同一份绘制代码，输出 contact sheet（3×2 连拍）。
    if let Some(i) = args.iter().position(|a| a == "--vfx-sheet") {
        let dir = match args.get(i + 1) {
            Some(p) if !p.starts_with('-') => PathBuf::from(p),
            _ => vfx::preview::default_outdir(),
        };
        let ok = vfx::preview::run(&rt.mats, &look, &dir);
        std::process::exit(if ok > 0 { 0 } else { 1 });
    }

    // ------------------------------------------------------------------
    // 3. 建世界
    // ------------------------------------------------------------------
    let (grid_w, grid_h) = if lab_mode {
        (bridge::run::LAB_W, bridge::run::LAB_H)
    } else {
        (cfg.grid_w, cfg.grid_h)
    };
    let shared = SharedWorld::new(grid_w, grid_h);
    {
        let mut w = shared.lock();
        w.mats = rt.mats.clone();
        // 音效与 UI 面板在脚本加载期就注册好了（ASCII → WAV 那一步也在那时候完成），
        // 这里只是把它们从 ScriptRuntime 搬进 World。UI 节点由渲染层按声明建。
        w.audio = std::mem::take(&mut rt.audio);
        if !lab_mode {
            w.ui = std::mem::take(&mut rt.ui);
        }
        // 精灵资产：图集（Rust 读的 txt）+ 类型。实例由脚本在 on_start 里 spawn。
        w.sprites
            .set_assets(rt.sprite_atlases.clone(), rt.sprite_defs.clone());
    }

    let selection = Selection {
        ids: rt
            .mats
            .defs()
            .iter()
            .filter(|d| d.id != ID_VOID)
            .map(|d| d.id)
            .collect(),
        index: 0,
    };
    let brush = Brush {
        radius: cfg.brush_radius,
        erase: false,
    };
    let ctl = SimCtl::new(cfg.seed, cfg.steps_per_tick, cfg.reaction_interval);

    if selection.len() > render::PALETTE_CAP {
        warn!(
            "元素有 {} 个，超过了右侧面板的 {} 行上限；多出来的仍然可以用 Tab/E/Q 或滚轮循环选中。",
            selection.len(),
            render::PALETTE_CAP
        );
    }

    let (win_w, win_h) = if lab_mode {
        (1200, 780)
    } else {
        (
            (cfg.grid_w as u32)
                .saturating_mul(cfg.cell_px)
                .min(1920)
                .max(320),
            (cfg.grid_h as u32)
                .saturating_mul(cfg.cell_px)
                .min(1080)
                .max(240),
        )
    };

    // ------------------------------------------------------------------
    // 4. 跑
    // ------------------------------------------------------------------
    App::new()
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: cfg.title.clone(),
                        resolution: WindowResolution::new(win_w, win_h),
                        ..default()
                    }),
                    ..default()
                })
                .set(LogPlugin {
                    // 在 Bevy 默认过滤规则后面追加两条静音规则。
                    //
                    // 为什么：Bevy 精简构建（`default-features = false`）下
                    // ICU4X 没有把中文分词模型编进去，而 Bevy 的文本排版底层
                    // parley 每次给 CJK 文本找断行位置都会失败一次，
                    // 由 `icu_provider` 打一条
                    //   `ICU4X data error: No segmentation model for complex script: Chinese/Japanese`
                    // 实测十几秒能刷上万条，把真正有用的日志全冲掉了。
                    //
                    // 这不是「把报错藏起来」：我们的文本一律是 `LineBreak::NoWrap`
                    // （见 render::no_wrap 的说明），根本不需要 CJK 断行，
                    // 所以这条告警对我们是纯粹的噪音。渲染完全正确。
                    //
                    // Bevy 的 LogPlugin 装了 `tracing_log::LogTracer`，会把 `log`
                    // crate 的记录并进 tracing，所以这里能精确按 target 关掉。
                    filter: format!(
                        "{},icu_provider=off,icu_segmenter=off",
                        bevy::log::DEFAULT_FILTER
                    ),
                    ..default()
                }),
        )
        .insert_resource(shared.clone())
        .insert_resource(Scripts(rt))
        .insert_resource(selection)
        .insert_resource(brush)
        .insert_resource(GameMode::default())
        .insert_resource(ctl)
        .insert_resource(SoundAssets::default())
        .insert_resource(UiBuilt::default())
        // 脚本 UI 默认关着（Esc 打开），理由见 UiOpen 的文档
        .insert_resource(UiOpen::default())
        .insert_resource(ReloadFlag::default())
        // 视野（相机的唯一事实来源）。必须在 setup_render 之前注册。
        .insert_resource(render::Viewport::default())
        // 织桥练习场：模式开关 + 当前这一局。
        .insert_resource(bridge::LabMode {
            on: lab_mode,
            editor,
            auto: !tour && args.iter().any(|a| a == "--bridge-auto"),
            h: if tour {
                0
            } else {
                args.iter()
                    .position(|a| a == "--bridge-h")
                    .and_then(|i| args.get(i + 1))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0)
            },
        })
        .insert_resource(bridge::LabRes::default())
        // 粒子层（精灵）。纯视觉：不参与模拟、不进存档、关掉不影响世界。
        .insert_resource(vfx::Vfx::default())
        // 光照缓冲（半分辨率、跨帧复用）。见 render::GlowBuf 的说明。
        .insert_resource(render::GlowBuf::default())
        // 当前外观（scripts/palette/look.txt 的 active 那一套）。
        .insert_resource(render::LookRes(look))
        // 光照缓冲（视野大小；只在视野/地形变化时重算）。见 light::LightField。
        .insert_resource(render::LightBuf::default())
        .insert_resource(Time::<Fixed>::from_hz(cfg.sim_hz))
        .add_systems(
            Startup,
            (
                // 字体必须最先挂上：HUD 和面板都要用它
                render::load_font,
                render::setup_render,
                render::setup_palette,
                fire_on_start,
                // 练习场建场排在 fire_on_start 之后（后者在练习场模式下直接返回）。
                bridge::run::setup_lab,
                bridge::hud::setup,
                bridge::studio::setup,
            )
                .chain(),
        )
        .add_systems(FixedUpdate, simulate)
        .add_systems(
            Update,
            (
                // Bevy 的元组最多 20 个元素，而且这里的顺序有语义，
                // 所以拆成三段、每段内部 chain，再把三段串起来。
                (
                    bridge::tour::play.run_if(move || tour),
                    bridge::tour::editor.run_if(move || editor_tour),
                    input::keyboard,
                    // 练习场输入：读点选与快捷键，走的是和时钟同一条结算路径。
                    bridge::studio::input,
                    bridge::run::lab_input,
                    // 玩家输入必须在 mouse_paint 之前：游戏模式下左键是施法，不是画笔。
                    input::player_control,
                    input::mouse_paint,
                    // 脚本排的命令先执行，这样同一个 tick 里 UI 点击造成的影响
                    // 就能被后面的系统看到（比如暂停后 HUD 立刻显示"已暂停"）
                    apply_requests,
                    hot_reload,
                )
                    .chain(),
                (
                    // UI：先按声明建/重建节点，再按 Esc 摆可见性，再处理点击，
                    // 再把点击交给脚本，最后按最新值刷新显示 ——
                    // 顺序反了就会出现「点一下要等一帧」。
                    rebuild_ui,
                    apply_ui_visibility,
                    ui_interact,
                    dispatch_ui_events,
                    sync_ui_visuals,
                )
                    .chain(),
                (
                    // 视野必须在 upload_grid **之前**推进：上传要用的正是
                    // 这一帧算出来的视野矩形，顺序反了就会慢一帧、边缘撕裂。
                    render::update_viewport,
                    // 粒子也要在 upload_grid 之前推进，理由同上：
                    // 上传时画的是本帧的粒子，晚一帧的话火堆看起来会「拖影」。
                    vfx::update_vfx,
                    render::upload_grid,
                    // 音效：先把 asset 建好，再停掉请求的，再播放本帧排队的
                    ensure_sound_assets,
                    stop_queued,
                    play_queued,
                    reap_voices,
                    render::update_palette,
                    bridge::hud::update,
                    bridge::studio::update,
                    render::update_hud,
                )
                    .chain(),
            )
                .chain(),
        )
        .run();
}

/// 把脚本 UI 的控件事件交给 `on_ui` 钩子。
///
/// 和 `on_paint` / `on_key` 一样，回调有总量与耗时闸门（见 `ctl.rs`），
/// 所以脚本里写死循环不会把渲染线程拖死。
fn dispatch_ui_events(world: Res<SharedWorld>, scripts: Res<Scripts>, mut ctl: ResMut<SimCtl>) {
    // 先加锁取走事件，再释放锁去调 Python ——
    // **绝不在持锁时进 Python**，否则脚本里任何一次 w.xxx() 都会死锁。
    //
    // 取走这一步是**无条件**的：队列的排空不能挂在「有没有消费者」上，
    // 否则没人订阅时事件会无限堆积（每秒几十条，跑一小时就是几十万条）。
    let events = world.lock().ui.drain_events();
    if events.is_empty() || scripts.0.hooks.on_ui.is_empty() {
        return;
    }
    let budget = scripts.0.config.python_budget_ms;
    for ev in events {
        let out = script::run_on_ui(&scripts.0, &world, &ev.uid, ev.value, budget);
        ctl.py_called += out.called;
        ctl.py_skipped += out.skipped;
        ctl.py_errors += out.errors;
    }
}

/// 告诉 Bevy 去哪儿找 `assets/`（字体、以后可能的贴图/音频）。
///
/// # 为什么需要这一步
///
/// Bevy 解析资源根目录的顺序是：
/// `BEVY_ASSET_ROOT` → `CARGO_MANIFEST_DIR` → **exe 所在目录**。
///
/// 于是有两个坑：
///
/// * `cargo run` 时 `CARGO_MANIFEST_DIR` 是项目根，一切正常；
/// * **直接双击 exe / 跑打包产物**时前两个都没有，Bevy 会去
///   `target\debug\assets\` 这种地方找 —— 字体找不到，中文全变空白方块。
///
/// 这里沿用和 `scripts/` 完全相同的策略：**从 exe 逐级向上找含 `assets/`
/// 的目录**。这样 `cargo run`、直接跑 exe、打包后的免安装目录三种情况
/// 行为一致，而且不依赖调用方设置任何环境变量。
///
/// 必须在 `App::new()` 之前调用 —— `AssetPlugin` 是在构建插件时读这个变量的。
fn configure_asset_root() {
    if std::env::var_os("BEVY_ASSET_ROOT").is_some() {
        return; // 调用方显式指定了，尊重它
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent().map(Path::to_path_buf);
        while let Some(d) = cur {
            candidates.push(d.clone());
            cur = d.parent().map(Path::to_path_buf);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd);
    }
    for d in candidates {
        if d.join("assets").is_dir() {
            info!("资源根目录：{}", d.display());
            std::env::set_var("BEVY_ASSET_ROOT", &d);
            return;
        }
    }
    warn!("没找到 assets/ 目录；UI 字体会用 Bevy 内置字体（中文会显示成方块）");
}

/// 跑一个固定 tick 的模拟（可能一帧跑 0..N 次，由 `Time::<Fixed>` 决定）。
///
/// 注意这里的**借阅纪律**：`world` 的锁在 `{}` 块内取得、块结束就释放；
/// 之后才进入 `run_requests` 调 Python。Python 回调里再访问世界时重新加锁，
/// 所以两边永不重叠——既没有死锁，也不存在数据竞争。
fn simulate(
    world: Res<SharedWorld>,
    scripts: Res<Scripts>,
    mut ctl: ResMut<SimCtl>,
    mut lab: ResMut<bridge::LabRes>,
) {
    if lab.editing {
        if let Some(s) = lab.studio.as_mut() {
            if s.tick() {
                world
                    .lock()
                    .audio
                    .play("bling", 0.12, 0.85 + s.probe as f32 * 0.09, false);
            }
        }
        return;
    }
    if ctl.paused {
        return;
    }

    let cfg = &scripts.0.config;
    let steps = ctl.steps_per_tick.max(1);
    let mut reqs: Vec<PyRequest> = Vec::with_capacity(cfg.max_requests_per_step.min(4096));

    let t0 = Instant::now();
    for _ in 0..steps {
        reqs.clear();

        let stats = {
            let mut w = world.lock();
            let EngineWorld {
                grid,
                mats,
                sprites,
                spells,
                ..
            } = &mut *w;
            let run_reactions = ctl.should_run_reactions();
            let st = sim::step(
                grid,
                mats.defs(),
                &scripts.0.reactions,
                &scripts.0.slots,
                &mut ctl.rng,
                &mut reqs,
                cfg.max_requests_per_step,
                run_reactions,
            );
            // 精灵跟着固定 tick 走：物理步长必须和模拟一致，
            // 否则帧率一变，精灵的重力/落地就会飘。
            sprites.step(grid, mats.defs(), (1.0 / cfg.sim_hz) as f32);
            // 烧死的精灵会在周围留下 9 格火：step 只读网格，写格子在这里统一做。
            let burn = std::mem::take(&mut sprites.ignite);
            if !burn.is_empty() {
                let fire = mats.id_or_void("fire");
                let defs = mats.defs();
                for (x, y) in burn {
                    if grid.in_bounds(x as isize, y as isize) {
                        grid.set(defs, x as usize, y as usize, fire);
                    }
                }
            }
            // 弹丸命中地形留下的格子（比如火花弹留下火）。
            let splash = std::mem::take(&mut sprites.paint);
            if !splash.is_empty() {
                let defs = mats.defs();
                for (x, y, id) in splash {
                    if grid.in_bounds(x as isize, y as isize) {
                        grid.set(defs, x as usize, y as usize, id);
                    }
                }
            }

            // 法术：火球 / 天雷 / 雪崩。step 只读网格，写格子在这里统一做。
            spells.step(grid, mats.defs(), (1.0 / cfg.sim_hz) as f32);
            let sp_paint = std::mem::take(&mut spells.paint);
            if !sp_paint.is_empty() {
                let defs = mats.defs();
                for (x, y, id) in sp_paint {
                    if grid.in_bounds(x as isize, y as isize) {
                        grid.set(defs, x as usize, y as usize, id);
                    }
                }
            }
            let sp_ignite = std::mem::take(&mut spells.ignite);
            if !sp_ignite.is_empty() {
                let fire = mats.id_or_void("fire");
                let defs = mats.defs();
                for (x, y) in sp_ignite {
                    if grid.in_bounds(x as isize, y as isize) {
                        grid.set(defs, x as usize, y as usize, fire);
                    }
                }
            }
            // 小黑洞吞掉的格子
            let sp_clear = std::mem::take(&mut spells.clear);
            if !sp_clear.is_empty() {
                let defs = mats.defs();
                for (x, y) in sp_clear {
                    if grid.in_bounds(x as isize, y as isize) {
                        grid.set(defs, x as usize, y as usize, ID_VOID);
                    }
                }
            }
            // 法术伤害（带类型：火/酸/落）
            let sp_hits = std::mem::take(&mut spells.hits);
            for (x, y, r, dmg, kind) in sp_hits {
                sprites.damage_area(x, y, r, dmg, kind);
            }
            st
        };

        ctl.tick += 1;
        ctl.stats = stats;
        ctl.moved_total += stats.moved;
        ctl.reacted_total += stats.reacted;

        // 锁已释放，现在可以安全地把请求交给 Python
        if !reqs.is_empty() {
            let out = script::run_requests(&scripts.0, &world, &reqs, cfg.python_budget_ms);
            ctl.py_called += out.called;
            ctl.py_skipped += out.skipped;
            ctl.py_errors += out.errors;
        }

        // ---- 织桥：**每个物理子步**推进一次时钟 ----
        //
        // 放在子步循环里而不是每帧一次，是任务书 3.1 的硬要求：
        // 帧率只影响画面，第 N 拍必须落在第 N 个子步。
        if lab.lab.is_some() {
            let mut w = world.lock();
            bridge::run::substep(&mut w, &mut lab);
        }
    }
    ctl.step_us = t0.elapsed().as_secs_f64() * 1_000_000.0 / steps as f64;

    // ---- 精灵行为 ----
    //
    // 和元素行为同一套纪律：先释放世界锁，再进 Python。
    // 间隔由 `@sprite_behavior(name, interval=...)` 控制，默认每 tick 一次。
    if !scripts.0.sprite_behaviors.is_empty() {
        let tick = ctl.tick;
        let mut calls: Vec<(String, u32)> = Vec::new();
        for (name, beh) in &scripts.0.sprite_behaviors {
            if beh.interval > 1 && tick % beh.interval as u64 != 0 {
                continue;
            }
            let ids = world.lock().sprites.ids_of(name);
            for id in ids {
                calls.push((name.clone(), id));
            }
        }
        if !calls.is_empty() {
            let out =
                script::run_sprite_behaviors(&scripts.0, &world, &calls, cfg.python_budget_ms);
            ctl.py_called += out.called;
            ctl.py_skipped += out.skipped;
            ctl.py_errors += out.errors;
        }
    }

    // 全局 on_tick 钩子：每 tick 一次，与格数无关。
    //
    // 练习场**不跑**这些旧钩子：它们按 3200×640 的大地图写（铺图、刷怪、
    // 天气、阵列），在 160×96 的教学场里既会重铺地形也会把主角顶掉。
    // 角色移动走的是 `sprite_behaviors`（上面那段），不受这条影响。
    if lab.lab.is_none() && !scripts.0.hooks.on_tick.is_empty() {
        let out = script::run_on_tick(
            &scripts.0,
            &world,
            ctl.tick,
            (steps as f64 / cfg.sim_hz) as f32,
            cfg.python_budget_ms,
        );
        ctl.py_called += out.called;
        ctl.py_skipped += out.skipped;
        ctl.py_errors += out.errors;
    }
}

fn fire_on_start(world: Res<SharedWorld>, scripts: Res<Scripts>, lab: Res<bridge::LabMode>) {
    // 练习场自己建场（见 `bridge::run::setup_lab`），不跑旧铺图钩子。
    if lab.on {
        return;
    }
    let out = script::run_on_start(&scripts.0, &world, scripts.0.config.startup_budget_ms);
    if out.called > 0 || out.errors > 0 {
        info!(
            "on_start 钩子：成功 {} 个，报错 {} 个",
            out.called, out.errors
        );
    }
}

/// 执行脚本排队下来的命令（`w.request_pause(...)`、UI 按钮点出来的那些）。
///
/// 这是脚本能影响「Bevy 资源」的**唯一**通道，见 `engine::WorldRequest` 的文档。
/// 「脚本请求了热重载」的旗子。
///
/// 用一个独立的资源、而不是直接调用重载逻辑，是因为重载必须在**固定的时机**
/// 发生（`hot_reload` 里），而请求是在 `apply_requests` 里收到的。
/// 两者都在 Update 的第一段链里、顺序相邻，所以旗子当帧就会被消费掉。
#[derive(Resource, Default)]
pub struct ReloadFlag(pub bool);
fn apply_requests(
    world: Res<SharedWorld>,
    mut ctl: ResMut<SimCtl>,
    mut brush: ResMut<Brush>,
    mut selection: ResMut<Selection>,
    mut ui_open: ResMut<UiOpen>,
    mut reload_flag: ResMut<ReloadFlag>,
    scripts: Res<Scripts>,
) {
    let reqs = std::mem::take(&mut world.lock().requests);
    if reqs.is_empty() {
        return;
    }
    // 需要重建地形时先把请求收完再统一跑，避免 on_start 里再排命令导致顺序混乱
    let mut rebuild = false;

    for req in reqs {
        match req {
            WorldRequest::RebuildTerrain => rebuild = true,
            WorldRequest::SetPaused(p) => {
                ctl.paused = p;
                info!("[脚本] 模拟{}", if p { "已暂停" } else { "继续" });
            }
            WorldRequest::SetBrushRadius(r) => {
                // 下限 0 = 单格笔（画阵要的精度）。
                let r = r.clamp(0.0, 128.0);
                brush.radius = r as i32;
                info!("[脚本] 笔刷半径 → {r}");
            }
            WorldRequest::SetUiOpen(open) => {
                ui_open.0 = open;
                info!(
                    "[脚本] 脚本 UI：{}",
                    if open {
                        "打开（沙盘输入停用）"
                    } else {
                        "关闭"
                    }
                );
            }
            WorldRequest::ReloadScripts => {
                // 只置个旗子，真正的重载由 `hot_reload` 做 ——
                // 它和 F5 走**完全相同**的一条路，所以「脚本请求的重载」
                // 和「手动按 F5」不会有任何行为差异。
                reload_flag.0 = true;
                info!("[脚本] 请求热重载");
            }
            WorldRequest::StopAllSounds => {
                world.lock().audio.stop_all = true;
                info!("[脚本] 停掉全部声音");
            }
            WorldRequest::SelectMaterial(name) => {
                match selection
                    .ids
                    .iter()
                    .position(|&id| scripts.0.mats.name(id) == name)
                {
                    Some(i) => {
                        selection.index = i;
                        info!("[脚本] 选中元素：{name}");
                    }
                    None => warn!("[脚本] 没有叫 {name:?} 的元素"),
                }
            }
        }
    }

    if rebuild {
        // 重建 = 清空 + 重跑 on_start。注意这里**不能**持锁调 Python。
        let n = world.lock().clear_all();
        info!("[脚本] 重建地形：先清空 {n} 格，再跑 on_start");
        let out = script::run_on_start(&scripts.0, &world, scripts.0.config.startup_budget_ms);
        info!(
            "on_start 钩子：成功 {} 个，报错 {} 个",
            out.called, out.errors
        );
    }
}

/// `F5` 热重载全部 Python 脚本。
///
/// 重载后元素 id 会变，所以拿「元素名字」把旧网格重新映射一遍——
/// 画面里的沙子和水不会因为重载而错位或消失。
fn hot_reload(
    keys: Res<ButtonInput<KeyCode>>,
    world: Res<SharedWorld>,
    mut scripts: ResMut<Scripts>,
    mut selection: ResMut<Selection>,
    mut ctl: ResMut<SimCtl>,
    mut ui_built: ResMut<UiBuilt>,
    mut sound_assets: ResMut<SoundAssets>,
    mut reload_flag: ResMut<ReloadFlag>,
    mut look: ResMut<render::LookRes>,
    lab: Res<bridge::LabMode>,
) {
    // 练习场禁用 F5：重载会把元素 id 换一套、把世界按名字重映射，
    // 而这一局的进度、时钟相位、覆盖层全都绑在旧地盘上 —— 首版直接禁用并说明原因
    // （任务书 6：要么明确提示「重载会重开关卡并需显式重试」，要么禁用并说明）。
    if lab.on && (keys.just_pressed(KeyCode::F5) || reload_flag.0) {
        reload_flag.0 = false;
        warn!(
            "[织桥] 练习场禁用 F5 热重载（会重开关卡）。改完脚本请重新 `cargo run -- --bridge-lab`"
        );
        return;
    }
    // 两个触发源走同一条路：手动 F5，或者脚本排的 `reload_scripts()` 请求。
    let from_script = reload_flag.0;
    reload_flag.0 = false;
    if !keys.just_pressed(KeyCode::F5) && !from_script {
        return;
    }
    let dir = scripts.0.dir.clone();
    info!("热重载 Python 脚本：{}", dir.display());

    match script::bootstrap(&dir) {
        Ok(mut new_rt) => {
            let (sounds_after, panels_after) = {
                let mut w = world.lock();
                let map = new_rt.mats.remap_from(&w.mats);
                w.grid.remap(&map);
                w.mats = new_rt.mats.clone();
                let sounds_after = new_rt.audio.clips.len();
                let panels_after = new_rt.ui.panels.len();
                // 音效和 UI 面板整体换新；正在播放的那次不打断。
                w.audio = std::mem::take(&mut new_rt.audio);
                w.ui = std::mem::take(&mut new_rt.ui);
                // 精灵资产也整体换新 —— 图集是刚刚重新读的 txt，
                // 类型是刚刚重新声明的。**实例按类型名保留**（见 SpriteWorld::reload），
                // 所以 F5 之后精灵还在原地，只是换了造型 / 行为。
                let atlases = new_rt.sprite_atlases.clone();
                let defs = new_rt.sprite_defs.clone();
                w.sprites.reload(atlases, defs);
                (sounds_after, panels_after)
            };
            // **两类资产的版本号都会「凑巧相等」，必须显式强制重建。**
            //
            // 原因：它们的 version 都是从 0 开始、每注册一个就 +1。
            // 热重载得到的是一个**全新的** model，重新声明同样 N 个东西之后
            // version 又回到 N —— 和重载前一模一样。渲染层判等就直接 return，
            // 于是「改了音效 / 改了面板，按 F5 却什么也没变」。
            //
            // 这类 bug 特别隐蔽：不报错、不崩、界面看上去也在跑，
            // 只是你改的东西没生效。凡是拿 version 做缓存键的地方，
            // 重载时都要手动失效一遍。
            ui_built.built = false;
            sound_assets.built = false;

            selection.ids = new_rt
                .mats
                .defs()
                .iter()
                .filter(|d| d.id != ID_VOID)
                .map(|d| d.id)
                .collect();
            if selection.index >= selection.ids.len() {
                selection.index = 0;
            }
            for w in &new_rt.warnings {
                warn!("[脚本] {w}");
            }
            // 外观表也在这次重载里读过了。解析失败时 `look` 是 `None` ——
            // 保留上一套，而不是把画面打回中性外观：改坏一个十六进制数
            // 不该让整个画面的配色突然消失。
            if let Some(l) = new_rt.look.take() {
                info!("外观表：{} · {} 档光", l.name, l.ramp.len());
                look.0 = l;
            }
            info!(
                "热重载完成：{} 元素 / {} 反应 / {} 行为 / {} 钩子 / {} 音效 / {} 面板",
                new_rt.mats.len().saturating_sub(1),
                new_rt.reactions.total(),
                new_rt.behaviors.len(),
                new_rt.hook_count(),
                sounds_after,
                panels_after,
            );
            scripts.0 = new_rt;
            ctl.reloads += 1;
        }
        Err(e) => error!("热重载失败，保留旧脚本：{e}"),
    }
}
