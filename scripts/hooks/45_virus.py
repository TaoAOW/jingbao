# -*- coding: utf-8 -*-
"""
病毒（virus）的 Python 行为 —— 元素数据在 elements/50_virus.txt
===============================================================

元素定义（颜色/物态/密度……）现在是一行 ASCII 文本，但这个元素需要
**真正的逻辑**：扩散、吃植物、自灭。声明式参数表达不了的东西，
就用 `@behavior` 挂钩子 —— 这就是「数据写进 txt、逻辑留在 Python」的边界。

规则：

* 每 6 个 tick，每一格病毒有 10% 概率向周围八格中随机一格扩散（只能进空气）；
* 碰到植物则直接吃掉并转化；
* 每格还有 2% 概率自行消亡，避免整屏被吃光。

**性能警告**：挂了行为的元素，它所在的 chunk 会被内核一直保持活跃
（否则固体自己不动，区块几帧后就休眠，回调永远不会再触发）。
所以这类元素只能「数量不多」。想让满屏几万格都跑自定义逻辑，
唯一的办法是把它表达成声明式参数 + 反应规则，或者干脆写进 Rust 内核。
"""

from engine import behavior, chance, randint


@behavior("virus", interval=6)
def virus_step(w, x, y):
    """``w`` 是 Python 侧的世界句柄，``(x, y)`` 是这一格病毒的位置。

    可以随意读写世界：``w.get`` / ``w.set`` / ``w.paint_circle`` / ``w.count`` …
    完整 API 见 ``docs/架构原理与用法.md``，或者直接在游戏里 ``print(dir(w))``。
    """
    # 小概率自行消亡，防止病毒无限占满屏幕
    if chance(0.02):
        w.set(x, y, "air")
        return

    if not chance(0.10):
        return

    nx = x + randint(-1, 1)
    ny = y + randint(-1, 1)

    target = w.get(nx, ny)
    if target == "air":
        w.set(nx, ny, "virus")
    elif target == "plant":
        # 吃掉植物 —— 这就是「行为逻辑写在 Python 里」的样子
        w.set(nx, ny, "virus")
