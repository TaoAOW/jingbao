//! 织桥操作台。按钮和快捷键进入同一个动作队列。
use super::{
    lab::{Lab, ResultCode, Side},
    run::SpriteActors,
    scene::ReadGrid,
    LabMode, LabRes,
};
use crate::engine::SharedWorld;
use crate::render::{font_at, no_wrap, UiFont};
use bevy::prelude::*;

#[derive(Component, Copy, Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Height(i32),
    Mirror,
    Feedback,
    Wire,
    Run,
    Step,
    Retry,
    Select,
    Take,
    Return,
    Cancel,
    Cast(Side),
}
use Action::*;

const BAR: [(Action, KeyCode, &str); 8] = [
    (Height(-1), KeyCode::ArrowDown, "降低  ↓"),
    (Height(1), KeyCode::ArrowUp, "升高  ↑"),
    (Mirror, KeyCode::KeyM, "镜像  M"),
    (Feedback, KeyCode::KeyF, "反馈  F"),
    (Wire, KeyCode::KeyG, "补线  G"),
    (Step, KeyCode::KeyB, "单拍  B"),
    (Run, KeyCode::Space, "运行  Space"),
    (Retry, KeyCode::KeyR, "重试  R"),
];
impl Action {
    pub fn key(k: &ButtonInput<KeyCode>) -> Option<Self> {
        BAR.iter()
            .find_map(|(a, key, _)| k.just_pressed(*key).then_some(*a))
            .or_else(|| {
                [
                    (KeyCode::Escape, Cancel),
                    (KeyCode::Tab, Select),
                    (KeyCode::KeyC, Take),
                    (KeyCode::KeyV, Return),
                ]
                .into_iter()
                .find_map(|(key, a)| k.just_pressed(key).then_some(a))
            })
    }
}

#[derive(Component)]
pub enum Label {
    Title,
    Guide,
    Stats,
    Formula(Side),
    Key(usize),
}
fn color(rgb: u32) -> Color {
    Color::srgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}
pub fn setup(mut cmd: Commands, mode: Res<LabMode>, font: Res<UiFont>) {
    if !mode.on {
        return;
    }
    let line = |label, size, tint| {
        (
            Text::new(""),
            font_at(size, &font),
            no_wrap(),
            TextColor(color(tint)),
            label,
        )
    };
    let panel = Node {
        position_type: PositionType::Absolute,
        width: Val::Percent(100.),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        row_gap: Val::Px(5.),
        padding: UiRect::vertical(Val::Px(12.)),
        ..default()
    };
    let bg = BackgroundColor(Color::srgba(0.026, 0.055, 0.11, 0.94));
    cmd.spawn((
        super::studio::BridgePanel,
        Node {
            top: Val::ZERO,
            ..panel.clone()
        },
        bg,
    ))
    .with_children(|p| {
        p.spawn(line(Label::Title, 19., 0x8df6e4));
        p.spawn(line(Label::Guide, 16., 0xffda8b));
    });
    // 两侧坐标都用桥头作原点。成对显示，便于比较同一个样本的镜像关系。
    for side in Side::ALL {
        let left = side == Side::Left;
        cmd.spawn((
            super::studio::BridgePanel,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(57.),
                left: if left { Val::Percent(5.) } else { Val::Auto },
                right: if left { Val::Auto } else { Val::Percent(5.) },
                padding: UiRect::axes(Val::Px(13.), Val::Px(9.)),
                min_width: Val::Px(166.),
                ..default()
            },
            bg,
            line(
                Label::Formula(side),
                14.,
                if left { 0xffda8b } else { 0x96dfff },
            ),
        ));
    }
    cmd.spawn((
        super::studio::BridgePanel,
        Node {
            bottom: Val::ZERO,
            ..panel
        },
        bg,
    ))
    .with_children(|p| {
        p.spawn(line(Label::Stats, 14., 0xaed2ed));
        p.spawn(Node {
            column_gap: Val::Px(6.),
            ..default()
        })
        .with_children(|row| {
            for (i, (a, _, _)) in BAR.into_iter().enumerate() {
                row.spawn((
                    a,
                    Button,
                    Node {
                        height: Val::Px(36.),
                        width: Val::Px(if a == Run { 112. } else { 84. }),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    BackgroundColor(color(0x1b3048)),
                ))
                .with_children(|b| {
                    b.spawn(line(Label::Key(i), 14., 0xe8f6ff));
                });
            }
        });
    });
}

fn formula(l: &Lab, side: Side, draft: Option<i32>) -> String {
    let i = side.index();
    let k = l.k[i].min(super::lab::SAMPLES - 1);
    let mode = if draft.is_some() {
        "试算"
    } else if l.k[i] > k {
        "完成"
    } else if side == Side::Right && !l.mirror_installed {
        "待安装"
    } else if l.q == (side == Side::Right) {
        "下一拍"
    } else {
        "待命"
    };
    let (title, equation) = if side == Side::Left {
        ("左印 · 旋转", "x = 1 + k")
    } else {
        ("右印 · 镜像", "x = 12 - k")
    };
    let Ok(target) = l.target_at_height(side, k, draft.unwrap_or(l.h)) else {
        return "落点越界".into();
    };
    let p = l.local(target);
    format!(
        "{title}   /   {mode}\n取样  (0, {k})\n{equation} = {}\n拱线落点  ({}, {})",
        p.x, p.x, p.y
    )
}

fn guide(r: &LabRes, l: &Lab, next: ResultCode) -> String {
    if let Some(h) = r.draft {
        return format!("试算拱高 {h}    ·    R  按新图重建    /    Esc  保留原桥");
    }
    if r.crossed {
        return "抵达右岸！   试试用另一种拱高过桥，或按 R 再来一次".into();
    }
    if l.complete {
        return if r.armed {
            "桥已合龙    ·    按住 D 走到右岸，W 可跳跃"
        } else {
            "桥已合龙    ·    先按 A 回到左岸，再按 D 过桥"
        }
        .into();
    }
    if l.held > 0 {
        return "右井首滴已取出    ·    观察断供时的分路，按 V 归还".into();
    }
    if next == ResultCode::ActorBlocked {
        return "落点有人    ·    按 A 或 D 让开冰面".into();
    }
    if next == ResultCode::Occupied {
        return "红叉处撞岩了    ·    按 ↑ 抬高拱线，直到越过岩顶".into();
    }
    if !l.mirror_installed {
        return "点左岸金色印座试施，按 M 装上镜像印，让右井也能供水".into();
    }
    if next == ResultCode::SideDone {
        return "这一侧已用完    ·    Tab 切换到另一侧".into();
    }
    if !l.feedback {
        return "按 F 接入反馈    ·    每成功冻结一格，自动换到对岸".into();
    }
    if !l.clock.filled {
        return "点下方环路的金色缺口，或按 G 接通脉线".into();
    }
    if !l.clock.running {
        return "空格启动时钟    ·    B 试一拍    /    Tab 换边    /    C 暂扣右井首滴".into();
    }
    "脉冲经过右下角的探针时施法    ·    空格暂停    /    G 拆线".into()
}

pub fn update(
    res: Res<LabRes>,
    world: Res<SharedWorld>,
    mut labels: Query<(&Label, &mut Text)>,
    mut buttons: Query<(&Action, &Interaction, &mut BackgroundColor)>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut scale: ResMut<UiScale>,
) {
    if res.editing {
        return;
    }
    let (Some(l), Some(m)) = (&res.lab, res.mats) else {
        return;
    };
    if let Ok(w) = windows.single() {
        let factor = (w.width() / 790.).min(w.height() / 485.).min(1.25);
        if factor > 0. && scale.0 != factor {
            scale.0 = factor;
        }
    }
    let side = if l.q { Side::Right } else { Side::Left };
    let next = {
        let w = world.lock();
        l.preview(
            side,
            &ReadGrid { grid: &w.grid },
            &m,
            &SpriteActors {
                sprites: &w.sprites,
            },
        )
        .result
    };
    let status = if res.draft.is_some() {
        "试算"
    } else if res.crossed {
        "通关"
    } else if l.complete {
        "合龙"
    } else if l.clock.running {
        "运行"
    } else {
        "待命"
    };
    for (label, mut text) in &mut labels {
        let msg = match label {
            Label::Title => format!(
                "折水成桥  ·  F2 术式工坊     /     {}      ·      {}拱高 {}      ·      冰桥 {} / 12      ·      冷量 {}",
                status, if res.draft.is_some() { "原图" } else { "" }, l.h, l.ice, l.cold
            ),
            Label::Guide => guide(&res, l, next),
            Label::Formula(side) => formula(l, *side, res.draft),
            Label::Stats => {
                let last = l
                    .last
                    .map(|v| format!("{} #{}  {}岸  {}", v.cause.text(),v.seq, v.side.text(), v.result.hint()))
                    .unwrap_or_else(|| "等待第一拍".into());
                format!(
                    "左井 {}    右井 {}      |      Q = {}  {}岸      |      {}      |      A D 移动    W 跳跃",
                    l.water[0],
                    l.water[1],
                    u8::from(l.q),
                    side.text(),
                    last
                )
            }
            Label::Key(i) => match BAR[*i].0 {
                Wire if l.clock.filled => "拆线  G",
                Run if l.clock.running => "暂停  Space",
                Retry if res.draft.is_some() => "应用  R",
                _ => BAR[*i].2,
            }
            .into(),
        };
        if **text != msg {
            **text = msg;
        }
    }
    for (&a, i, mut bg) in &mut buttons {
        let on = match a {
            Mirror => l.mirror_installed,
            Feedback => l.feedback,
            Wire => l.clock.filled,
            Run => l.clock.running,
            Retry => res.draft.is_some(),
            _ => false,
        };
        let locked = !matches!(a, Retry | Height(_)) && (l.complete || res.draft.is_some())
            || (a == Step && l.clock.running);
        let tint = if locked {
            0x121d30
        } else if *i == Interaction::Pressed {
            0x95613c
        } else if *i == Interaction::Hovered {
            0x385d85
        } else if on {
            0x116961
        } else {
            0x203753
        };
        if bg.0 != color(tint) {
            bg.0 = color(tint);
        }
    }
}
