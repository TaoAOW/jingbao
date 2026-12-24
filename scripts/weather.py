# -*- coding: utf-8 -*-
"""天气 —— 数据 + 当前状态
=========================

一个天气只有三个参数：**下什么、多久下一次、一次几滴**。
「真的往世界里写格子」由 `hooks/10_world.py` 的钩子做；
这里保持纯数据 + 纯函数，所以能离线自检。

F5 热重载会把模块状态清零 → 回到默认「雨」（和旧版写死的下雨行为一致）。
UI 面板重新声明时也按 `current()` 取默认下标，两边不会互相说谎。
"""

#: (名字, 显示名, (元素, 每几 tick 一次, 一次几滴))；None = 晴，什么都不下
WEATHERS = (
    ("clear", u"晴", None),
    ("rain", u"雨", ("water", 24, 3)),
    ("snow", u"雪", ("snow", 18, 2)),
    ("acid", u"酸雨", ("acid", 48, 1)),
)

DEFAULT = "rain"
_current = [DEFAULT]


def set_weather(name):
    if name not in _names():
        raise ValueError(u"没有这种天气：%r（可选 %s）" % (name, u"/".join(_names())))
    _current[0] = name


def current():
    return _current[0]


def _names():
    return [n for n, _label, _p in WEATHERS]


def labels():
    """UI 选择器用的显示名列表。"""
    return [label for _n, label, _p in WEATHERS]


def name_at(index):
    """UI 选择器回的是下标，这里换回名字。"""
    return WEATHERS[index][0]


def index_of(name):
    return _names().index(name)


def params(name=None):
    """当前天气的 (显示名, (元素, 间隔, 数量))。晴 → (显示名, None)。"""
    name = name or _current[0]
    for n, label, p in WEATHERS:
        if n == name:
            return label, p
    raise ValueError(u"没有这种天气：%r" % name)


def should_emit(tick, p):
    """纯函数：这个 tick 要不要撒。"""
    if p is None:
        return False, 0
    _mat, every, count = p
    return (tick % every == 0), count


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

    check(u"默认是雨（和旧行为一致）", current() == "rain")
    check(u"四种天气名字唯一", len(_names()) == len(set(_names())) == 4)

    _label, p = params("rain")
    check(u"雨：每 24 tick 下 3 滴水", p == ("water", 24, 3))
    check(u"雨：第 24 tick 会下", should_emit(24, p) == (True, 3))
    check(u"雨：第 23 tick 不下", should_emit(23, p) == (False, 3))

    _label, p = params("clear")
    check(u"晴：什么都不下", p is None and should_emit(999, p) == (False, 0))

    _label, p = params("snow")
    check(u"雪：下的是 snow 元素", p[0] == "snow")

    _label, p = params("acid")
    check(u"酸雨：下的是 acid 元素", p[0] == "acid")

    set_weather("snow")
    check(u"set_weather 生效", current() == "snow")
    set_weather("rain")

    try:
        set_weather("storm")
        check(u"不认识的天气会报错", False)
    except ValueError:
        check(u"不认识的天气会报错", True)

    print(u"\n通过 %d，失败 %d" % (ok, fails))
    return 0 if fails == 0 else 1


if __name__ == "__main__":
    raise SystemExit(_selftest())
