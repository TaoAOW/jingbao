# -*- coding: utf-8 -*-
"""音效演示 —— ASCII 记谱 → WAV 字节 → 播放。

这个文件本身就是「声音怎么用」的完整例子：

1. `on_start` 里用 `sound("名字")` 把 `scripts/sounds/名字.txt` 合成并注册；
2. 用 `play("名字")` 播放，拿到一个播放编号；
3. 用 `stop(编号)` 停掉（循环的背景音乐需要它）；
4. 按键触发效果音；`on_tick` 里按世界统计量（成片的火）触发。

记谱格式见 `docs/ASCII音频规范.md`；不想开游戏只想听，
可以直接 `python scripts/chiptune.py boom out.wav` 导出 wav。
"""

from engine import log, on_key, on_start, on_tick, play, sound

import soundmix

#: 要加载的音效。名字 = scripts/sounds/<名字>.txt
#: （`bgm` 仍注册着 —— 自检场景 7 用它在无头环境测循环播放；默认曲目见 soundmix.MUSIC）
SOUNDS = ("bgm", "gaoshanliushui", "bling", "jump", "boom", "sizzle")
#: 「火/岩浆」音效的限流：这类声音很吵，不能连着响
_last_sfx = [-999]


# ---------------------------------------------------------------------------
# 注册音效：**必须在模块顶层做**
# ---------------------------------------------------------------------------
#
# 音效和元素、图集、UI 面板一样，属于「资产声明」，只能在**脚本加载期**注册
# （内核那时在收 `define_*` 的调用）。放在 `on_start` 里会报
# 「脚本解释器处于加载状态」的反面 —— 运行时已经没有收资产的口子了。
#
# 所以规矩很简单：
#   * 模块顶层：`sound("boom")` —— 声明用哪些声音；
#   * `on_start` / `on_key` / `on_ui`：`play("boom")` —— 什么时候响。
_LOADED = {}
for _name in SOUNDS:
    _clip = sound(_name)
    _LOADED[_name] = _clip
    log("[音效] %-7s %6.3f 秒  %7d 字节 WAV" % (_clip.name, _clip.duration, len(_clip.wav)))
del _name, _clip


@on_start
def start_music(w):
    # 背景音乐循环播（默认曲目《高山流水》，见 soundmix.MUSIC）。音量压低，免得盖住效果音。
    soundmix.play_music()
    log("[音效] 已注册 %d 个音效，背景音乐开始循环（%s），按 M 或面板开关"
        % (len(_LOADED), soundmix.MUSIC))


@on_key
def sound_keys(w, key):
    if key == "KeyM":
        # 开关背景音乐。状态在 `soundmix` 里 —— 和 UI 面板的开关共用同一份，
        # 两个入口怎么点都不会互相说谎。
        soundmix.toggle_music()
        log("[音效] 音乐：%s" % ("开" if soundmix.music_on() else "关"))

    elif key == "KeyJ":
        play("jump", volume=0.8)
        log("[音效] 播 jump")

    elif key == "KeyK":
        # speed 用来做「同一个音效的不同变体」：低一点的爆炸声
        play("boom", volume=0.9, speed=0.75)
        log("[音效] 播 boom（0.75 倍速 = 更闷更沉）")

    elif key == "KeyL":
        play("sizzle", volume=0.9)
        log("[音效] 播 sizzle")


@on_tick
def fire_sfx(w, tick, dt):
    """世界里出现成片的火时，偶尔响一声「嘶嘶」。

    这是「游戏事件驱动声音」的最小例子：内核只管物理，脚本隔几十 tick
    看一眼世界的统计量，觉得该响了就播一下。

    **别每 tick 查。**

    `w.count()` 要扫全图，60Hz 下会吃掉整个 Python 预算（默认 2.5ms），
    所以这里隔 60 tick 才查一次，且带 2 秒的播放间隔。
    """
    if tick % 60 != 0:
        return
    if tick - _last_sfx[0] < 120:       # 最短间隔 2 秒
        return
    if w.count("fire") > 40:
        play("sizzle", volume=0.6)
        _last_sfx[0] = tick
