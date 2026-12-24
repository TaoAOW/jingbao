# -*- coding: utf-8 -*-
"""敌人自动刷怪的全局开关
========================

`sprites/10_slime.py`（刷怪方）和 `hooks/40_ai.py`（UI 开关）都要读它，
所以放在 `scripts/` 根目录 —— 子目录里的脚本是「被执行的配置」，
不是拿来互相 import 的（见 `src/script/mod.rs::module_name`）。

F5 热重载会把模块状态清零 → 回到默认「开」。和 UI 面板重新声明时的
默认值一致，所以面板上的开关和真实状态永远不会互相说谎。
"""

_auto = [True]


def set_auto(on):
    """开 / 关每 10 秒一波的自动刷怪。"""
    _auto[0] = bool(on)


def auto():
    return _auto[0]
