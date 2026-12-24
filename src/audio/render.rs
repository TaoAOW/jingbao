//! 音频的 Bevy 侧：把内存里的 WAV 字节变成可播放的 asset。
//!
//! 关键在于 Bevy 的 `AudioSource` 就是这个形状：
//!
//! ```ignore
//! pub struct AudioSource { pub bytes: Arc<[u8]> }
//! ```
//!
//! 它只是「一段音频文件字节」，解码在播放时才发生。所以我们**不需要写文件、
//! 不需要自定义 Decode、不需要碰 rodio/cpal 的 API** ——
//! `assets.add(AudioSource { bytes })` 就完事了。
//!
//! 解码走的是 `wav` feature（底层 hound）。这也是为什么关掉音频格式的
//! `symphonia-*` 那些 feature 也没关系：我们只喂 WAV。

use std::collections::HashMap;

use bevy::audio::{AudioPlayer, PlaybackSettings, Volume};
use bevy::prelude::*;

use crate::engine::SharedWorld;

/// 已注册音效的 asset 句柄。
#[derive(Resource, Default)]
pub struct SoundAssets {
    pub handles: HashMap<String, Handle<AudioSource>>,
    pub version: u32,
    pub built: bool,
    /// 播放编号 → 播放实体。`stop` 和「播完自动清理」都靠它。
    pub voices: HashMap<u64, Entity>,
}

/// 挂在播放实体上，用来把它和播放编号对上。
#[derive(Component)]
pub struct VoiceId(pub u64);

/// 注册表变了就把所有音效重新建成 asset。
///
/// 图省事全量重建：音效通常只有几个，做增量 diff 的收益抵不上出错的概率。
pub fn ensure_sound_assets(
    world: Res<SharedWorld>,
    mut sa: ResMut<SoundAssets>,
    mut sources: ResMut<Assets<AudioSource>>,
) {
    let guard = world.lock();
    let audio = &guard.audio;
    if sa.built && sa.version == audio.version {
        return;
    }

    sa.handles.clear();
    for clip in &audio.clips {
        let handle = sources.add(AudioSource {
            bytes: clip.wav.clone(),
        });
        sa.handles.insert(clip.name.clone(), handle);
    }
    sa.version = audio.version;
    sa.built = true;

    if !audio.clips.is_empty() {
        info!(
            "音效已就绪：{} 个（{}）",
            audio.clips.len(),
            audio
                .clips
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
}

/// 把 Python 排进队列的播放请求变成真正的 Bevy 音频实体。
///
/// 每播一次就 spawn 一个实体（带 `PlaybackSettings::DESPAWN`），
/// 所以同一个音效可以叠加播放，播完自己销毁，不需要手动回收。
pub fn play_queued(
    world: Res<SharedWorld>,
    mut sa: ResMut<SoundAssets>,
    mut commands: Commands,
) {
    let requests = world.lock().audio.drain();
    if requests.is_empty() {
        return;
    }
    let mut played = 0u64;
    for req in requests {
        let Some(handle) = sa.handles.get(&req.name) else {
            warn!("要播放的音效 {:?} 没有注册", req.name);
            continue;
        };
        let mut settings = if req.looping {
            PlaybackSettings::LOOP
        } else {
            PlaybackSettings::DESPAWN
        };
        settings.volume = Volume::Linear(req.volume);
        settings.speed = req.speed;
        let e = commands
            .spawn((AudioPlayer::new(handle.clone()), settings, VoiceId(req.voice)))
            .id();
        sa.voices.insert(req.voice, e);
        played += 1;
    }
    if played > 0 {
        world.lock().audio.played += played;
    }
}

/// 处理 `w.stop(voice)`：把对应的播放实体销毁。循环的背景音乐主要靠它收场。
pub fn stop_queued(world: Res<SharedWorld>, mut sa: ResMut<SoundAssets>, mut commands: Commands) {
    let (stops, stop_all) = {
        let mut w = world.lock();
        let stops = w.audio.drain_stops();
        let stop_all = w.audio.stop_all;
        w.audio.stop_all = false;
        (stops, stop_all)
    };
    for voice in stops {
        if let Some(e) = sa.voices.remove(&voice) {
            commands.entity(e).despawn();
        }
    }
    if stop_all {
        for (_voice, e) in sa.voices.drain() {
            commands.entity(e).despawn();
        }
    }
}

/// 清掉已经自然播完（实体被 `DESPAWN` 回收）的编号，避免 `voices` 无限增长。
pub fn reap_voices(mut sa: ResMut<SoundAssets>, alive: Query<(Entity, &VoiceId)>) {
    if sa.voices.len() < 32 {
        return; // 少量播放不值得每帧查一遍
    }
    let live: HashMap<u64, Entity> = alive.iter().map(|(e, v)| (v.0, e)).collect();
    sa.voices.retain(|voice, e| live.get(voice) == Some(e));
}
