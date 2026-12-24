# -*- coding: utf-8 -*-
"""声音总控 —— 默认背景音乐 + 总开关 + 音乐开关（全局状态）
============================================================

UI 面板（`ui/10_console.py`）、按键（`hooks/20_sound.py`）和播放闸门
（`engine.play`）都要读同一份状态，所以放在 `scripts/` 根目录 ——
子目录脚本是「被执行的配置」，不是拿来互相 import 的。

三条状态：

* ``MUSIC``  默认背景音乐（曲目在 `scripts/sounds/` 音效库里，ASCII 记谱）；
* ``muted``  声音**总开关**：True = 全静音（`engine.play` 直接拒绝播放）；
* ``music_on`` 背景音乐开关：总开关开着时它才真正出声。

F5 热重载会把这里清零 → 回到默认（总开关开、音乐开）。已经响着的循环
音乐会活过重载（那是 Bevy 实体），而 `_voice` 编号丢了 —— 所以
`play_music()` 会先请求「停掉全部声音」再起新的，保证永远只有一条循环。
"""

MUSIC = "gaoshanliushui"     # 默认背景音乐：《高山流水》（scripts/sounds/ 音效库）

_muted = [False]
_music_on = [True]
_voice = [None]


def muted():
    return _muted[0]


def set_muted(on):
    """声音总开关。开 → 恢复背景音乐（音乐开关还开着的话）；关 → 全部清场。"""
    _muted[0] = bool(on)
    if on:
        if _music_on[0]:
            play_music()
    else:
        stop_music()


def music_on():
    return _music_on[0]


def _stop_all():
    try:
        from engine import stop_all_sounds
        stop_all_sounds()
    except Exception:      # noqa: BLE001
        pass


def play_music():
    """开始 / 恢复循环背景音乐。总开关关着时不出声，但记住「该响」。

    为什么先清场再起：热重载后旧循环还响着但编号已丢，直接 play 会叠成
    两条。`stop_all_sounds` 是内核命令（下一帧生效），先排它再排新播放，
    两条命令按顺序到内核，结果正好是「旧的死、新的起」。
    """
    if _voice[0] is not None:
        return _voice[0]
    if _muted[0]:
        return None
    try:
        from engine import play
        _stop_all()
        _voice[0] = play(MUSIC, volume=0.28, loop=True)
    except Exception:      # noqa: BLE001
        _voice[0] = None
    return _voice[0]


def stop_music():
    """停掉背景音乐（停不掉的就清场 —— 热重载后编号丢了只能这么办）。"""
    if _voice[0] is not None:
        try:
            from engine import stop
            stop(_voice[0])
        except Exception:      # noqa: BLE001
            pass
    else:
        _stop_all()
    _voice[0] = None


def set_music(on):
    """背景音乐开关。True = 开（总开关关着则静默等待）。"""
    _music_on[0] = bool(on)
    if on:
        play_music()
    else:
        stop_music()


def toggle_music():
    set_music(not _music_on[0])


def _selftest():
    ok = 0
    fails = 0

    def check(name, cond, extra=""):
        nonlocal ok, fails
        if cond:
            ok += 1
            print("  ok   " + name)
        else:
            fails += 1
            print("  FAIL " + name + "  " + extra)

    check(u"默认总开关：开", not muted())
    check(u"默认音乐开关：开", music_on())
    check(u"默认曲目是《高山流水》", MUSIC == "gaoshanliushui")

    set_music(False)
    check(u"音乐开关能关", not music_on())
    set_music(True)
    check(u"音乐开关能开", music_on())

    set_muted(True)
    check(u"总开关能关", muted())
    check(u"静音时 play_music 不出声", play_music() is None)
    set_muted(False)
    check(u"总开关能开", not muted())

    print(u"\n通过 %d，失败 %d" % (ok, fails))
    return 0 if fails == 0 else 1


if __name__ == "__main__":
    raise SystemExit(_selftest())