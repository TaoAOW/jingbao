//! 显式 --bridge-tour 才运行。经过键盘、物理与绘制系统，截图只读游戏画面。
use super::LabRes;
use crate::engine::SharedWorld;
use bevy::{
    prelude::*,
    render::view::screenshot::{save_to_disk, Screenshot},
};

#[derive(Default)]
pub struct Tour {
    phase: u8,
    frames: u32,
    key: Option<KeyCode>,
    started: Option<f32>,
}

pub fn play(
    mut cmd: Commands,
    mut tour: Local<Tour>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    res: Res<LabRes>,
    time: Res<Time<Real>>,
    world: Res<SharedWorld>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(l) = res.lab.as_ref() else { return };
    if time.elapsed_secs() - *tour.started.get_or_insert(time.elapsed_secs()) > 60. {
        panic!(
            "织桥试玩超时 phase={} ice={} hero={:?}",
            tour.phase,
            l.ice,
            world
                .lock()
                .sprites
                .insts
                .iter()
                .map(|s| (s.x, s.y, s.grounded))
                .collect::<Vec<_>>()
        );
    }
    if let Some(k) = tour.key.take() {
        keys.release(k);
    }
    tour.frames += 1;
    let mut snap = |name: &str| {
        std::fs::create_dir_all("records/bridge").unwrap();
        cmd.spawn(Screenshot::primary_window())
            .observe(save_to_disk(format!("records/bridge/tour-{name}.png")));
    };
    use KeyCode::*;
    let key = match tour.phase {
        0 if tour.frames >= 24 => {
            snap("start");
            None
        }
        1 if tour.frames >= 10 => Some(KeyM),
        2 => Some(KeyF),
        3 => Some(KeyG),
        4 => Some(Space),
        5 if l.seq >= 9 => {
            assert_eq!(l.ice, 8);
            assert_eq!(l.last.unwrap().result, super::lab::ResultCode::Occupied);
            snap("blocked");
            Some(Space)
        }
        6 if tour.frames >= 10 => Some(ArrowUp),
        7 => Some(ArrowUp),
        8 if tour.frames >= 5 => {
            assert_eq!((l.h, res.draft, l.ice), (0, Some(2), 8));
            snap("draft");
            None
        }
        9 if tour.frames >= 10 => Some(KeyR),
        10 => {
            assert_eq!((l.h, l.ice, l.clock.filled), (2, 0, true));
            Some(Space)
        }
        11 if l.complete && res.armed => {
            assert_eq!((l.seq, l.ice, l.last.unwrap().substep), (12, 12, 690));
            assert!(l.ledger_balanced());
            snap("built");
            None
        }
        12 if tour.frames >= 10 => {
            keys.press(KeyD);
            None
        }
        13 if res.crossed => {
            keys.release(KeyD);
            None
        }
        14 if tour.frames >= 8 => {
            snap("clear");
            None
        }
        15 if tour.frames >= 36 => {
            println!("BRIDGE TOUR PASS · h=0 blocked -> h=2 rebuilt -> 12 / 690 -> crossed");
            exit.write(AppExit::Success);
            None
        }
        _ => return,
    };
    if let Some(k) = key {
        keys.press(k);
        tour.key = Some(k);
    }
    tour.phase += 1;
    tour.frames = 0;
}

/// 只写验收截图，不触碰玩家存档。
pub fn editor(
    mut cmd: Commands,
    mut tour: Local<Tour>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    res: Res<LabRes>,
    time: Res<Time<Real>>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(s) = &res.studio else { return };
    if time.elapsed_secs() - *tour.started.get_or_insert(time.elapsed_secs()) > 40. {
        panic!(
            "工坊试玩超时 phase={} map={} score={}",
            tour.phase,
            s.b.level,
            s.b.score()
        );
    }
    if let Some(k) = tour.key.take() {
        keys.release(k);
    }
    tour.frames += 1;
    if tour.frames < 5 {
        return;
    }
    let mut snap = |name: &str| {
        std::fs::create_dir_all("records/editor").unwrap();
        cmd.spawn(Screenshot::primary_window())
            .observe(save_to_disk(format!("records/editor/{name}.png")));
    };
    use KeyCode::*;
    let key = match tour.phase {
        0 if tour.frames >= 28 => {
            snap("start");
            None
        }
        1 => Some(Digit5),
        2 => Some(ArrowUp),
        3 => {
            assert_eq!(s.b.pattern.matrix(5).det(), 0);
            snap("overlap");
            None
        }
        4 => Some(KeyZ),
        5 => Some(Digit1),
        6 => Some(ArrowUp),
        7 => Some(Digit6),
        8 => Some(ArrowUp),
        9 => {
            assert_eq!(
                s.b.pattern.encode().trim(),
                include_str!("../../blueprints/moon.rune").trim()
            );
            snap("preview");
            None
        }
        10 | 14 | 21 => Some(Space),
        11 | 15 | 22 if s.b.score() == 8 => {
            assert_eq!(s.b.cold, 0);
            snap(["moon", "well", "ridge"][s.b.level]);
            None
        }
        12 | 16 => Some(Space),
        13 | 17..=20 => Some(KeyT),
        23 => Some(F2),
        24 => {
            assert!(!res.editing);
            Some(F2)
        }
        25 if tour.frames >= 20 => {
            assert!(res.editing && s.cleared == [true; 3]);
            println!("EDITOR TOUR PASS · collision / undo / 3 maps / F2");
            exit.write(AppExit::Success);
            None
        }
        _ => return,
    };
    if let Some(k) = key {
        keys.press(k);
        tour.key = Some(k);
    }
    tour.phase += 1;
    tour.frames = 0;
}
