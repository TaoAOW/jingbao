//! 音频：**声音和图片一样，也用 ASCII 记谱**。
//!
//! # 这份模块只做一件事
//!
//! 收下 Python 合成好的 **WAV 字节**，交给 Bevy 播放。它**不做任何音频合成**。
//!
//! 为什么这样切：合成逻辑（音高换算、波形、包络、混音）几乎一定会反复调，
//! 放在 Python 里可以脱离引擎单独跑、单独测、单独听；而 Rust 这边只是
//! 「拿字节建一个 asset，需要的时候播一下」。这跟 `Sheet`（图集）是同一个思路：
//!
//! ```text
//!   scripts/sounds/hit.txt        ← 纯文本记谱
//!        │  chiptune.py 解析 + 合成 + 打包成 WAV
//!        ▼  WAV 字节（RIFF 头 + PCM）
//!   jingbao.define_sound(name, wav, duration)
//!        ▼
//!   AudioSource { bytes }        ← Bevy 直接收内存字节，不落盘
//!        ▼
//!   AudioPlayer + PlaybackSettings
//! ```
//!
//! 规范见 `docs/ASCII音频规范.md`。

pub mod render;

use std::collections::HashMap;
use std::sync::Arc;

/// 一个已注册的音效。
#[derive(Clone)]
pub struct SoundClip {
    pub name: String,
    /// 完整的 WAV 文件字节（RIFF 头 + PCM 数据）。
    ///
    /// 用 `Arc<[u8]>` 是因为它要同时被「资源注册表」和 Bevy 的
    /// `AudioSource { bytes }` 持有 —— 共享一段不可变字节，避免复制。
    pub wav: Arc<[u8]>,
    pub duration: f32,
}

/// 一次播放请求。Python 只能往里塞，真正的播放在 Bevy 系统里做。
#[derive(Clone, Debug)]
pub struct PlayRequest {
    /// 播放编号。脚本拿到它之后可以用 `w.stop(voice)` 停掉这一次播放。
    pub voice: u64,
    pub name: String,
    pub volume: f32,
    /// 倍速（1.0 = 原速）。调高就是「同一个音效按不同音高播放」。
    pub speed: f32,
    pub looping: bool,
}

/// 音频状态。和 `UiModel` 一样放在 `World` 里，
/// 所以 Python 和 Rust 看到的是同一份数据。
///
/// 可 `Clone` 是为了让自检能复制一份来跑测试而不影响真实世界。
#[derive(Default, Clone)]
pub struct Audio {
    pub clips: Vec<SoundClip>,
    index: HashMap<String, usize>,
    pub queue: Vec<PlayRequest>,
    /// 要停掉的播放编号（循环的背景音乐主要靠它收场）。
    pub stops: Vec<u64>,
    /// 请求「停掉全部声音」的旗子（`StopAllSounds` 命令置位，渲染层消费）。
    pub stop_all: bool,
    /// 播放编号分配器。从 1 开始，0 留给「无效」。
    next_voice: u64,
    /// 注册表版本号。变了就让渲染层重建 `AudioSource` asset。
    pub version: u32,
    /// 累计播放次数，HUD 里显示，用来确认声音真的在触发。
    pub played: u64,
}

impl Audio {
    /// 音频设备能不能打开由 Bevy 自己处理：开不了它会打一条 warning，
    /// `AudioPlayer` 组件会被直接丢掉，游戏照常跑。这里不做多余的探测。
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, clip: SoundClip) -> usize {
        self.version = self.version.wrapping_add(1);
        if let Some(&i) = self.index.get(&clip.name) {
            self.clips[i] = clip;
            return i;
        }
        let i = self.clips.len();
        self.index.insert(clip.name.clone(), i);
        self.clips.push(clip);
        i
    }

    pub fn clip(&self, name: &str) -> Option<&SoundClip> {
        self.index.get(name).map(|&i| &self.clips[i])
    }

    pub fn names(&self) -> Vec<String> {
        self.clips.iter().map(|c| c.name.clone()).collect()
    }

    /// 入队一次播放，返回播放编号（找不到名字返回 `None`）。
    ///
    /// 编号从 1 开始递增，可以拿它去调 [`Audio::stop`]。
    pub fn play(&mut self, name: &str, volume: f32, speed: f32, looping: bool) -> Option<u64> {
        if self.clip(name).is_none() {
            return None;
        }
        self.next_voice += 1;
        let voice = self.next_voice;
        self.queue.push(PlayRequest {
            voice,
            name: name.to_string(),
            volume: volume.clamp(0.0, 4.0),
            speed: speed.clamp(0.05, 8.0),
            looping,
        });
        Some(voice)
    }

    /// 停掉某一次播放。已经在队列里、还没轮到播的直接撤掉；
    /// 已经在响的会被渲染层销毁。
    ///
    /// 返回值表示**「撤掉了一条还没播的请求」**。已经在响的 voice 这里无法知道
    /// （那属于 Bevy 的实体世界），所以不参与返回值的判断 —— 以前写成
    /// `in_queue || voice > 0`，那个 `voice > 0` 恒真，等于返回值没有意义。
    pub fn stop(&mut self, voice: u64) -> bool {
        let before = self.queue.len();
        self.queue.retain(|r| r.voice != voice);
        let cancelled = self.queue.len() != before;
        self.stops.push(voice);
        cancelled
    }

    pub fn drain(&mut self) -> Vec<PlayRequest> {
        std::mem::take(&mut self.queue)
    }

    pub fn drain_stops(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.stops)
    }
}
