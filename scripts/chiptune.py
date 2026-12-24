# -*- coding: utf-8 -*-
"""
晶胞 ASCII 音频 —— 用文本记谱，用脚本合成波形
================================================================

这是本项目里**唯一一处把字符变成声音**的地方。它不依赖 Bevy、不依赖内核，
甚至不依赖 `jingbao` 模块 —— 纯函数、可单独运行、可单独测试：

    python scripts/chiptune.py            # 跑内置自检并打印一段波形的 ASCII 预览
    python scripts/chiptune.py hit        # 合成 scripts/sounds/hit.txt 并打印预览
    python scripts/chiptune.py hit out.wav   # 顺便导出成 wav 文件（可以用播放器听）

和 `pixelart.py`（ASCII 图集）是同一个思路：
**资产用文本描述 → 脚本转成运行时数据 → 内核只收字节。**


一、为什么要用文本记谱
----------------------------------------------------------------

常规做法是往项目里塞 `hit.wav`。但：

* 二进制文件在 git 里看不出改了什么；
* 想「把音调高一点」「把衰减调慢一点」就得开音频软件；
* 一个 8 秒的 44.1kHz 立体声 WAV 有 1.4 MB，而同样内容的文本只有 300 字节。

文本记谱的代价是音色简单（方波/三角波/噪声那一档，也就是 FC / GB 时代的音色）。
对像素游戏来说，这恰恰是对的味道。


二、文件格式（v1，严格定义）
----------------------------------------------------------------

行首空白一律先剥掉再判断。三种行：

    ┌ 注释 : "#" 开头，但不是 "###"
    ├ 分节 : "###" <空白> <类型> [<空白> <名字>]
    └ 数据 : 其余非空行，属于当前分节

分节类型：

    ### meta             整首曲子的参数
    ### track <名字>     一条音轨

**meta 节**每行 ``<键> = <值>``（值后面的内容忽略，可以随手写注释）：

    ┌──────────────┬────────┬────────────────────────────────────┐
    │ 键            │ 默认   │ 含义                                │
    ├──────────────┼────────┼────────────────────────────────────┤
    │ bpm          │ 120    │ 每分钟拍数                          │
    │ steps        │ 8      │ 每拍分几格（4 = 十六分音符）        │
    │ sample_rate  │ 44100  │ 采样率                              │
    │ volume       │ 1.0    │ 总音量 0..1                         │
    │ title        │ (空)   │ 给日志看的名字                      │
    └──────────────┴────────┴────────────────────────────────────┘

**track 节**每行 ``<键> = <值>``，其中 ``notes`` 比较特殊：

    wave    = square      # sine / square / pulse / saw / triangle / noise
    volume  = 0.6
    attack  = 0.005       # 起音时长（秒）
    decay   = 0.35        # 从峰值衰减到 0 的时长（秒）
    duty    = 0.5         # 仅 pulse：占空比 0..1
    detune  = 0           # 音分偏差，给同一条旋律叠两层会很厚
    pan     = 0           # 预留（v1 单声道，忽略）
    notes   = C4 . E4 . G4 . . .

``notes`` 的语法：

    C4      音名 + 八度。A4 = 440Hz，C4 = 中央 C
    C#4     升号（也可写 Db4）
    .       休止符（这一格静音）
    -       延音（继续上一个音，用于拉长音符）
    |       纯装饰性分隔符，解析时被忽略（方便按小节排版）

音名可用：C C# D D# E F F# G G# A A# B。


三、一个完整的例子
----------------------------------------------------------------

    # scripts/sounds/hit.txt

    ### meta
    bpm = 150
    steps = 8

    ### track lead
    wave = square
    volume = 0.55
    decay = 0.18
    notes = C5 . G4 . E4 . | . .

    ### track bass
    wave = triangle
    volume = 0.5
    decay = 0.4
    notes = C3 . . . . . | . .


四、声音怎么算出来的（合成管线）
----------------------------------------------------------------

    1. 每格时长 = 60 / bpm / steps 秒
    2. 每条音轨按 notes 逐格生成样本：
         - 频率由音名换算    f = 440 * 2 ** ((midi - 69) / 12)
         - 波形按 wave 逐样本求值
         - 包络：attack 线性升到 1，然后线性衰减到 0（decay）
         - "." 休止、"-" 延音（延音会继续用同一个音的包络，所以能拉长）
    3. 所有音轨逐样本相加，再乘 total_volume / 音轨数，最后硬限幅到 [-1, 1]
    4. 转成 16 位小端 PCM，套上 RIFF/WAV 头

因为每一步都是纯函数、确定性随机，**同一份文本每次合成的字节完全一致** ——
自检可以直接比对字节，不需要容差。


五、对外契约（换实现时必须保持不变的部分）
----------------------------------------------------------------

``load(name, path=None, directory=None, register=True) -> Clip``

    Clip.name         str   音效名
    Clip.sample_rate  int   采样率
    Clip.channels     int   声道数（v1 恒为 1）
    Clip.pcm          bytes 16 位小端 PCM，长度 = 帧数 × 声道数 × 2
    Clip.duration     float 时长（秒）
    Clip.wav          bytes 完整 WAV 文件字节（RIFF 头 + PCM）

内核侧的接收端是 ``jingbao.define_sound(name, wav_bytes, duration)``；
Rust 把 `wav` 直接塞进 Bevy 的 ``AudioSource { bytes }`` —— 不落盘、不解码、
不依赖任何音频库。只要 ``Clip`` 仍是这个形状，整条链路就可以随意重写。

**注意**：内核只认 ``Clip.wav``，所以换实现时**必须**保证它是合法的 WAV
（Bevy 那边用 hound 解码，格式限 PCM）。其它字段是给脚本和自检用的。
"""

from __future__ import annotations

import io
import math
import os
import re
import struct
import sys
import wave

#: 音效文件默认放在哪。相对本文件定位，换目录也不会坏。
DEFAULT_SOUND_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "sounds")

#: 半音名 → 相对 C 的半音数
_SEMITONES = {
    "C": 0, "C#": 1, "DB": 1, "D": 2, "D#": 3, "EB": 3, "E": 4, "FB": 4,
    "F": 5, "F#": 6, "GB": 6, "G": 7, "G#": 8, "AB": 8, "A": 9, "A#": 10,
    "BB": 10, "B": 11, "CB": 11,
}

WAVES = ("sine", "square", "pulse", "saw", "triangle", "noise")

_SECTION_RE = re.compile(r"^###\s*(\S+)\s*(.*?)\s*$")
_NOTE_RE = re.compile(r"^([A-Ga-g])([#b]?)(-?\d)$")


class SoundError(Exception):
    """记谱/合成错误。消息里一定带文件名和位置，方便直接跳过去改。"""


# ---------------------------------------------------------------------------
# 解析（纯函数，不碰文件系统）
# ---------------------------------------------------------------------------

class Track(object):
    __slots__ = ("name", "wave", "volume", "attack", "decay", "duty", "detune",
                 "notes", "line_no")

    def __init__(self, name, line_no):
        self.name = name
        self.wave = "square"
        self.volume = 0.6
        self.attack = 0.004
        self.decay = 0.30
        self.duty = 0.5
        self.detune = 0.0
        self.notes = []
        self.line_no = line_no

    def __repr__(self):
        return "<Track %s wave=%s %d 格>" % (self.name, self.wave, len(self.notes))


class Tune(object):
    """解析结果：元信息 + 若干音轨。**尚未合成**。"""

    def __init__(self):
        self.meta = {}
        self.tracks = []
        self.warnings = []


def _split_assignment(raw):
    """``左边 = 右边`` → ``(左, 右边的第一个 token)``。

    和 pixelart.py 用同一条规则，理由也一样：值只取第一个空白分隔的 token，
    后面随便写注释，不需要定义任何注释语法。
    """
    parts = raw.rsplit("=", 1)
    if len(parts) != 2:
        return None
    left, right = parts
    tokens = right.split()
    return left.strip(), (tokens[0] if tokens else "")


def _f(text, default, what, filename, line_no):
    if text == "":
        return float(default)
    try:
        return float(text)
    except ValueError:
        raise SoundError("%s:%d: %s 应该是数字，收到 %r" % (filename, line_no, what, text))


def parse(text, filename="<string>"):
    """把记谱文本解析成 :class:`Tune`。**纯函数**，不碰磁盘。"""
    if text.startswith("\ufeff"):
        text = text[1:]

    tune = Tune()
    kind = None
    current = None
    line_no = 0

    for raw in text.splitlines():
        line_no += 1
        stripped = raw.strip()

        m = _SECTION_RE.match(stripped)
        if m:
            kind = m.group(1).lower()
            name = m.group(2).strip()
            if kind == "track":
                current = Track(name or ("track%d" % len(tune.tracks)), line_no)
                tune.tracks.append(current)
            elif kind in ("meta", "config"):
                current = None
            else:
                raise SoundError(
                    "%s:%d: 未知的分节类型 %r（可用：meta / track）"
                    % (filename, line_no, kind))
            continue

        if stripped.startswith("#") or not stripped:
            continue
        if kind is None:
            raise SoundError(
                "%s:%d: 数据行出现在任何 '###' 分节之前：%r\n"
                "       记谱要先写 '### meta' 或 '### track <名字>'" % (filename, line_no, raw[:40]))

        split = _split_assignment(raw)
        if split is None:
            raise SoundError("%s:%d: 这一行应形如  key = value   实际：%r"
                             % (filename, line_no, raw.strip()))
        key, value = split
        key = key.lower()

        if kind == "meta":
            tune.meta[key] = value
            continue

        assert current is not None
        if key == "notes":
            current.notes.extend(_parse_notes(raw, filename, line_no))
        elif key == "wave":
            w = value.lower()
            if w not in WAVES:
                raise SoundError("%s:%d: 未知波形 %r（可用：%s）"
                                 % (filename, line_no, value, " / ".join(WAVES)))
            current.wave = w
        elif key == "volume":
            current.volume = _f(value, current.volume, "volume", filename, line_no)
        elif key == "attack":
            current.attack = _f(value, current.attack, "attack", filename, line_no)
        elif key == "decay":
            current.decay = _f(value, current.decay, "decay", filename, line_no)
        elif key == "duty":
            current.duty = _f(value, current.duty, "duty", filename, line_no)
        elif key == "detune":
            current.detune = _f(value, current.detune, "detune", filename, line_no)
        elif key == "pan":
            pass  # v1 单声道，保留键位不报错
        else:
            tune.warnings.append("%s:%d: 忽略了未知的 track 键 %r" % (filename, line_no, key))

    if not tune.tracks:
        raise SoundError("%s: 一个音轨都没有（至少要写一个 '### track <名字>'）" % (filename,))
    if all(not t.notes for t in tune.tracks):
        raise SoundError("%s: 所有音轨的 notes 都是空的" % (filename,))
    return tune


def _parse_notes(raw, filename, line_no):
    """把 ``notes = C4 . E4 |- .`` 的右边拆成一串音名/符号。

    ``|`` 只是排版用的分隔符，解析时丢掉 —— 这样能按小节对齐着写。
    """
    right = raw.split("=", 1)[1]
    out = []
    for tok in right.replace("|", " ").split():
        t = tok.strip()
        if not t:
            continue
        if t == ".":
            out.append(None)  # 休止
            continue
        if t == "-":
            out.append("-")  # 延音
            continue
        if not _NOTE_RE.match(t):
            raise SoundError(
                "%s:%d: 看不懂的音符 %r\n"
                "       合法写法：C4 / C#4 / Db4 / . （休止） / - （延音） / | （分隔，忽略）"
                % (filename, line_no, t))
        out.append(t)
    return out


def note_to_freq(note):
    """``"A4"`` → 440.0；``"C4"`` → 261.63。"""
    m = _NOTE_RE.match(note)
    if not m:
        raise SoundError("不是合法音名：%r" % (note,))
    letter = m.group(1).upper()
    accidental = m.group(2)
    octave = int(m.group(3))

    key = (letter + accidental).upper()
    semi = _SEMITONES.get(key)
    if semi is None:
        raise SoundError("不是合法音名：%r" % (note,))

    # MIDI 编号：C4（中央 C）= 60，A4 = 69 = 440Hz
    if letter == "C" and accidental == "b":
        midi = 12 * octave + 11        # Cb 其实是低八度的 B
    elif letter == "B" and accidental == "#":
        midi = 12 * (octave + 2)       # B# 其实是高八度的 C
    else:
        midi = 12 * (octave + 1) + semi
    return 440.0 * (2.0 ** ((midi - 69) / 12.0))


# ---------------------------------------------------------------------------
# 合成（纯函数）
# ---------------------------------------------------------------------------

class _Rng(object):
    """确定性 xorshift。噪声轨也要可复现，否则自检没法逐字节比对。"""

    __slots__ = ("s",)

    def __init__(self, seed=0x2545F491):
        self.s = seed | 1

    def next_f(self):
        x = self.s
        x ^= (x << 13) & 0xFFFFFFFFFFFFFFFF
        x ^= x >> 7
        x ^= (x << 17) & 0xFFFFFFFFFFFFFFFF
        self.s = x
        # [-1, 1)
        return ((x >> 11) & 0x1FFFFF) / 1048576.0 - 1.0


def _osc(kind, phase, duty, rng):
    """相位 phase ∈ [0,1)，返回 [-1, 1)。"""
    if kind == "sine":
        return math.sin(phase * 2.0 * math.pi)
    if kind == "square":
        return 1.0 if phase < 0.5 else -1.0
    if kind == "pulse":
        return 1.0 if phase < duty else -1.0
    if kind == "saw":
        return 2.0 * phase - 1.0
    if kind == "triangle":
        return 4.0 * abs(phase - 0.5) - 1.0
    if kind == "noise":
        return rng.next_f()
    return 0.0


class Clip(object):
    """合成结果。字段含义见模块顶部的「对外契约」。"""

    __slots__ = ("name", "sample_rate", "channels", "pcm", "duration", "wav")

    def __init__(self, name, sample_rate, channels, pcm, duration, wav):
        self.name = name
        self.sample_rate = sample_rate
        self.channels = channels
        self.pcm = pcm
        self.duration = duration
        self.wav = wav

    def sample_at(self, i):
        """取第 i 个样本（-32768..32767），调试与自检用。"""
        return struct.unpack_from("<h", self.pcm, i * 2)[0]

    def __repr__(self):
        return "<Clip %s %dHz %.3fs %d 字节>" % (
            self.name, self.sample_rate, self.duration, len(self.wav))


def render(tune, name="clip"):
    """把 :class:`Tune` 合成成 :class:`Clip`。**纯函数**。"""
    sample_rate = int(_f(tune.meta.get("sample_rate", ""), 44100, "sample_rate", name, 0))
    if not (4000 <= sample_rate <= 192000):
        raise SoundError("%s: sample_rate 不合理：%d" % (name, sample_rate))
    bpm = _f(tune.meta.get("bpm", ""), 120.0, "bpm", name, 0)
    steps = max(1, int(_f(tune.meta.get("steps", ""), 8, "steps", name, 0)))
    total_volume = _f(tune.meta.get("volume", ""), 1.0, "volume", name, 0)

    if bpm <= 0:
        raise SoundError("%s: bpm 必须大于 0" % name)

    step_secs = 60.0 / bpm / steps
    step_samples = max(1, int(round(step_secs * sample_rate)))
    length = max(len(t.notes) for t in tune.tracks)
    total = length * step_samples
    if total <= 0:
        raise SoundError("%s: 算出来的长度是 0" % name)

    mix = [0.0] * total
    rng = _Rng()

    for track in tune.tracks:
        if not track.notes:
            continue
        gain = track.volume
        atk = max(0, int(track.attack * sample_rate))
        dec = max(1, int(track.decay * sample_rate)) if track.decay > 0 else total
        # 相位按样本累加，这样延音（"-"）能无缝接着上一个音。
        # 包络也是按**整颗音符**算的（从音符起点数年龄），所以 "-" 是真的拉长，
        # 而不是每一格重新起音 —— 后者听起来会变成一串重复的短音。
        phase = 0.0
        cur_freq = 0.0
        note_start = 0
        for slot, tok in enumerate(track.notes):
            base = slot * step_samples
            if tok is None:            # 休止
                phase = 0.0
                cur_freq = 0.0
                note_start = 0
                continue
            if tok != "-":             # 新音符：换算频率、重置相位、记下起点
                cur_freq = note_to_freq(tok)
                if track.detune:
                    cur_freq *= 2.0 ** (track.detune / 1200.0)
                phase = 0.0
                note_start = base
            if cur_freq <= 0.0:        # 开头就是延音，没有前一个音可延
                continue
            dp = cur_freq / sample_rate
            for i in range(step_samples):
                idx = base + i
                if idx >= total:
                    break
                age = idx - note_start
                # 包络：起音线性升到 1，然后线性衰减到 0
                if age < atk:
                    env = age / atk
                else:
                    env = max(0.0, 1.0 - (age - atk) / dec)
                mix[idx] += _osc(track.wave, phase, track.duty, rng) * env * gain
                phase += dp
                if phase >= 1.0:
                    phase -= math.floor(phase)

    # 归一化：按音轨数缩放，再硬限幅，避免叠轨之后爆音
    scale = total_volume / max(1, len(tune.tracks))
    buf = bytearray(total * 2)
    for i in range(total):
        v = mix[i] * scale
        if v > 1.0:
            v = 1.0
        elif v < -1.0:
            v = -1.0
        struct.pack_into("<h", buf, i * 2, int(v * 32767.0))

    pcm = bytes(buf)
    duration = total / sample_rate
    return Clip(name, sample_rate, 1, pcm, duration, _wrap_wav(pcm, sample_rate, 1))


def _wrap_wav(pcm, sample_rate, channels):
    """套一个标准的 RIFF/WAV 头（16 位 PCM）。"""
    bio = io.BytesIO()
    with wave.open(bio, "wb") as w:
        w.setnchannels(channels)
        w.setsampwidth(2)
        w.setframerate(sample_rate)
        w.writeframes(pcm)
    return bio.getvalue()


# ---------------------------------------------------------------------------
# 载入 + 注册到内核
# ---------------------------------------------------------------------------

#: 已加载过的音效：绝对路径 -> (mtime, Clip)。mtime 做键，F5 改了 .txt 会重新合成。
_CACHE = {}


def resolve_path(name, path=None, directory=None):
    if path:
        return path
    d = directory or DEFAULT_SOUND_DIR
    stem = name[:-4] if name.endswith(".txt") else name
    return os.path.join(d, stem + ".txt")


def load(name, path=None, directory=None, register=True, force=False):
    """读取记谱 → 解析 → 合成 →（可选）注册到内核，返回 :class:`Clip`。

    ``register=False`` 时完全不碰 `jingbao`，于是这个函数可以在**没有引擎**的
    情况下单独调用 —— 这正是 `python scripts/chiptune.py <名字>` 能跑的原因。
    """
    src = resolve_path(name, path=path, directory=directory)
    if not os.path.isfile(src):
        raise SoundError(
            "找不到音效文件：%s\n"
            "       ASCII 记谱应放在 scripts/sounds/<名字>.txt" % src)

    mtime = os.path.getmtime(src)
    hit = _CACHE.get(src)
    if hit and hit[0] == mtime and not force:
        clip = hit[1]
    else:
        with open(src, "r", encoding="utf-8") as fh:
            text = fh.read()
        tune = parse(text, filename=src)
        for w in tune.warnings:
            _warn(w)
        clip = render(tune, name=name)
        _CACHE[src] = (mtime, clip)

    if register:
        _register(clip)
    return clip


def _register(clip):
    """把 WAV 字节交给内核。`jingbao` 不存在时静默跳过（独立运行模式）。"""
    try:
        import jingbao
    except ImportError:
        return clip
    jingbao.define_sound(name=clip.name, wav=clip.wav, duration=clip.duration)
    return clip


def _warn(msg):
    sys.stderr.write("[chiptune] %s\n" % msg)


# ---------------------------------------------------------------------------
# 自检 / 预览
# ---------------------------------------------------------------------------

_DEMO = """
### meta
bpm = 120
steps = 8
sample_rate = 22050

### track lead
wave = square
volume = 0.7
attack = 0.001
decay = 0.2
notes = C4 . E4 . G4 . | C5 - - .

### track bass
wave = triangle
volume = 0.5
decay = 0.5
notes = C2 . . . . . | . .
"""


def _preview(clip, cols=72, rows=11):
    """把波形画成 ASCII —— 音频也能「看得见」。

    画的是**峰值包络**，并按这一段的最高峰值归一化，所以形状看得清楚；
    否则一个满幅的音效会画成一整块实心矩形，什么也看不出来。
    """
    n = len(clip.pcm) // 2
    if n == 0:
        return
    per = max(1, n // cols)

    peaks = []
    for c in range(cols):
        lo = c * per
        hi = min(n, lo + per)
        peak = 0
        for i in range(lo, hi):
            v = abs(clip.sample_at(i))
            if v > peak:
                peak = v
        peaks.append(peak)
    top = max(peaks) or 1

    mid = rows // 2
    grid = [[" "] * cols for _ in range(rows)]
    for c, peak in enumerate(peaks):
        h = int(round(peak / top * mid))
        for r in range(mid - h, mid + h + 1):
            if 0 <= r < rows:
                grid[r][c] = "█"
        grid[mid][c] = "·" if grid[mid][c] == " " else "█"
    for r in range(rows):
        print("    " + "".join(grid[r]))


def _selfcheck():
    print("chiptune 自检")
    t = parse(_DEMO, filename="<demo>")
    assert len(t.tracks) == 2, t.tracks
    assert t.tracks[0].wave == "square"
    assert t.tracks[0].notes[:3] == ["C4", None, "E4"], t.tracks[0].notes
    assert t.tracks[0].notes[6] == "C5" and t.tracks[0].notes[7] == "-", t.tracks[0].notes

    # 音高换算：A4 = 440Hz，A3 低一个八度，C4 ≈ 261.63
    assert abs(note_to_freq("A4") - 440.0) < 1e-6, note_to_freq("A4")
    assert abs(note_to_freq("A3") - 220.0) < 1e-6, note_to_freq("A3")
    assert abs(note_to_freq("C4") - 261.6256) < 0.01, note_to_freq("C4")
    assert abs(note_to_freq("Db4") - note_to_freq("C#4")) < 1e-9

    c = render(t, name="demo")
    assert c.sample_rate == 22050, c.sample_rate
    # 总长 = 最长音轨的格数 × 每格时长；每格 = 60 / bpm / steps
    step = 60.0 / 120.0 / 8.0
    expect = max(len(tr.notes) for tr in t.tracks) * step
    assert abs(c.duration - expect) < 0.01, (c.duration, expect)
    assert len(c.pcm) == int(c.duration * c.sample_rate) * 2
    # WAV 头必须是 RIFF....WAVE
    assert c.wav[:4] == b"RIFF" and c.wav[8:12] == b"WAVE", c.wav[:12]

    # 确定性：两次合成必须逐字节一致
    c2 = render(parse(_DEMO), name="demo")
    assert c.wav == c2.wav, "同样的记谱应该合成出完全一样的字节"

    # 头一拍必须真的有声音，最后一格（延音到尾部）之后应该已经衰减
    head = max(abs(c.sample_at(i)) for i in range(0, 200))
    assert head > 1000, "第一拍应该有明显振幅，实际 %d" % head
    assert max(abs(c.sample_at(i)) for i in range(len(c.pcm) // 2 - 50, len(c.pcm) // 2)) < 30000

    # 报错定位
    for bad, needle in [
        ("### meta\nbpm = 120\n### track t\nnotes = Q9\n", "看不懂的音符"),
        ("### meta\nbpm = 120\n### track t\nwave = wav\nnotes = C4\n", "未知波形"),
        ("### track t\nnotes = C4\n", None),  # 缺 meta 是允许的（有默认值）
        ("notes = C4\n", "分节之前"),
    ]:
        try:
            render(parse(bad, filename="bad.txt"), name="bad")
        except SoundError as e:
            if needle:
                assert needle in str(e), (needle, str(e))
        else:
            if needle:
                raise AssertionError("应当报错但没有：%r" % bad)

    print("  [PASS] 解析 / 音高换算 / 合成 / WAV 头 / 确定性 / 报错定位")
    if os.path.isdir(DEFAULT_SOUND_DIR):
        names = sorted(f[:-4] for f in os.listdir(DEFAULT_SOUND_DIR) if f.endswith(".txt"))
        print("  scripts/sounds/ 下的音效：%s" % (", ".join(names) if names else "(空)"))
    print("  全部通过")
    return 0


def _main(argv):
    if len(argv) <= 1:
        return _selfcheck()
    name = argv[1]
    clip = load(name, register=False)
    print("%r" % clip)
    print("  采样率 %d Hz，单声道，%d 帧，时长 %.3f 秒"
          % (clip.sample_rate, len(clip.pcm) // 2, clip.duration))
    print("  波形预览（横轴 = 时间，纵轴 = 振幅）：")
    _preview(clip)
    if len(argv) > 2:
        with open(argv[2], "wb") as fh:
            fh.write(clip.wav)
        print("  已导出：%s（可以用任意播放器听）" % argv[2])
    return 0


if __name__ == "__main__":
    sys.exit(_main(sys.argv))
