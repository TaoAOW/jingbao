# -*- coding: utf-8 -*-
"""
经典反应表
============

这里演示两种反应写法，以及它们各自该用在什么地方。

===================================  ==========================================
写法                                  适用场景
===================================  ==========================================
``reaction(a, b, into_a=, into_b=)``  规则简单、发生频繁。**全部在 Rust 里跑**，
                                      内循环里没有任何 Python 开销。
``@py_reaction(a, b)``                需要一段代码才能决定结果。内核只负责
                                      发现「两个元素挨着」，然后限量回调。
===================================  ==========================================

绝大多数化学都该用第一种。「火点燃木头」每帧可能发生几千次，写成回调
帧率会立刻塌掉；而「酸腐蚀病毒」这种稀有事件写成回调毫无压力。
"""

from engine import chance, log, py_reaction, reaction

# ---------------------------------------------------------------------------
# 火参与的
# ---------------------------------------------------------------------------

# 水浇灭火，自己变成蒸汽
reaction("fire", "water", into_a="air", into_b="steam", chance=0.9)

# 点燃油、火药（发生得很快）
reaction("fire", "oil", into_a="fire", into_b="fire", chance=0.55)
reaction("fire", "gunpowder", into_a="fire", into_b="fire", chance=0.85)

# 木头 / 植物是「慢燃料」：每次判定只烧一格，小概率让它缓慢蔓延
reaction("fire", "wood", into_a="fire", into_b="fire", chance=0.045)
reaction("fire", "plant", into_a="fire", into_b="fire", chance=0.22)

# ---------------------------------------------------------------------------
# 岩浆参与的
# ---------------------------------------------------------------------------

# 岩浆遇水：自己凝固成石头，水变成蒸汽
reaction("lava", "water", into_a="stone", into_b="steam", chance=0.35)

# 岩浆点燃有机物
reaction("lava", "wood", into_a="lava", into_b="fire", chance=0.30)
reaction("lava", "plant", into_a="lava", into_b="fire", chance=0.55)
reaction("lava", "oil", into_a="lava", into_b="fire", chance=0.70)

# ---------------------------------------------------------------------------
# 酸溶解（酸自己不消耗，被溶的变成空气）
# ---------------------------------------------------------------------------

reaction("acid", "stone", into_a="acid", into_b="air", chance=0.015)
reaction("acid", "sand", into_a="acid", into_b="air", chance=0.05)
reaction("acid", "wood", into_a="acid", into_b="air", chance=0.04)
reaction("acid", "plant", into_a="acid", into_b="air", chance=0.09)
reaction("acid", "gunpowder", into_a="acid", into_b="air", chance=0.12)

# ---------------------------------------------------------------------------
# 蒸汽冷凝（拿石头当「冷表面」的近似）
# ---------------------------------------------------------------------------

reaction("steam", "stone", into_a="water", into_b="stone", chance=0.015)

# ---------------------------------------------------------------------------
# 需要一段代码才能裁决的反应
# ---------------------------------------------------------------------------


@py_reaction("acid", "virus", chance=0.5, name="酸腐蚀病毒")
def acid_eats_virus(w, ax, ay, bx, by):
    """``(ax, ay)`` 永远是 ``a``（酸）那一格，``(bx, by)`` 永远是 ``b``（病毒）那一格。

    内核已经帮你把扫描方向归一化了，所以这两条坐标的含义是稳定的。
    """
    # 病毒死了；酸有一半概率被消耗掉
    w.set(bx, by, "air")
    if chance(0.5):
        w.set(ax, ay, "air")


@py_reaction("water", "virus", chance=0.25, name="水稀释病毒")
def water_dilutes_virus(w, ax, ay, bx, by):
    """演示「裁决型」反应：能不能发生、发生成什么，全由脚本说了算。"""
    if chance(0.35):
        w.set(bx, by, "plant")  # 被水泡过之后退化成一株植物


# ---------------------------------------------------------------------------
# 地下生态：繁茂植被 / 水晶 / 地狱
# ---------------------------------------------------------------------------

# 洞穴植物也会烧（比木头快，和植物差不多）
reaction("fire", "moss", into_a="fire", into_b="fire", chance=0.30)
reaction("fire", "vine", into_a="fire", into_b="fire", chance=0.30)
reaction("fire", "mushroom", into_a="fire", into_b="fire", chance=0.35)

# 酸能腐蚀水晶与砂岩 —— 沙漠/水晶洞穴不是绝对安全的
reaction("acid", "crystal", into_a="acid", into_b="air", chance=0.06)
reaction("acid", "sandstone", into_a="acid", into_b="air", chance=0.05)

# 岩浆慢慢把灰烬压成地狱岩 —— 地狱的地形在自我生长
reaction("lava", "ash", into_a="lava", into_b="hellrock", chance=0.02)

log(u"经典反应表已注册")
