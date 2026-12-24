# -*- coding: utf-8 -*-
"""
引擎配置 —— 第二个被加载的脚本
================================

文件名必须是 `config.py`，它由内核**固定第二个执行**（第一个是 `engine.py`），
因为在它之后加载的元素脚本可能会引用这里设定的世界尺寸。

改完存盘，在游戏里按 `F5` 热重载即可生效：世界尺寸、窗口大小、模拟频率
都会重新应用（世界尺寸变化会重建网格，场景内容会被清空）。
"""

from engine import config, log

config(
    # 窗口标题（中文没问题，这个字符串是交给操作系统画的）
    title=u"晶胞 / Jingbao —— Rust 内核 + Python 胶水",

    # 网格尺寸。**这不是一屏的大小，是整个世界的大小。**
    #
    # 3200×640 是地形生成器（`scripts/terraingen.py`）的默认尺寸，
    # 对应 `scripts/maps/world.txt` 里那张地图。两者必须一致，
    # 否则地形脚本会拒绝铺设（见 `hooks/50_terrain.py`）。
    #
    # 改这里之后必须重新生成地图：
    #     python scripts/terraingen.py new <种子>
    grid_w=3200,
    grid_h=640,

    # 每格占几个屏幕像素。**它决定的是镜头能看多宽，不是世界多宽。**
    #
    # 渲染层只把「看得见的那一块」刷成纹理（见 `src/render.rs` 的 `Viewport`），
    # 所以 3200 格宽的世界和 400 格宽的世界开销完全一样。
    # 3 像素/格 → 1200×675 的窗口正好看到 400×225 格。
    # 觉得视野太小就在游戏里按 `-` 拉远（那是运行时缩放，不用改这里）。
    cell_px=3,

    # 模拟频率与初始倍速
    sim_hz=60,
    steps_per_tick=1,

    # 每 2 个 tick 扫一次反应，省一半时间，画面上看不出差别
    reaction_interval=2,

    # Python 回调的两道闸门：先限量，再限时
    max_requests_per_step=256,
    python_budget_ms=2.5,

    # 随机种子：固定它，同一套脚本每次跑出来的演化都一样
    seed=20260103,

    brush_radius=6,
)

log(u"config.py 已应用")
