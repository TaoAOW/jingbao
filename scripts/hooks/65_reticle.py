# -*- coding: utf-8 -*-
"""准星 —— 施法 UI 的地基
========================

这个文件只有一件事：**让光标在世界上有一个看得见的落点。**

为什么它值得单独一个文件
------------------------
在它之前，施法是这样的：你在某个地方按下左键，然后猜「刚才那一块是不是
落在我以为的地方」。预制件越大越糟 —— 一个 11×13 的半加器，差三格就
有一半埋进岩层里，而画面只会告诉你「它没亮」。

准星把「我在打哪」变成一件**看得见**的事。它同时也是后面所有瞄准类
交互的地基：咒认鼠标边上的那个人、预制件预览落点、以后如果要做的
「瞄准射线」也都会读同一个 `w.cursor()`。

技术上它就是一个精灵：不占格子、不参与模拟、不会被火点着。
每 tick 读一次光标，瞬移过去。没有光标（鼠标在窗口外）就原地不动。
"""

from engine import log, on_start, on_tick, sprite, sprite_behavior

#: 7×7 的括号准星。`gravity=0` + `ai="none"`：它不该有物理。
sprite("reticle", atlas="reticle", gravity=0.0, ai="none")

#: 图集边长的一半，用来把准星**居中**在光标所在的那一格上。
_HALF = 3

_reticle = [None]


def _ensure(w):
    """保证世界里恰好有一个准星。

    不用 `@on_start` 生成：`on_start` 会被「重建地形」重跑，而且它有可能被
    时间预算饿死（见 50_terrain.py 里那段血泪）。所以改成每 tick 检查一次 ——
    反正 `sprite_count` 是 O(n)，n 是精灵总数，几十。
    """
    if w.sprite_count("reticle") > 0:
        return
    sid = w.spawn("reticle", 0.0, 0.0)
    if sid is not None:
        _reticle[0] = sid
        log("[UI] 准星就位")


@on_tick
def reticle_tick(w, tick, dt):
    _ensure(w)
    if tick % 20 != 0:
        return
    c = w.cursor()
    if c is None:
        return
    for sid in w.sprite_ids("reticle"):
        w.sprite_teleport(sid, c[0] - _HALF, c[1] - _HALF)


@sprite_behavior("reticle", interval=1)
def reticle_follow(w, sid):
    """每一 tick 都跟一遍 —— 走 `on_tick` 会有一帧的延迟，准星就会拖影。"""
    c = w.cursor()
    if c is None:
        return
    w.sprite_teleport(sid, c[0] - _HALF, c[1] - _HALF)
