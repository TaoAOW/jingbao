//! 无窗口验收：把一局算完，用一行 JSON 报出来。
//!
//! # 为什么是「Rust 只算，Python 只比」
//!
//! 任务书 3.3 / 5·A1 的要求是「把 JSON 当验收数据，用 Python 标准库读取并与
//! 无窗口输出比对即可。**业务代码绝不读取期望答案**」。
//!
//! 于是这里只做一件事：按命令行给的**参数**跑一局，把结果打出来。
//! 它不知道 `bridge-cases.json` 里写了什么，也不会去打开那个文件 ——
//! 期望值只有 `scripts/bridge_check.py` 知道。这样「代码里偷偷写死 12 格」
//! 这类作弊在结构上就做不到：二进制根本没有答案可读。

use super::lab::{Cause, Lab, LabParams, MatSet, MemGrid, NoActors, Side, SAMPLES, WATER_PER_BANK};
use super::math;
use super::wire::Clock;

/// 输出的标记前缀（方便 Python 从启动日志里挑出来）。
pub const PREFIX: &str = "BRIDGE ";

/// 命令行参数里取一个值。
fn arg_value(args: &[String], key: &str) -> Option<String> {
    let i = args.iter().position(|a| a == key)?;
    args.get(i + 1).cloned()
}

fn arg_num<T: std::str::FromStr>(args: &[String], key: &str) -> Option<T> {
    arg_value(args, key).and_then(|v| v.parse().ok())
}

/// 一次「测试夹具动作」：第 `req` 拍之前，把某一侧井口首滴扣走 / 放回。
#[derive(Clone, Copy, Debug)]
pub struct Event {
    pub req: u64,
    pub withdraw: bool,
    pub side: Side,
}

/// 解析 `--event 1:withdraw:R` / `--event 4:restore:R`。
pub fn parse_event(s: &str) -> Option<Event> {
    let mut it = s.split(':');
    let req: u64 = it.next()?.parse().ok()?;
    let act = it.next()?;
    let side = match it.next().unwrap_or("R") {
        "L" | "l" => Side::Left,
        _ => Side::Right,
    };
    Some(Event {
        req,
        withdraw: act.eq_ignore_ascii_case("withdraw"),
        side,
    })
}

/// 一局的参数（从命令行来）。
#[derive(Clone, Debug)]
pub struct CaseArgs {
    pub name: String,
    pub params: LabParams,
    pub requests: u64,
    pub events: Vec<Event>,
    pub trace: bool,
}

pub fn parse_case(args: &[String]) -> CaseArgs {
    let mut params = LabParams::default();
    if let Some(h) = arg_num::<i32>(args, "--h") {
        params.h = h;
    }
    if let Some(c) = arg_num::<i32>(args, "--cold") {
        params.cold = c;
    }
    if let Some(f) = arg_num::<i32>(args, "--feedback") {
        params.feedback = f != 0;
    }
    if let Some(m) = arg_num::<i32>(args, "--mirror") {
        params.mirror_installed = m != 0;
    }
    if let Some(w) = arg_num::<i32>(args, "--water") {
        params.water_per_bank = w;
    }
    if let Some(rock) = arg_value(args, "--rock") {
        let v: Vec<i32> = rock
            .split(',')
            .filter_map(|s| s.trim().parse().ok())
            .collect();
        if v.len() == 4 {
            params.rock = ((v[0], v[1]), (v[2], v[3]));
        }
    }
    let mut events = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--event" {
            if let Some(e) = args.get(i + 1).and_then(|s| parse_event(s)) {
                events.push(e);
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    CaseArgs {
        name: arg_value(args, "--name").unwrap_or_else(|| "case".to_string()),
        requests: arg_num::<u64>(args, "--requests").unwrap_or(12),
        trace: args.iter().any(|a| a == "--trace"),
        params,
        events,
    }
}

/// 跑一局，返回 JSON 行（不含前缀）。
pub fn run_case(mats: &MatSet, args: &CaseArgs) -> String {
    let lab = Lab::new(args.params);
    let mut grid = MemGrid::new(160, 96);
    super::scene::build(&mut grid, mats, &lab.params);
    let mut lab = lab;

    let actors = NoActors;
    let mut trace: Vec<String> = Vec::new();
    let mut q_after: Vec<u8> = Vec::new();
    let mut ok = 0i32;
    let mut fail = "none".to_string();
    let mut blocked: Option<(i32, i32)> = None;
    let mut last_side = Side::Left;

    for step in 0..args.requests {
        let req = step + 1;
        for ev in args.events.iter().filter(|e| e.req == req) {
            let cell = match ev.side {
                Side::Left => lab.world(lab.left_well_local(0)),
                Side::Right => lab.world(lab.right_well_local(0)),
            };
            if ev.withdraw {
                lab.withdraw(&mut grid, mats, cell);
            } else {
                lab.restore(&mut grid, mats, cell);
            }
        }

        let side = if lab.q { Side::Right } else { Side::Left };
        last_side = side;
        let before_fails = fail != "none";
        let rec = lab.request(&mut grid, mats, &actors, side, Cause::Debug, None);
        if rec.result.ok() {
            ok += 1;
        } else {
            if !before_fails {
                fail = rec.result.name().to_string();
                blocked = Some((rec.target.0 - args.params.origin.0, rec.target.1 - args.params.origin.1));
            }
        }
        trace.push(format!("{}:{}", rec.side.tag(), rec.result.name()));
        q_after.push(u8::from(rec.q_after));
    }

    let s = lab.summary();
    let mut out = String::new();
    out.push('{');
    out.push_str(&format!("\"name\":\"{}\"", args.name));
    out.push_str(&format!(",\"h\":{}", args.params.h));
    out.push_str(",\"y_by_x\":[");
    for x in args.params.span.0..=args.params.span.1 {
        if x > args.params.span.0 {
            out.push(',');
        }
        let rise = math::arch_rise(args.params.span.0, args.params.span.1, args.params.h, x)
            .unwrap_or(0);
        out.push_str(&format!("{}", -rise));
    }
    out.push(']');
    out.push_str(&format!(",\"requests\":{}", s.requests));
    out.push_str(&format!(",\"ok\":{}", ok));
    out.push_str(&format!(",\"fail\":\"{}\"", fail));
    out.push_str(&format!(",\"ice\":{}", s.ice));
    out.push_str(&format!(",\"water\":{}", s.water));
    out.push_str(&format!(",\"cold\":{}", s.cold));
    out.push_str(&format!(",\"q\":{}", s.q));
    out.push_str(&format!(",\"k\":[{},{}]", s.k[0], s.k[1]));
    out.push_str(&format!(",\"complete\":{}", s.complete));
    out.push_str(&format!(",\"balanced\":{}", s.balanced));
    out.push_str(&format!(",\"last_side\":\"{}\"", last_side.tag()));
    match blocked {
        Some((x, y)) => out.push_str(&format!(",\"blocked_target\":[{x},{y}]")),
        None => out.push_str(",\"blocked_target\":null"),
    }
    out.push_str(",\"q_after\":[");
    for (i, q) in q_after.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!("{q}"));
    }
    out.push(']');
    out.push_str(",\"trace\":[");
    for (i, t) in trace.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(t);
        out.push('"');
    }
    out.push(']');
    if args.trace {
        out.push_str(",\"csv\":[");
        for (i, rec) in lab.log.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push('"');
            out.push_str(&rec.to_csv(args.params.origin));
            out.push('"');
        }
        out.push(']');
    }
    out.push('}');
    out
}

/// `--bridge-affine`：仿射与拱形的独立自证（不含任何期望答案）。
pub fn run_affine() -> String {
    let mut out = String::from("{\"affine\":[");
    let pts = [(0, 0), (2, 3), (-3, 0)];
    for (i, (x, y)) in pts.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let p = math::Vec2i::new(*x, *y);
        let l = math::plane_left(p).unwrap_or(math::Vec2i::new(0, 0));
        let r = math::plane_right(p).unwrap_or(math::Vec2i::new(0, 0));
        out.push_str(&format!(
            "{{\"p\":[{x},{y}],\"left\":[{},{}],\"right\":[{},{}]}}",
            l.x, l.y, r.x, r.y
        ));
    }
    out.push_str("],\"arch\":[");
    for h in 0..=3 {
        if h > 0 {
            out.push(',');
        }
        out.push_str(&format!("{{\"h\":{h},\"y\":["));
        for x in math::BRIDGE_SPAN.0..=math::BRIDGE_SPAN.1 {
            if x > math::BRIDGE_SPAN.0 {
                out.push(',');
            }
            let rise = math::arch_rise(math::BRIDGE_SPAN.0, math::BRIDGE_SPAN.1, h, x).unwrap_or(0);
            out.push_str(&format!("{}", -rise));
        }
        out.push_str("]}");
    }
    out.push_str("]}");
    out
}

/// `--bridge-clock`：真实脉线跑出来的请求时刻，和桥的进度无关。
pub fn run_clock(take: u64) -> String {
    let mut clock = Clock::default_ring();
    clock.fill_gap();
    let _ = clock.start();
    let mut at = Vec::new();
    let mut guard = 0u64;
    while at.len() < take as usize && guard < 200_000 {
        guard += 1;
        if let Some(e) = clock.advance() {
            at.push(e.substep);
        }
    }
    let mut out = String::from("{\"requests_at\":[");
    for (i, s) in at.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!("{s}"));
    }
    out.push_str(&format!(
        "],\"substeps_per_wire\":{},\"sampled\":{},\"samples_per_side\":{}",
        clock.substeps_per_wire,
        at.len(),
        SAMPLES
    ));
    out.push_str(&format!(",\"water_per_bank\":{}", WATER_PER_BANK));
    out.push('}');
    out
}

/// 解析并跑一局（给 `main` 用）。返回退出码。
pub fn run(args: &[String], mats: &crate::engine::MaterialRegistry) -> i32 {
    let matset = match MatSet::resolve(mats) {
        Ok(m) => m,
        Err(missing) => {
            eprintln!("[bridge] 缺少元素：{missing}（练习场无法建场）");
            return 2;
        }
    };
    if args.iter().any(|a| a == "--bridge-affine") {
        println!("{PREFIX}{}", run_affine());
        return 0;
    }
    if args.iter().any(|a| a == "--bridge-clock") {
        let take = arg_num::<u64>(args, "--take").unwrap_or(12);
        println!("{PREFIX}{}", run_clock(take));
        return 0;
    }
    let case = parse_case(args);
    println!("{PREFIX}{}", run_case(&matset, &case));
    0
}
