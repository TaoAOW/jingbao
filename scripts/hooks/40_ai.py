# -*- coding: utf-8 -*-
"""AI 工坊 —— 面板按钮 + 造物 + 本地小模型旁白

「工坊」在这个项目里的定位：**不是让模型直接改格子**，而是让模型（或模板）
产出「内容声明」——造什么怪、叫什么、多硬。

当前按钮：

* **工坊造物（模板）** —— 用 `spritesmith` 随机一份配方，现场生成 ASCII 图集、
  注册成新精灵、在主角附近放一只。**完全离线**，同种子可复现；
* **让 AI 造一个敌人** —— 先问本地小模型（Ollama）要一行配方，
  解析成功后按它造；离线/格式不对就自动回落到模板；
* **召唤 5 只史莱姆** / **清空敌人** —— 快速控场；
* **描述这个世界** —— 走本地小模型，读世界简报写一句话。

运行时注册走 `w.sprite_define(name, atlas_text, ...)`：图集是 ASCII 文本，
内核现场解析并加进精灵表 —— 不用改文件、不用重启，F5 也不会清掉。

三条纪律（和旧版一样）：
1. 绝不阻塞主循环 —— 网络请求跑在 `scripts/ai.py` 的后台线程，
   `on_tick` 里只做非阻塞泵；
2. 小模型要短提示词 —— 8B 上下文小，喂多了它会开始编；
3. 结果回调在**主线程**里执行（从 `pump()` 里调），所以可以放心碰 `ui`。
"""

import re

import ai
import spritesmith
import waves
from engine import log, on_tick, on_ui, randint, ui

TAG = "narrate"
FORGE_TAG = "forge"

ui.panel(
    "ai",
    title="AI 工坊",
    x=766, y=200, width=250,
    widgets=[
        ui.label("—— 工坊 ——", uid="ai.title"),
        ui.label("（待命）", uid="ai.status"),
        ui.button("工坊造物（模板）", "ai.forge"),
        ui.button("让 AI 造一个敌人", "ai.ai_forge"),
        ui.separator(uid="ai.sep2"),
        ui.button("召唤 5 只史莱姆", "ai.spawn"),
        ui.button("清空敌人", "ai.clear"),
        ui.toggle("自动刷怪", "ai.autospawn", value=waves.auto()),
        ui.separator(uid="ai.sep"),
        ui.button("描述这个世界", "ai.narrate"),
        ui.label("", uid="ai.result"),
        ui.label("模型：" + str(getattr(ai, "MODEL", "?")), uid="ai.model"),
    ],
)

#: 回调里拿不到世界对象（`ai.on_result` 只给 text/meta），
#: 所以在 on_tick 里存一份。热重载会清空，下一次 tick 就补上。
_last_w = [None]

#: 「让 AI 造物」的提示词。**必须要求只输出一行**：8B 模型很容易写小作文。
FORGE_PROMPT = (
    "你是像素游戏的内容设计师。只输出一行，用 | 分隔：\n"
    "名字(英文小写)|形状(blob/imp/spider)|配色(ember/moss/frost/void/gold)|"
    "血量(10-40 整数)|伤害(2-9 整数)|速度(10-40 整数)\n"
    "不要解释，不要标点以外的任何文字。"
)


def _set(uid, text):
    try:
        ui.text_set(uid, text)
    except Exception:  # noqa: BLE001
        # 面板不存在时（比如脚本没加载完）不要让旁白把 on_tick 掀掉
        pass


# ---------------------------------------------------------------------------
# 造物
# ---------------------------------------------------------------------------

def _forge(w, rec):
    """按配方造一只怪：生成图集 → 运行时注册 → 在主角附近 spawn。"""
    pid = w.player_id()
    if pid == 0:
        return "没有主角（还没出生 / 重生中）"
    px, py, _, _, _ = w.sprite_state(pid)
    name = "forged_%d" % int(rec["seed"])
    try:
        text = spritesmith.make(**rec)
        w.sprite_define(
            name, text,
            hp=float(rec["hp"]), damage=float(rec["damage"]),
            walk=float(rec["walk"]), gravity=520.0, team="enemy", ai="none",
        )
    except Exception as e:  # noqa: BLE001
        return "生成失败：%s" % e
    x = int(px) + randint(-50, 50)
    if w.spawn(name, float(x), max(8, int(py) - 20)) is None:
        return "注册成功但生成失败（到上限了？）"
    log(u"[工坊] %s：%s / %s，%d 血 %d 伤" % (name, rec["shape"], rec["palette"],
                                          rec["hp"], rec["damage"]))
    return "%s · %s · %s · %d 血 %d 伤 %d 速" % (
        name, rec["shape"], rec["palette"], rec["hp"], rec["damage"], rec["walk"])


def _parse_forge(text):
    """解析模型那一行。解析不出来就返回 None（调用方回落到模板）。"""
    line = ""
    for raw in (text or "").splitlines():
        if raw.strip():
            line = raw.strip()
            break
    parts = [p.strip() for p in line.split("|")]
    if len(parts) < 3:
        return None
    name = re.sub(r"[^a-z0-9_]", "", parts[0].lower()) or "forged"
    shape = parts[1].lower()
    pal = parts[2].lower()
    if shape not in spritesmith.SHAPES or pal not in spritesmith.PALETTES:
        return None
    nums = []
    for p in parts[3:6]:
        try:
            nums.append(int(re.findall(r"-?\d+", p)[0]))
        except Exception:  # noqa: BLE001
            nums.append(0)
    while len(nums) < 3:
        nums.append(0)
    hp = min(40, max(10, nums[0] or 24))
    dmg = min(9, max(2, nums[1] or 6))
    walk = min(40, max(10, nums[2] or 22))
    return {
        "seed": abs(hash(name)) % 100000,
        "shape": shape,
        "palette": pal,
        "size": (9, 9),
        "hp": hp,
        "damage": dmg,
        "walk": walk,
    }


def _on_forge(text, meta):
    w = _last_w[0]
    if w is None:
        return
    if not meta.get("ok"):
        _set("ai.status", "AI 失败，改用模板")
        _set("ai.result", _forge(w, spritesmith.recipe()))
        return
    rec = _parse_forge(text)
    if rec is None:
        _set("ai.status", "AI 的格式没看懂，改用模板")
        rec = spritesmith.recipe()
    else:
        _set("ai.status", "AI 设计完成，已造物")
    _set("ai.result", _forge(w, rec))


def _on_result(text, meta):
    if not meta.get("ok"):
        _set("ai.status", "失败：" + str(meta.get("error", "?"))[:40])
        return
    _set("ai.status", "已收到（%.1f 秒）" % float(meta.get("secs", 0.0)))
    _set("ai.result", (text or "").strip()[:110])
    log(u"AI 旁白：" + (text or "").strip()[:40])


ai.on_result(TAG, _on_result)
ai.on_result(FORGE_TAG, _on_forge)


def _brief(w):
    """把世界压成一行喂给 8B 模型：它上下文小，喂多了会开始编。"""
    rows = []
    for n in w.names():
        n = str(n)
        if n in ("air", "void"):
            continue
        c = w.count(n)
        if c:
            rows.append("%s %d 格" % (n, c))
        if len(rows) >= 8:
            break
    return "世界 %dx%d，第 %d tick。可见元素：%s。" % (
        w.width, w.height, w.tick, "、".join(rows) if rows else "空")


def _spawn_slimes(w, n):
    pid = w.player_id()
    if pid == 0:
        return 0
    px, py, _, _, _ = w.sprite_state(pid)
    placed = 0
    for _ in range(n):
        x = int(px) + randint(-70, 70)
        if 4 <= x < w.width - 4 and w.spawn("slime", x, max(8, int(py) - 20)):
            placed += 1
    return placed


@on_ui
def on_widget(w, uid, value):
    if uid == "ai.forge":
        _set("ai.status", "模板造物")
        _set("ai.result", _forge(w, spritesmith.recipe()))
        return
    if uid == "ai.ai_forge":
        if ai.busy(FORGE_TAG):
            _set("ai.status", "上一件还在造……")
            return
        ok = ai.ask(FORGE_PROMPT, tag=FORGE_TAG)
        if ok:
            _set("ai.status", "AI 正在设计……")
        else:
            _set("ai.status", "AI 离线，改用模板")
            _set("ai.result", _forge(w, spritesmith.recipe()))
        return
    if uid == "ai.spawn":
        n = _spawn_slimes(w, 5)
        _set("ai.status", "召唤了 %d 只（场上共 %d）" % (n, w.sprite_count("slime")))
        return
    if uid == "ai.clear":
        ids = w.sprite_ids("slime")
        for sid in ids:
            w.sprite_despawn(sid)
        _set("ai.status", "清掉了 %d 只" % len(ids))
        return
    if uid == "ai.autospawn":
        waves.set_auto(bool(value))
        _set("ai.status", "自动刷怪：%s（每 10 秒 2 只）" % ("开" if value else "关"))
        log("[工坊] 自动刷怪 %s" % ("开" if value else "关"))
        return
    if uid != "ai.narrate":
        return
    if ai.busy(TAG):
        _set("ai.status", "上一次还在跑……")
        return
    prompt = (
        "你在观察一个像素元胞沙盘。用一句中文描述它现在的样子，不超过 40 字。\n"
        + _brief(w)
    )
    ok = ai.ask(prompt, tag=TAG)
    _set("ai.status", "已发出请求" if ok else "AI 离线（先启动 Ollama）")


@on_tick
def pump(w, tick, dt):
    _last_w[0] = w
    # 每 10 tick 泵一次即可：Python 每帧只有 2.5ms 预算，别浪费在空轮询上
    if tick % 10 != 0:
        return
    ai.pump()
