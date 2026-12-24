# -*- coding: utf-8 -*-
"""脚本 UI 演示 —— 面板由 Python 声明，由 Rust/Bevy 渲染。

这个文件演示三件事：

1. **声明一个面板**：`ui.panel(...)` 一次把整张控件表交给内核；
2. **接收点击**：`@on_ui` 收到 ``(uid, value)``；
3. **指挥引擎**：按钮里调 `set_paused()` / `set_brush()` / `select_material()`
   这些命令（它们排队到下一帧生效，见 engine.py 里的说明）。

中文能正常显示，是因为内核给 UI 文本挂了一个带 CJK 字形的字体
（`assets/fonts/NotoSansSC-VF.ttf`）。换成拉丁字母的默认字体，这里全是方块。
"""

from engine import (clear_world, log, on_start, on_ui, play, rebuild_terrain,
                    select_material, set_brush, set_paused, stop, ui)

import soundmix
import weather

#: 笔刷可选元素。顺序就是 `ui.choice` 里轮换的顺序。
PICKABLE = ["stone", "sand", "water", "lava", "acid"]

# 面板放左下角，分两栏并排。
#
# 一开始是做成一整块长面板的，结果 15 个控件竖着排下来比窗口还高，底边被裁掉了。
# 拆成两栏既解决了高度问题，也说明「面板可以有多个」—— 每个 `ui.panel` 都是独立的。
# 位置上要避开：左上角是引擎 HUD，右上角是元素面板。
ui.panel(
    "world",
    title="沙盘控制台",
    x=14, y=200, width=250,
    widgets=[
        ui.label("—— 世界 ——", uid="h.world"),
        ui.button("清空世界", "act.clear"),
        ui.button("重建地形", "act.rebuild"),

        ui.separator(uid="h.sep1"),
        ui.label("—— 天气 ——", uid="h.weather"),
        ui.choice("天气", "act.weather", weather.labels(),
                  index=weather.index_of(weather.current())),

        ui.separator(uid="h.sep2"),
        ui.label("—— 模拟 ——", uid="h.sim"),
        ui.toggle("暂停模拟", "act.pause", value=False),
        ui.stepper("笔刷半径", "act.brush", value=6, min=0, max=32, step=1),
        ui.slider("分段滑条", "act.demo", value=5, min=0, max=12, step=1, notches=13),
    ],
)

ui.panel(
    "sound",
    title="声音与笔刷",
    x=278, y=200, width=250,
    widgets=[
        ui.label("—— 声音 ——", uid="h.snd"),
        ui.toggle("声音总开关", "act.master", value=not soundmix.muted()),
        ui.toggle("背景音乐", "act.music", value=soundmix.music_on()),
        ui.button("试听爆炸", "act.boom"),
        ui.button("试听嘶嘶声", "act.sizzle"),

        ui.separator(uid="h.sep3"),
        ui.label("—— 笔刷元素 ——", uid="h.mat"),
        ui.choice("当前元素", "act.pick", PICKABLE, index=0),
        ui.label("点一下试试 → on_ui", uid="h.tip"),
    ],
)



@on_start
def ui_ready(w):
    for pid in ui.panels():
        log("[UI] 面板 %s 已声明，控件：%s" % (pid, ui.widgets(pid)))


@on_ui
def on_widget(w, uid, value):
    """所有控件点击都走这里。`uid` 就是声明时那个 action 字符串。"""
    log("[UI] 点击 %s → %s" % (uid, value))

    if uid == "act.clear":
        n = clear_world()
        play("boom", volume=0.45, speed=1.7)      # 高倍速 = 短促的"唰"

    elif uid == "act.rebuild":
        rebuild_terrain()
        play("bling", volume=0.7)

    elif uid == "act.pause":
        paused = bool(value)
        set_paused(paused)
        # 暂停时用更低沉的一声，听觉上就能分辨状态
        play("bling", volume=0.55, speed=0.7 if paused else 1.3)

    elif uid == "act.weather":
        weather.set_weather(weather.name_at(int(value)))
        play("bling", volume=0.5, speed=1.2)
        log("[UI] 天气 → %s" % weather.current())

    elif uid == "act.brush":
        set_brush(value)

    elif uid == "act.demo":
        # 分段滑条只是演示控件，滑到哪一格就播一个同音高的音
        play("jump", volume=0.35, speed=0.6 + 0.09 * value)

    elif uid == "act.master":
        # 声音总开关：关 = 全静音（engine.play 会直接拒绝播放），
        # 开 = 恢复（音乐开关还开着就接着响）。
        soundmix.set_muted(not bool(value))
        play("bling", volume=0.5, speed=1.0)
        log("[UI] 声音总开关 %s" % ("开" if value else "关"))

    elif uid == "act.music":
        # 背景音乐开关。状态在 soundmix 里，和 M 键共用同一份。
        soundmix.set_music(bool(value))
        log("[UI] 背景音乐 %s" % ("开" if value else "关"))

    elif uid == "act.pick":
        name = PICKABLE[int(value)]
        select_material(name)
        play("bling", volume=0.5, speed=1.0 + 0.05 * value)

    elif uid == "act.boom":
        play("boom", volume=0.8)

    elif uid == "act.sizzle":
        play("sizzle", volume=0.8)
