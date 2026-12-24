# -*- coding: utf-8 -*-
"""
晶胞 / Jingbao —— Python 侧脚本 SDK
====================================

`scripts/` 下的所有 `.py` 文件都会在启动时被内核**自动加载**：

* 按**相对路径字典序**排序执行，所以文件名前缀（`10_`、`20_`…）就是加载顺序；
* `engine.py` 永远第一个执行（它就是本文件，Python 侧的 SDK）；
* `config.py` 第二个执行（它决定世界尺寸与模拟频率）。

这个模块把 Rust 内核暴露的内置模块 ``jingbao`` 包装成一套顺手的东西。
脚本**只应该**通过这里定义的接口和内核打交道。

三分钟上手
----------

**1）加一个元素** —— 新建 `scripts/elements/25_mud.txt`::

    /mud/powder/5E4830/1500/12/1/0.85/0.3

元素是**一行 ASCII**（不是代码），字段顺序与编码规范见
`docs/ASCII元素规范.md`，由内核用 Rust 直接解码。
存盘 → 游戏里按 `F5` → 数字键里就多了一个 `mud`。改动会**保留场景**：
内核按元素名把旧网格重新映射到新元素表，所以不会因为 id 变化而错位。

（下面的 `Element` 类仍然可用 —— 当元素需要**程序化生成**时，代码入口
和 txt 入口最终都落到同一张元素表。）

**2）加一条反应** —— 新建 `scripts/reactions/20_mud.py`::

    from engine import reaction
    reaction("fire", "mud", into_a="fire", into_b="air", chance=0.05)

**3）加一段每帧逻辑** —— 新建 `scripts/hooks/30_rain.py`::

    from engine import on_tick, randint

    @on_tick
    def rain(w, tick, dt):
        if tick % 30 == 0:
            w.set(randint(0, w.width - 1), 0, "water")

完整参数表与架构说明见 `docs/架构原理与用法.md`。
"""

import random
import sys

import jingbao

# ---------------------------------------------------------------------------
# 把标准输出/错误重配成 UTF-8
# ---------------------------------------------------------------------------
#
# **这一步不能省，也不能靠环境变量。**
#
# 直觉上只要在 Rust 侧 `Python::initialize()` 之前 `set_var("PYTHONUTF8","1")`
# 就够了，实测**不行**：进程内改的环境变量，CPython 在初始化 stdio 时读不到
# （同一个坑我们在 `PYTHONDONTWRITEBYTECODE` 上踩过一次，最后是靠
#  `sys.dont_write_bytecode = True` 绕过的）。
#
# 于是在中文 Windows 上 `sys.stdout.encoding` 会是 `gbk`，
# 脚本里任何一句 `print("中文")` 都会抛 UnicodeEncodeError。
# 内核自己的 `log()` 走的是 Rust 的日志，不受影响 —— 所以这个坑只有在
# 用户自己写 `print` 调试的时候才会炸，更难联想到原因。
#
# `reconfigure` 是 3.7+ 的标准做法；包在 try 里是因为某些被重定向的流
# （比如已经关掉的管道）不支持它，那种情况下保持原样即可。
for _stream in (sys.stdout, sys.stderr):
    try:
        _stream.reconfigure(encoding="utf-8", errors="replace")
    except (AttributeError, ValueError, OSError):
        pass
del _stream

__all__ = [
    "Element",
    "element",
    "powder",
    "liquid",
    "gas",
    "solid",
    "reaction",
    "py_reaction",
    "behavior",
    "sprite",
    "sprite_behavior",
    "on_start",
    "on_tick",
    "on_paint",
    "on_key",
    "on_ui",
    "reload_scripts",
    "ui",
    "sound",
    "play",
    "stop",
    "stop_all_sounds",
    "PLAY",
    "clear_world",
    "rebuild_terrain",
    "set_paused",
    "set_brush",
    "select_material",
    "set_ui_open",
    "config",
    "log",
    "rand",
    "randint",
    "chance",
    "pick",
    "World",
]

#: Python 侧看到的世界对象类型（Rust 里的 `PyWorld`）。
World = jingbao.World


# ---------------------------------------------------------------------------
# 颜色工具
# ---------------------------------------------------------------------------

def _rgb(color):
    """把颜色统一成 ``(r, g, b)`` 三元组。

    接受三种写法：

    * ``(196, 176, 120)`` —— 三元组或四元组（多余的分量会被忽略）
    * ``"#c4b078"``       —— 十六进制字符串
    * ``0xC4B078``        —— 整数
    """
    if isinstance(color, str):
        s = color.strip()
        # **去前缀要用切片，不能用 lstrip。**
        # `lstrip("0x")` 剥的是「字符集合」而不是「前缀」：
        # "#00ff00" → 先去掉 '#' → "00ff00" → lstrip 把开头的 '0' 全吃掉
        # → "ff00" → 长度 4 → 报错。于是「纯绿」这个最自然的写法直接不能用，
        # 而 "#ff0000"（不以 0 开头）却没事 —— 这种「有些值能过有些不能」的
        # 输入校验 bug 最难发现。
        if s.startswith("#"):
            s = s[1:]
        elif s[:2].lower() == "0x":
            s = s[2:]
        if len(s) != 6:
            raise ValueError("颜色字符串应为 #RRGGBB 形式，收到 %r" % (color,))
        v = int(s, 16)
        return ((v >> 16) & 0xFF, (v >> 8) & 0xFF, v & 0xFF)
    if isinstance(color, int):
        return ((color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF)
    seq = tuple(color)
    if len(seq) == 4:
        seq = seq[:3]
    if len(seq) != 3:
        raise ValueError("颜色应为 3 或 4 个分量，收到 %r" % (color,))
    return tuple(int(max(0, min(255, c))) for c in seq)


# ---------------------------------------------------------------------------
# 元素
# ---------------------------------------------------------------------------

class Element(object):
    """一个已注册的元素。

    构造它就等于向内核注册。返回的 ``id`` 是运行期索引，
    只有在你需要拿它和 ``w.get_id()`` 做比较时才用得上；
    平时直接用元素名（字符串）就行，可读性更好。
    """

    def __init__(self,
                 name,
                 color=(255, 0, 255),
                 state="solid",
                 density=1000.0,
                 color_variance=0,
                 fall_speed=1,
                 move_chance=1.0,
                 slide=0.6,
                 dispersion=0,
                 lifetime=0,
                 lifetime_into="",
                 flammability=0.0,
                 acid_resist=0.0,
                 hardness=0.5,
                 conductive=False,
                 glow=0.0,
                 tags=None):
        self.name = name
        self.color = _rgb(color)
        self.state = state
        self.density = float(density)
        self.tags = list(tags or ())
        # 其余参数只做记录，方便脚本自己 introspection
        self.props = dict(
            color_variance=color_variance,
            fall_speed=fall_speed,
            move_chance=move_chance,
            slide=slide,
            dispersion=dispersion,
            lifetime=lifetime,
            lifetime_into=lifetime_into,
            flammability=flammability,
            acid_resist=acid_resist,
            hardness=hardness,
            conductive=conductive,
            glow=glow,
        )
        self.id = jingbao.define_element(
            name=name,
            color=self.color,
            state=state,
            density=float(density),
            color_variance=int(color_variance),
            fall_speed=int(fall_speed),
            move_chance=float(move_chance),
            slide=float(slide),
            dispersion=int(dispersion),
            lifetime=int(lifetime),
            lifetime_into=str(lifetime_into),
            flammability=float(flammability),
            acid_resist=float(acid_resist),
            hardness=float(hardness),
            conductive=bool(conductive),
            glow=float(glow),
            tags=list(tags or ()),
        )

    def __repr__(self):
        return "<Element %s id=%d %s rgb=%s>" % (
            self.name, self.id, self.state, self.color)


def element(name, **kw):
    """最通用的注册方式。物态由 ``state=`` 指定。"""
    return Element(name, **kw)


def powder(name, **kw):
    """粉末：下落、成堆、有休止角 ``slide``。"""
    kw["state"] = "powder"
    return Element(name, **kw)


def liquid(name, **kw):
    """液体：下落 + 按 ``dispersion`` 横向铺平 + 按密度分层。"""
    kw["state"] = "liquid"
    return Element(name, **kw)


def gas(name, **kw):
    """气体：上升、横向漂散；常配合 ``lifetime`` / ``lifetime_into`` 用。"""
    kw["state"] = "gas"
    return Element(name, **kw)


def solid(name, **kw):
    """固体：永远不动，只能被反应或笔刷改变。"""
    kw["state"] = "solid"
    return Element(name, **kw)


# ---------------------------------------------------------------------------
# 反应
# ---------------------------------------------------------------------------

def reaction(a, b, into_a=None, into_b=None, chance=1.0, name=None):
    """声明一条**纯数据**反应，全部在 Rust 里执行，零 Python 开销。

    ``a`` 与 ``b`` 是元素名。当两个元素**相邻**（上下左右四邻域）时：

    * ``a`` 那一格变成 ``into_a``（``None`` 表示不变）；
    * ``b`` 那一格变成 ``into_b``（``None`` 表示不变）。

    两者不能同时为 ``None``。

    ``chance`` 是每次判定发生的概率。高频、规则简单的化学都应该写成这种，
    例如「火 + 木头 → 火 + 火（即点燃）」。

    注意：反应对是**无序**的，``reaction("fire", "water", ...)`` 与
    ``reaction("water", "fire", ...)`` 等价，但 ``into_a`` / ``into_b``
    始终对应你写的那个顺序 —— 内核会自动判断扫描到的是哪一侧。
    """
    jingbao.define_reaction(
        a=str(a), b=str(b),
        into_a=None if into_a is None else str(into_a),
        into_b=None if into_b is None else str(into_b),
        chance=float(chance), name=name,
    )


def py_reaction(a, b, chance=1.0, name=None):
    """装饰器：声明一条**需要代码裁决**的反应。

    内核只负责发现「``a`` 和 ``b`` 挨着」，然后按需调用你的函数::

        @py_reaction("acid", "virus", chance=0.4)
        def acid_eats_virus(w, ax, ay, bx, by):
            w.set(bx, by, "air")          # 直接把病毒抹掉

    参数 ``(ax, ay)`` 一定是 ``a`` 那一格，``(bx, by)`` 一定是 ``b`` 那一格，
    不管内核是从哪一边扫描过去的。

    这类回调是**有限量**的：内核每个 tick 最多攒
    ``max_requests_per_step`` 个请求，再按 ``python_budget_ms`` 的时间预算截断。
    所以适合「稀有但复杂」的反应，不适合每秒几万次的化学。
    """
    def decorator(func):
        jingbao.define_py_reaction(
            a=str(a), b=str(b), func=func,
            chance=float(chance), name=name,
        )
        return func
    return decorator


def behavior(material, interval=1):
    """装饰器：给某个元素挂一段 Python 行为。

    ::

        @behavior("virus", interval=8)
        def virus_grows(w, x, y):
            if chance(0.12):
                w.set(x + randint(-1, 1), y + randint(-1, 1), "virus")

    **性能警告**：挂了行为的元素，它所在的 chunk 会一直保持活跃（否则元素
    自己不动、区块几帧后就休眠了，回调再也不会触发）。所以只给「数量不多的
    特殊元素」挂行为；满地都是的元素请用声明式参数表达。

    ``interval`` 是说每多少个 tick 才回调一次该元素的一格。
    """
    def decorator(func):
        jingbao.define_behavior(str(material), func, int(interval))
        return func
    return decorator


def sprite(name, atlas=None, fps=None, gravity=520.0, walk=0.0, jump=0.0,
           size=None, ai="none", hp=0.0, damage=0.0, team="neutral", step=0.5):
    """声明一种精灵（图集是 ``scripts/sprites/<atlas>.txt`` 里的 ASCII 字符画）。

    ::

        slime = sprite("slime", atlas="slime", gravity=520, walk=26, jump=55,
                       hp=24, damage=8, team="enemy")

    **图集由内核在加载期重新解析**（不是这里读的），所以改图集 txt 再按 F5
    一定会生效。这里只声明物理参数、战斗参数与内置行为。

    ``size`` 是碰撞盒（格），不写就用图集帧尺寸；
    ``ai`` 支持 ``"none"``（行为全交给脚本）/ ``"wander"``（内置随机走+跳）；
    ``team`` 是 ``"player"`` / ``"enemy"`` / ``"neutral"`` —— 同阵营不互相伤害，
    第一个 ``player`` 会自动成为被镜头跟随、能开枪的那个；
    ``step`` 是**能直接迈过去的台阶高度 = 自身身高 × 这个比例**（0..1，0 = 一格
    都不迈）。默认 0.5：11 格高的主角迈 5 格，7 格高的史莱姆迈 3 格 ——
    不同体型自动有不同的腿长，不需要写死格数。
    """
    jingbao.define_sprite(
        str(name), str(atlas or name),
        float(fps or 0.0), float(gravity), float(walk), float(jump),
        float(size[0]) if size else 0.0,
        float(size[1]) if size else 0.0,
        str(ai), float(hp), float(damage), str(team),
        float(step),
    )
    return name


def sprite_behavior(name, interval=1):
    """装饰器：给某种精灵挂一段行为。

    ::

        @sprite_behavior("slime", interval=4)
        def slime_think(w, sid):
            x, y, vx, vy, grounded = w.sprite_state(sid)

    每 ``interval`` 个 tick，对该类型的**每个实例**各调一次（参数是实例 id）。
    和元素行为共用同一个时间预算闸门：超预算就跳过本帧剩下的调用。
    """
    def decorator(func):
        jingbao.define_sprite_behavior(str(name), func, int(interval))
        return func
    return decorator


# ---------------------------------------------------------------------------
# 全局钩子
# ---------------------------------------------------------------------------
#
# 每个钩子都被包了一层，作用只有一个：**把当前世界对象记到 `_world` 里**。
#
# 为什么值得这么做：钩子本来就白拿一个 `world`，但用户还得把它一路传下去才能
# 调 `play("bling")` 或 `ui.set(...)`。记一份「当前世界」之后，这些工具函数就能
# 零参数调用，脚本读起来干净得多。代价是钩子外的代码不能调它们
# （那时候 `_world` 还是 None），我们会给一句清楚的报错而不是 AttributeError。

_world = [None]


def _wrap(func):
    import functools

    @functools.wraps(func)
    def wrapper(world, *args):
        _world[0] = world
        try:
            return func(world, *args)
        finally:
            _world[0] = None

    return wrapper


def _w():
    """取当前世界对象。只有在钩子内部才拿得到。"""
    w = _world[0]
    if w is None:
        raise RuntimeError(
            "这个函数只能在钩子（on_start / on_tick / on_paint / on_key / on_ui）"
            "内部调用 —— 它需要当前的世界对象，而钩子外面没有")
    return w


def on_start(func):
    """启动后调用一次：``func(world)``。适合搭初始地形、放音效、加载图集。"""
    jingbao.register_hook("start", _wrap(func))
    return func


def on_tick(func):
    """每个模拟 tick 调用一次：``func(world, tick, dt)``。

    与格数无关，是「天气 / 生成器 / 全局规则 / 怪物 AI」这类逻辑的正确位置。
    """
    jingbao.register_hook("tick", _wrap(func))
    return func


def on_paint(func):
    """笔刷每次落笔时调用：``func(world, x, y, radius, material_id)``。"""
    jingbao.register_hook("paint", _wrap(func))
    return func


def on_key(func):
    """按键时调用：``func(world, key_name)``，`key_name` 形如 ``"KeyG"``、``"Space"``。"""
    jingbao.register_hook("key", _wrap(func))
    return func


def on_ui(func):
    """脚本 UI 的控件被点击时调用：``func(world, uid, value)``。

    ``uid`` 是控件声明时给的标识（`ui.button("清空世界", "clear")` 里的 ``"clear"``），
    ``value`` 是点击后的新值。
    """
    jingbao.register_hook("ui", _wrap(func))
    return func


def reload_scripts():
    """**请求热重载脚本**（等价于按 ``F5``）。

    排个队就返回，真正的重载在本帧稍晚发生。所以：调用之后的代码**仍然会执行**，
    但脚本的模块级状态马上就会被全部重置。

    需要跨重载传递的信息**不要放在模块变量里** —— 用一个进程级的地方接力，
    比如 ``os.environ``。这不是偷懒，是唯一可靠的做法：
    重载就是把所有模块从头再执行一遍，模块变量按定义就是会被清掉的。
    """
    _w().request_reload()

# ---------------------------------------------------------------------------
# 音频：声音也用 ASCII 记谱
# ---------------------------------------------------------------------------

def sound(name, path=None, directory=None, force=False):
    """加载并注册一个音效，返回描述对象（含时长）。

    声音**不是**磁盘上的 wav，而是 ``scripts/sounds/<name>.txt`` 里的文本记谱，
    由 `chiptune.py` 现场合成成 WAV 字节交给内核。格式见 `docs/ASCII音频规范.md`。

    **必须在模块顶层调用**（和元素、图集、UI 面板一样属于「资产声明」）：

        # scripts/hooks/20_sound.py 的模块顶层
        sound("bgm")
        sound("bling")

    放在 `on_start` 里会报错 —— 运行时已经没有收资产的口子了。
    运行期只管 `play()` / `stop()`。
    """
    import chiptune
    return chiptune.load(name, path=path, directory=directory, force=force)


def play(name, volume=1.0, speed=1.0, loop=False):
    """播放音效（可叠加），返回**播放编号**；名字没注册返回 ``None``。

    * ``volume`` 1.0 = 原始音量
    * ``speed``  1.0 = 原速；>1 音调更高更短，<1 更低沉
    * ``loop``   True = 循环（背景音乐）

    编号可以交给 `stop()` 停掉：

        voice = play("bgm", volume=0.3, loop=True)
        ...
        stop(voice)

    **声音总开关**（`soundmix.muted()`）关着时直接拒绝播放 —— 这是全游戏
    唯一的播放闸门，UI 面板的「声音总开关」和这里共用一份状态。
    """
    try:
        import soundmix
        if soundmix.muted():
            return None
    except Exception:      # noqa: BLE001
        pass
    return _w().play(name, float(volume), float(speed), bool(loop))


def stop(voice):
    """停掉 `play()` 返回的那次播放。已播完的编号传进来也无害。"""
    if voice is None:
        return False
    return _w().stop(int(voice))


def stop_all_sounds():
    """请求停掉**全部**声音（含循环的背景音乐）。下一帧生效。

    给「声音总开关」和背景音乐切换用：热重载后循环音乐的播放编号已经丢了，
    只有这条内核命令能保证把还在响的循环也掐掉。
    """
    _w().stop_all_sounds()


PLAY = play  # 别名：`play` 这个名字在脚本里容易被局部变量盖掉


# ---------------------------------------------------------------------------
# 脚本 UI：面板由脚本声明，由内核渲染
# ---------------------------------------------------------------------------

class _UiFactory(object):
    """控件工厂。所有方法都只是构造数据，**不碰内核**。

    真正的注册发生在 `ui.panel(...)` 里 —— 它把整张控件表一次性交给内核。
    这样设计是因为 UI 的结构很少变，一次交完比分十几次调用简单也快。
    """

    @staticmethod
    def _mk(kind, uid, text="", value=0.0, min=0.0, max=1.0, step=1.0,
            notches=12, options=None):
        if not uid:
            raise ValueError("每个控件都必须有 uid（第二个参数）—— 脚本靠它认领点击事件")
        return jingbao.UiWidget(kind=kind, uid=str(uid), text=str(text),
                                value=float(value), min=float(min), max=float(max),
                                step=float(step), notches=int(notches),
                                options=[str(o) for o in (options or [])])

    def label(self, text, uid=None):
        """一行小标题/说明文字。"""
        return self._mk("label", uid or ("label:" + str(text)), text)

    def separator(self, uid=None):
        """一条分隔线。"""
        return self._mk("separator", uid or ("sep:%d" % id(object())))

    def button(self, text, action):
        """按钮。点击后 `on_ui` 收到 ``(action, 1.0)``。"""
        return self._mk("button", action, text)

    def toggle(self, text, action, value=False):
        """开关。点击后在 0 / 1 之间切换。"""
        return self._mk("toggle", action, text, value=1.0 if value else 0.0,
                        min=0.0, max=1.0, step=1.0)

    def stepper(self, text, action, value=0, min=0, max=10, step=1):
        """``[−] 文字：值 [+]``。点两边的按钮增减。整数参数用它最省事。"""
        return self._mk("stepper", action, text, value=value, min=min, max=max, step=step)

    def slider(self, text, action, value=0, min=0, max=100, step=1, notches=12):
        """分段滑条：整条切成 ``notches`` 格，点第 k 格就设成对应比例。

        没用鼠标坐标算百分比，是因为那样要同时对齐「窗口逻辑像素 / UI 全局变换 /
        节点物理尺寸」三套坐标系，最容易出错。分段条没有这个问题，而且参数本来
        就该离散取值。
        """
        return self._mk("slider", action, text, value=value, min=min, max=max,
                        step=step, notches=notches)

    def choice(self, text, action, options, index=0):
        """在若干选项里轮换（点击切到下一个）。"""
        opts = [str(o) for o in options]
        if not opts:
            raise ValueError("choice 至少要给一个选项")
        return self._mk("choice", action, text, value=index, min=0.0,
                        max=float(len(opts) - 1), step=1.0, options=opts)

    def panel(self, id, widgets, title="", x=12.0, y=12.0, width=250.0, always=False,
              shown=True):
        """声明一个面板。

        :param id: 面板标识（热重载时同 id 会覆盖旧面板）
        :param widgets: `ui.label(...)` / `ui.button(...)` 这些的列表
        :param x, y: 面板左上角在窗口里的位置（屏幕像素）
        :param width: 面板宽度
        :param always: **常显**。默认 False（按 Esc 才出来）；
            法术栏、逻辑门栏这种「读数」应该设 True —— 要求玩家先按 Esc
            才看得见「我现在拿的是什么法术」，等于没有 UI。
        :param shown: 常显面板**初始**要不要亮。法术书页用 `always=True, shown=False`
            声明 —— 这样热重载之后它还是收着的，不会突然占住屏幕。
        """
        jingbao.define_panel(id=str(id), title=str(title), x=float(x), y=float(y),
                             width=float(width), widgets=list(widgets),
                             always=bool(always), shown=bool(shown))

    # ---- 运行时读写 ----

    def set(self, uid, value):
        """改某个控件的值（脚本刷新界面用）。"""
        return _w().ui_set(uid, float(value))

    def get(self, uid, default=None):
        """读某个控件的值。控件不存在时返回 ``default``。"""
        v = _w().ui_get(uid)
        return default if v is None else v

    def text(self, uid):
        """读控件当前显示的文字（含 ``[✓]`` / ``：值`` 这类装饰）。"""
        return _w().ui_text(uid)

    def text_set(self, uid, text):
        """改控件的**显示文字**（状态读数用）。

        和 `ui.set` 改「值」是两件事：`ui.label` 显示的是文字，
        所以想拿 label 当实时状态行就得用它::

            ui.text_set("h.hp", "血量：%d / %d" % (hp, max_hp))
        """
        return _w().ui_set_text(uid, str(text))

    def click(self, uid):
        """以代码方式「点」一下控件，走和鼠标完全相同的路径。"""
        return _w().ui_click(uid)

    def panel_show(self, pid, shown):
        """让某个**常显**面板亮起 / 收起（声明时 `always=True` 的那些）。

        法术书页就靠它：按 Z/V 时亮几秒，然后自己收起来。
        """
        return _w().ui_panel_show(str(pid), bool(shown))

    def panels(self):
        """已声明的面板 id。"""
        return _w().ui_panels()

    def widgets(self, panel):
        """某个面板里所有控件的 uid。"""
        return _w().ui_widgets(panel)


ui = _UiFactory()


# ---------------------------------------------------------------------------
# 配置 / 日志 / 随机
# ---------------------------------------------------------------------------

def config(**kwargs):
    """设置引擎参数。**必须在 `config.py` 里调用**（它是第二个被执行的脚本）。

    可用项：

    ========================= ==========================================
    ``title``                 窗口标题
    ``grid_w`` / ``grid_h``   网格尺寸（格）
    ``grid``                  ``(w, h)`` 的简写
    ``cell_px``               每格占几个屏幕像素（决定窗口大小）
    ``sim_hz``                模拟频率
    ``seed``                  随机种子（决定沙盘演化的可复现性）
    ``steps_per_tick``        每个 tick 连推几步（倍速）
    ``reaction_interval``     每隔几个 tick 扫一次反应
    ``max_requests_per_step`` 每 tick 最多攒多少个 Python 回调请求
    ``python_budget_ms``      每帧留给 Python 的总时间预算（毫秒）
    ``brush_radius``          初始笔刷半径
    ========================= ==========================================
    """
    jingbao.set_config(kwargs)


def log(message, level="info"):
    """写进内核日志（`info` / `warn` / `error` / `debug`）。比 `print` 更好检索。"""
    jingbao.log(str(message), str(level))


# 所有脚本共用一个可复现的随机源。种子固定，所以同一个 seed 下
# 沙盘演化、天气、病毒扩散全都可复现，便于调试。
_rng = random.Random(0x5EED_1234)


def rand():
    """``[0.0, 1.0)`` 的随机浮点。"""
    return _rng.random()


def randint(a, b):
    """``[a, b]`` 内的随机整数（闭区间）。"""
    return _rng.randint(int(a), int(b))


def chance(p):
    """以概率 ``p`` 返回 True。"""
    return _rng.random() < float(p)


def pick(seq):
    """从序列里随机取一个。"""
    return _rng.choice(seq)


# ---------------------------------------------------------------------------
# 脚本 → 内核 的命令
# ---------------------------------------------------------------------------
#
# 这几个函数**不会立刻生效**（`clear_world` 例外）：它们只是往内核的请求队列里
# 排一条意图，内核在下一帧统一执行。
#
# 为什么要绕这一圈：暂停状态、笔刷半径、当前选中元素都住在内核的控制层里
# （Bevy 资源），脚本直接去改会带来一堆非法状态和时序问题 —— 比如在模拟推到
# 一半时把笔刷半径换掉。排队之后，命令只在固定时机按固定顺序生效，
# 内核也还能顺手做范围检查（半径夹到 1..=128、元素名不存在就报错）。

def clear_world():
    """清空整个网格，返回清掉的格数。**立刻生效。**"""
    return _w().clear_all()


def rebuild_terrain():
    """请求清空并重跑 `on_start`（等价于按 N）。下一帧生效。"""
    _w().request_rebuild()


def set_paused(paused):
    """请求暂停 / 继续模拟（等价于按空格）。下一帧生效。"""
    _w().request_pause(bool(paused))


def set_brush(radius):
    """请求改笔刷半径（会被夹到 1..=128）。下一帧生效。"""
    _w().request_brush(float(radius))


def select_material(name):
    """请求把当前元素切到 ``name``（等价于用 Tab / 滚轮找到它）。下一帧生效。"""
    _w().request_material(str(name))


def set_ui_open(open_):
    """请求开关脚本 UI 面板（等价于按 Esc）。下一帧生效。

    面板打开时**沙盘输入是停用的**（笔刷不响应），所以脚本可以用它
    在过场 / 菜单 / 展示期间把操作锁住。

    参数名是 ``open_`` 而不是 ``open`` —— ``open`` 是 Python 内置函数，
    参数遮蔽它不会报错，但会让同一个函数体里再想用 ``open()`` 时踩坑。
    """
    _w().request_ui_open(bool(open_))

