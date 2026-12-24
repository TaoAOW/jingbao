//! 术式编辑器。文字、鼠标与像素画使用同一个 512 × 336 设计坐标。
use super::{editor::*, math::Vec2i as P, LabMode, LabRes};
use crate::{
    engine::SharedWorld,
    render::{font_at, no_wrap, UiFont},
};
use bevy::{prelude::*, window::PrimaryWindow};
use std::io::{self, Write};
use std::path::PathBuf;

// 先写完新文件，再替换原槽，避免写入失败时留下半份蓝图。
fn save_pattern(path: &std::path::Path, p: Pattern) -> io::Result<()> {
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = std::fs::File::create_new(&temp)?;
    let result = (|| {
        file.write_all(p.encode().as_bytes())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Act {
    Map(usize),
    Slot,
    Save,
    Load,
    Exit,
    Shape,
    Basis,
    Probe,
    Run,
    Step,
    Retry,
    Example,
    Select(usize),
    Delta(i32),
    Move(i32),
    Undo,
    Reset,
    Anchor(P),
    Inspect(usize),
    Hint,
}
use Act::*;
#[derive(Copy, Clone)]
pub struct Key {
    pub action: Act,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Key {
    const fn new(action: Act, x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { action, x, y, w, h }
    }
    fn contains(self, (x, y): (i32, i32)) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}
const fn key(a: Act, x: i32, y: i32, w: i32, h: i32) -> Key {
    Key::new(a, x, y, w, h)
}
pub const KEYS: [Key; 27] = [
    key(Map(0), 102, 7, 67, 19),
    key(Map(1), 172, 7, 67, 19),
    key(Map(2), 242, 7, 67, 19),
    key(Slot, 320, 7, 46, 19),
    key(Save, 369, 7, 39, 19),
    key(Load, 411, 7, 39, 19),
    key(Exit, 453, 7, 52, 19),
    key(Shape, 10, 244, 48, 45),
    key(Select(0), 64, 244, 51, 45),
    key(Select(1), 120, 244, 51, 45),
    key(Select(2), 176, 244, 51, 45),
    key(Select(3), 232, 244, 51, 45),
    key(Select(4), 288, 244, 51, 45),
    key(Select(5), 344, 244, 51, 45),
    key(Move(-1), 402, 244, 23, 20),
    key(Delta(-1), 428, 244, 23, 20),
    key(Delta(1), 454, 244, 23, 20),
    key(Move(1), 480, 244, 23, 20),
    key(Undo, 402, 268, 49, 21),
    key(Reset, 454, 268, 49, 21),
    key(Basis, 360, 59, 82, 19),
    key(Probe, 445, 59, 54, 19),
    key(Hint, 10, 302, 50, 23),
    key(Example, 64, 302, 51, 23),
    key(Retry, 309, 302, 48, 23),
    key(Step, 361, 302, 51, 23),
    key(Run, 416, 302, 87, 23),
];
pub fn pos(p: P) -> (i32, i32) {
    (175 + 13 * p.x, 131 + 13 * p.y)
}
fn tile((x, y): (i32, i32)) -> Option<P> {
    let p = P::new((x - 175 + 6).div_euclid(13), (y - 131 + 6).div_euclid(13));
    (p.x.abs() <= X && p.y.abs() <= Y).then_some(p)
}

pub struct Studio {
    pub b: Board,
    pub sel: usize,
    pub probe: usize,
    pub hover: Option<Act>,
    pub dragging: Option<usize>,
    pub cleared: [bool; 3],
    pub slot: usize,
    undo: Vec<Pattern>,
    pub msg: String,
    notice_until: f32,
    pub now: f32,
    pub pulse: f32,
    pub inspect: bool,
    pub hint: bool,
}
impl Studio {
    pub fn new(m: super::lab::MatSet) -> Self {
        Self {
            b: Board::new(m),
            sel: 0,
            probe: 3,
            hover: None,
            dragging: None,
            cleared: [false; 3],
            slot: 1,
            undo: Vec::new(),
            msg: String::new(),
            notice_until: 0.,
            now: 0.,
            pulse: -1.,
            inspect: false,
            hint: false,
        }
    }
    fn notice(&mut self, msg: &str) {
        self.msg = msg.to_string();
        self.notice_until = self.now + 3.;
    }
    fn change(&mut self, p: Pattern) {
        if p != self.b.pattern {
            if self.undo.len() >= 48 {
                self.undo.remove(0);
            }
            self.undo.push(self.b.pattern);
            self.b.pattern = p;
        }
        self.edited();
    }
    fn edited(&mut self) {
        self.b.running = false;
        self.b.cursor = 0;
        self.b.last = None;
        self.notice_until = 0.;
        if self.b.cold < N {
            self.notice("已落冰保留 · R 清空试场")
        }
    }
    fn path(&self) -> PathBuf {
        PathBuf::from(format!("blueprints/slot-{}.rune", self.slot))
    }
    fn load(&mut self, data: &str) {
        if let Some(p) = Pattern::parse(data) {
            self.change(p);
            self.notice("蓝图已载入 · 库存保持不变")
        } else {
            self.notice("蓝图格式有误 · 已保留当前设计")
        }
    }
    pub fn action(&mut self, a: Act) {
        let mut p = self.b.pattern;
        match a {
            Map(i) => {
                self.b.map(i);
                self.probe = 3;
                self.hint = false;
                self.notice_until = 0.;
            }
            Slot => {
                self.slot = self.slot % 3 + 1;
                self.notice("切换图纸槽 · 点保存或读取")
            }
            Save => {
                let ok = std::fs::create_dir_all("blueprints")
                    .and_then(|_| save_pattern(&self.path(), p))
                    .is_ok();
                self.notice(if ok {
                    "已保存卡片与参数"
                } else {
                    "写入失败 · 请检查蓝图目录"
                });
            }
            Load => match std::fs::read_to_string(self.path()) {
                Ok(data) => self.load(&data),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    self.notice("空图纸槽 · 可先保存蓝图")
                }
                Err(_) => self.notice("读取失败 · 已保留当前设计"),
            },
            Example => self.load(include_str!("../../blueprints/moon.rune")),
            Undo => {
                if let Some(old) = self.undo.pop() {
                    self.b.pattern = old;
                    self.edited()
                } else {
                    self.notice("已经是第一版")
                }
            }
            Reset => self.change(Pattern::default()),
            Select(i) => {
                self.sel = i;
                self.notice_until = 0.;
            }
            Inspect(i) => self.probe = i,
            Delta(d) => {
                p.change(self.sel, d);
                self.change(p)
            }
            Move(d) => {
                let j = self.sel as i32 + d;
                if !(0..5).contains(&j) || self.sel == 5 {
                    self.notice("拱线固定在仿射链末尾");
                    return;
                }
                p.reorder(self.sel, j as usize);
                self.sel = j as usize;
                self.change(p)
            }
            Shape => {
                p.shape = (p.shape + 1) % SHAPES.len();
                self.change(p)
            }
            Basis => {
                self.b.basis = (self.b.basis + 1) % BASES.len();
                self.edited()
            }
            Probe => self.probe = (self.probe + 1) % N,
            Anchor(v) => {
                self.b.anchor = v;
                self.edited()
            }
            Retry => {
                self.b.retry();
                self.notice_until = 0.;
                self.probe = 3
            }
            Step => {
                self.b.running = false;
                if self.b.cold > 0 {
                    self.cast();
                }
            }
            Run => {
                if self.b.score() == N {
                    self.action(Map((self.b.level + 1) % 3))
                } else if self.b.cold == 0 {
                    self.notice("水已用完 · R 重置试场")
                } else {
                    self.b.running = !self.b.running;
                    self.b.ticks = 0;
                    self.notice_until = 0.;
                }
            }
            Hint => {
                self.hint = !self.hint;
                self.notice_until = 0.;
            }
            Exit => {}
        }
    }
    pub fn cast(&mut self) {
        self.b.step();
        if let Some((i, _)) = self.b.last {
            self.probe = i
        }
        self.pulse = self.now;
        if self.b.score() == N {
            self.cleared[self.b.level] = true;
        }
    }
    pub fn tick(&mut self) -> bool {
        if !self.b.running {
            return false;
        }
        self.b.ticks += 1;
        if self.b.ticks < 10 {
            return false;
        }
        self.b.ticks = 0;
        self.cast();
        true
    }
    pub fn guide(&self) -> &str {
        if self.now < self.notice_until {
            return &self.msg;
        }
        if self.b.score() == N {
            return if self.cleared.iter().all(|&x| x) {
                "三处地形已修复 · 蓝图可继续改造"
            } else {
                "修复完成 · 携带蓝图前往下一处"
            };
        }
        if self.hint {
            return [
                "折枝旋转 90°，再把拱高调到 1",
                "沿用月泉蓝图，把安装基切到北向",
                "折枝拱线不变，切换到西北斜基",
            ][self.b.level];
        }
        if self.b.running {
            return "按源编号逐滴冻结 · 空格暂停";
        }
        if self.b.cold == 0 {
            return "有冰偏离目标 · 按 R 重置试场";
        }
        let drops = self.b.preview();
        if drops.iter().any(|d| d.mark == Mark::Overlap) {
            return "同格争用 · 右键轮看来源，先到先冻";
        }
        if drops.iter().all(|d| self.b.goal(d.to)) {
            return "全部对齐 · 空格释放术式";
        }
        if self.b.level == 0 && self.b.pattern == Pattern::default() {
            return "选中旋转卡，按 ↑ 让折枝横过来";
        }
        if self.b.level == 0 && self.b.pattern.values == [1, 0, 0, 0, 0, 0] {
            return "点拱线卡，按 ↑ 把中间四格抬高";
        }
        if drops.iter().any(|d| d.mark.bad()) {
            return "红叉处受阻 · 右键选点查看探针";
        }
        [
            "选旋转卡，点 + 让折枝对准金槽",
            "换基让同一张蓝图竖起来",
            "调整安装方向，沿斜壁铺冰",
        ][self.b.level]
    }
    pub fn card_value(&self, i: usize) -> String {
        let j = self.b.pattern.order[i];
        let v = self.b.pattern.values[j];
        match j {
            0 => format!("{}°", v * 90),
            1 => format!("x {v:+}"),
            2 | 4 => {
                if v == 1 {
                    "开启".into()
                } else {
                    "关闭".into()
                }
            }
            3 => format!("k {v:+}"),
            _ => format!("h {v}"),
        }
    }
    fn pointer(&self, xy: (i32, i32), inspect: bool) -> Option<Act> {
        if !inspect {
            if (361..497).contains(&xy.0) && (200..216).contains(&xy.1) {
                return Some(Inspect(((xy.0 - 361) / 17) as usize));
            }
            if let Some(k) = KEYS.iter().find(|k| k.contains(xy)) {
                return Some(k.action);
            }
        }
        let p = tile(xy)?;
        if inspect {
            let drops = self.b.preview();
            return (1..=N)
                .map(|d| (self.probe + d) % N)
                .find(|&i| {
                    let q = drops[i].to;
                    P::new(q.x.clamp(-X, X), q.y.clamp(-Y, Y)) == p
                })
                .map(Inspect);
        }
        Some(Anchor(p))
    }
}

fn keyboard(keys: &ButtonInput<KeyCode>) -> Option<Act> {
    use KeyCode::*;
    [
        (Digit1, Act::Select(0)),
        (Digit2, Act::Select(1)),
        (Digit3, Act::Select(2)),
        (Digit4, Act::Select(3)),
        (Digit5, Act::Select(4)),
        (Digit6, Act::Select(5)),
        (ArrowUp, Delta(1)),
        (ArrowDown, Delta(-1)),
        (ArrowLeft, Move(-1)),
        (ArrowRight, Move(1)),
        (Space, Run),
        (KeyB, Step),
        (KeyR, Retry),
        (KeyZ, Act::Undo),
        (KeyT, Basis),
        (Tab, Probe),
        (KeyH, Hint),
        (KeyL, Load),
        (KeyS, Save),
        (KeyX, Shape),
        (KeyJ, Example),
        (F6, Map(0)),
        (F7, Map(1)),
        (F8, Map(2)),
    ]
    .into_iter()
    .find_map(|(k, a)| keys.just_pressed(k).then_some(a))
}
pub fn input(
    mut res: ResMut<LabRes>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    time: Res<Time>,
    world: Res<SharedWorld>,
) {
    if res.studio.is_none() {
        return;
    }
    if keys.just_pressed(KeyCode::F2) {
        res.editing = !res.editing;
        res.studio.as_mut().unwrap().dragging = None;
        return;
    }
    if !res.editing {
        return;
    }
    let Ok(w) = windows.single() else { return };
    let s = res.studio.as_mut().unwrap();
    s.now = time.elapsed_secs();
    s.inspect = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let xy = w.cursor_position().and_then(|v| {
        let scale = factor(w) * 2.;
        let pt = (v - w.size() * 0.5) / scale + Vec2::new(256., 168.);
        (pt.is_finite() && pt.x >= 0. && pt.x < 512. && pt.y >= 0. && pt.y < 336.)
            .then_some((pt.x as i32, pt.y as i32))
    });
    let right = mouse.just_pressed(MouseButton::Right);
    s.hover = xy.and_then(|v| s.pointer(v, right));
    let mut action = keyboard(&keys);
    if mouse.just_pressed(MouseButton::Left) || right {
        action = s.hover;
        if let Some(Select(i)) = action {
            s.dragging = Some(i)
        }
    }
    if mouse.just_released(MouseButton::Left) {
        if let (Some(i), Some(Select(j))) = (s.dragging.take(), s.hover) {
            if i != j {
                s.sel = i;
                action = Some(Move(j as i32 - i as i32));
            }
        }
    }
    if let Some(a) = action {
        if a == Exit {
            res.editing = false;
            return;
        }
        s.action(a);
        info!(
            "[术式] {:?} map={} score={} cold={}",
            a,
            s.b.level + 1,
            s.b.score(),
            s.b.cold
        );
        world
            .lock()
            .audio
            .play("bling", 0.06, if a == Step { 1.4 } else { 1.1 }, false);
    }
}
fn factor(w: &Window) -> f32 {
    (w.width() / 1024.).min(w.height() / 672.).max(0.001)
}

#[derive(Component)]
pub struct Root;
#[derive(Component)]
pub struct BridgePanel;
#[derive(Component, Clone, Copy)]
pub enum Label {
    Title,
    Legend,
    Chain,
    Mode,
    Head,
    Status,
    Trace,
    Matrix,
    Summary,
    Guide,
    ButtonText(Act),
    Value(usize),
}
const WHITE: u32 = 0xe5f3ff;
const BLUE: u32 = 0x94b6d3;
const GOLD: u32 = 0xffcf83;
const TEAL: u32 = 0x73f0da;
fn color(rgb: u32) -> Color {
    Color::srgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}
pub fn setup(mut cmd: Commands, mode: Res<LabMode>, font: Res<UiFont>) {
    if !mode.on {
        return;
    }
    cmd.spawn((
        Root,
        Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.),
            height: Val::Percent(100.),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
    ))
    .with_children(|p| {
        p.spawn(Node {
            width: Val::Px(1024.),
            height: Val::Px(672.),
            flex_shrink: 0.,
            ..default()
        })
        .with_children(|p| {
            let mut add = |label: Label,
                           x: i32,
                           y: i32,
                           w: i32,
                           h: i32,
                           size: f32,
                           tint: u32,
                           center: bool| {
                p.spawn(Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px((x * 2) as f32),
                    top: Val::Px((y * 2) as f32),
                    width: Val::Px((w * 2) as f32),
                    height: Val::Px((h * 2) as f32),
                    align_items: AlignItems::Center,
                    justify_content: if center {
                        JustifyContent::Center
                    } else {
                        JustifyContent::Start
                    },
                    ..default()
                })
                .with_children(|p| {
                    p.spawn((
                        label,
                        Text::new(""),
                        font_at(size, &font),
                        no_wrap(),
                        TextColor(color(tint)),
                    ));
                });
            };
            use self::Label::*;
            add(Title, 32, 5, 69, 23, 21., WHITE, false);
            add(Legend, 14, 33, 320, 13, 13., WHITE, false);
            add(Chain, 11, 226, 240, 16, 14., TEAL, false);
            add(Mode, 256, 226, 248, 16, 13., BLUE, false);
            add(Head, 361, 39, 140, 17, 17., GOLD, false);
            add(Status, 361, 82, 140, 16, 14., TEAL, false);
            add(Trace, 361, 98, 140, 41, 15., WHITE, false);
            add(Matrix, 361, 140, 140, 41, 14., BLUE, false);
            add(Summary, 361, 184, 140, 16, 15., TEAL, false);
            add(Guide, 122, 302, 183, 23, 15., GOLD, false);
            for k in KEYS {
                let card = matches!(k.action, Select(_) | Shape);
                add(
                    ButtonText(k.action),
                    k.x,
                    k.y + if card { 12 } else { 0 },
                    k.w,
                    if card { 17 } else { k.h },
                    if card { 16. } else { 14. },
                    WHITE,
                    true,
                );
                if let Select(i) = k.action {
                    add(Value(i), k.x, k.y + 27, k.w, 14, 14., TEAL, true)
                }
            }
        });
    });
}
fn button(s: &Studio, a: Act) -> String {
    match a {
        Map(i) => return format!("{}  {}", i + 1, LEVELS[i]),
        Slot => return format!("图纸 {}", s.slot),
        Save => "保存",
        Load => "读取",
        Exit => "织桥 F2",
        Shape => SHAPES[s.b.pattern.shape],
        Select(i) => KINDS[s.b.pattern.order[i]],
        Delta(d) => {
            if d < 0 {
                "-"
            } else {
                "+"
            }
        }
        Move(d) => {
            if d < 0 {
                "←"
            } else {
                "→"
            }
        }
        Undo => "撤销 Z",
        Reset => "清卡",
        Basis => return format!("换基 T   {}", BASES[s.b.basis]),
        Probe => return format!("探针 {}", s.probe + 1),
        Step => "单拍 B",
        Run => {
            if s.b.score() == N {
                "下一关  Space"
            } else if s.b.running {
                "暂停  Space"
            } else {
                "施法  Space"
            }
        }
        Example => "示例 J",
        Hint => "提示 H",
        Retry => "重置 R",
        _ => "",
    }
    .into()
}
fn label_text(s: &Studio, label: Label) -> String {
    use self::Label::*;
    let b = &s.b;
    let p = b.pattern;
    let k = s.probe;
    match label {
        Title => "术式工坊".into(),
        Legend if s.inspect => {
            "紫框 变换前     青点 变换后     金线 探针位移      松开 Shift 返回落点".into()
        }
        Legend => {
            "金框 目标     青色 对齐     蓝色 偏移     红叉 冲突       左键定锚  /  右键探针".into()
        }
        Chain => "术式链    /    拖动卡片排序     ↑ ↓ 调参数".into(),
        Mode => "按住 Shift 看单卡前后     ·     点取样图案换形     ·     Tab 换探针".into(),
        Head => format!(
            "落点推演     /     修复 {} / 3",
            s.cleared.iter().filter(|&&x| x).count()
        ),
        Status
            if {
                let ds = b.preview();
                ds.iter().filter(|d| d.to == ds[k].to).count() > 1
            } =>
        {
            let ds = b.preview();
            format!(
                "{}号 {}    同格 {} 滴",
                k + 1,
                ds[k].mark.text(),
                ds.iter().filter(|d| d.to == ds[k].to).count()
            )
        }
        Status => format!(
            "锚点 {}     {}号  {}",
            b.anchor,
            k + 1,
            b.preview()[k].mark.text()
        ),
        Trace => {
            let v = p.trace(k, s.sel);
            let u = p.trace(k, s.sel + 1);
            let to = b.preview()[k].to;
            format!(
                "取样 {}     {}卡\n{}  →  {}\n{}  {}",
                p.sample(k),
                KINDS[p.order[s.sel]],
                v,
                u,
                if b.placed[k].is_some() {
                    "实际落冰"
                } else {
                    "世界落点"
                },
                to
            )
        }
        Matrix => {
            let m = p.matrix(5);
            let desc = if s.inspect { "单卡" } else { "合成" };
            let m = if s.inspect {
                p.selected_matrix(s.sel)
            } else {
                m
            };
            if s.inspect && s.sel == 5 {
                return "非线性拱线\n两端固定，正中抬升\n高度由 h 控制".into();
            }
            format!(
                "{desc}矩阵       det = {}\n[  {}    {}    {}  ]\n[  {}    {}    {}  ]",
                m.det(),
                m.a,
                m.b,
                m.tx,
                m.c,
                m.d,
                m.ty
            )
        }
        Summary => {
            let d = b.preview();
            let aligned = d.iter().filter(|d| d.mark == Mark::Hit).count() + b.score();
            let bad = d.iter().filter(|d| d.mark.bad()).count();
            format!("对准 {aligned}/8     冲突 {bad}     冷量 {}", b.cold)
        }
        ButtonText(a) => button(s, a),
        Value(i) => s.card_value(i),
        Guide => s.guide().into(),
    }
}
pub fn update(
    res: Res<LabRes>,
    mut roots: Query<&mut Visibility, With<Root>>,
    mut original: Query<&mut Visibility, (With<BridgePanel>, Without<Root>)>,
    mut labels: Query<(&Label, &mut Text)>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut scale: ResMut<UiScale>,
) {
    let Some(s) = &res.studio else { return };
    for mut v in &mut roots {
        v.set_if_neq(if res.editing {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
    for mut v in &mut original {
        v.set_if_neq(if res.editing {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        });
    }
    if !res.editing {
        return;
    }
    if let Ok(w) = windows.single() {
        if scale.0 != factor(w) {
            scale.0 = factor(w);
        }
    }
    for (&label, mut text) in &mut labels {
        let new = label_text(s, label);
        if **text != new {
            **text = new
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn studio() -> Studio {
        Studio::new(super::super::lab::MatSet {
            water: 1,
            ice: 2,
            stone: 3,
            wire: 4,
            spark: 5,
            tail: 6,
        })
    }
    #[test]
    fn roundtrip_does_not_restore_stock() {
        let mut s = studio();
        let path = std::env::temp_dir().join(format!(
            "jb-test-{}-{}.rune",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        save_pattern(&path, s.b.pattern).unwrap();
        s.action(Example);
        let solved = s.b.pattern;
        save_pattern(&path, solved).unwrap();
        s.action(Step);
        s.action(Shape);
        s.action(Basis);
        s.load(&std::fs::read_to_string(&path).unwrap());
        std::fs::remove_file(path).unwrap();
        assert_eq!(s.b.pattern, solved);
        assert_eq!(s.b.basis, 1);
        assert_eq!(s.b.cold, 7);
        assert_eq!(s.b.score(), 1);
        s.load("bad slot");
        assert_eq!(s.b.pattern, solved);
    }
    #[test]
    fn pointer_drag_in_letterboxed_window() {
        // 独立 Bevy 世界，不启动窗口后端，也不接管桌面鼠标。
        let mut app = App::new();
        app.insert_resource(SharedWorld::new(16, 16))
            .insert_resource(LabRes {
                editing: true,
                studio: Some(studio()),
                ..default()
            })
            .init_resource::<Time>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .add_systems(Update, input);
        let mut window = Window::default();
        window.resolution.set(1200., 672.);
        let id = app.world_mut().spawn((window, PrimaryWindow)).id();
        let mut drag = |x: f32, pressed: bool| {
            let world = app.world_mut();
            world
                .get_mut::<Window>(id)
                .unwrap()
                .set_cursor_position(Some(Vec2::new(88. + 2. * x, 520.)));
            let mut mouse = world.resource_mut::<ButtonInput<MouseButton>>();
            mouse.clear();
            if pressed {
                mouse.press(MouseButton::Left);
            } else {
                mouse.release(MouseButton::Left);
            }
            app.update();
        };
        drag(89., true);
        drag(202., false);
        let s = app.world().resource::<LabRes>().studio.as_ref().unwrap();
        assert_eq!(s.b.pattern.order, [1, 2, 0, 3, 4, 5]);
        assert_eq!(s.sel, 2);
        assert_eq!(s.b.cold, N);
    }
    #[test]
    fn all_hitboxes_and_stacked_probe() {
        let mut s = studio();
        for key in KEYS {
            assert_eq!(
                s.pointer((key.x + key.w / 2, key.y + key.h / 2), false),
                Some(key.action)
            );
        }
        for i in 0..N {
            assert_eq!(
                s.pointer((368 + i as i32 * 17, 207), false),
                Some(Inspect(i))
            );
        }
        s.action(Select(4));
        s.action(Delta(1));
        s.probe = 0;
        let q = pos(s.b.anchor);
        assert_eq!(s.pointer(q, false), Some(Anchor(s.b.anchor)));
        for i in [1, 2, 3, 4, 5, 0] {
            let a = s.pointer(q, true).unwrap();
            assert_eq!(a, Inspect(i));
            s.action(a);
        }
    }
    #[test]
    fn edit_pauses_execution_and_preserves_spent_water() {
        let mut s = studio();
        s.action(Example);
        s.action(Run);
        for _ in 0..10 {
            s.tick();
        }
        s.action(Delta(1));
        for _ in 0..80 {
            s.tick();
        }
        assert_eq!(s.b.cold, 7);
        assert!(!s.b.running);
        s.action(Undo);
        s.action(Run);
        for _ in 0..70 {
            s.tick();
        }
        assert_eq!(s.b.score(), 8);
        assert!(s.cleared[0]);
    }
}
