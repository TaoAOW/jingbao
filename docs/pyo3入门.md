# PyO3 入门

> 写给第一次接触 PyO3 的人。假设你会写一点 Rust、会用 Python，但没做过 FFI。
>
> 本文每条结论都在本机实测过：**Rust 1.97.1 / CPython 3.14.6 / pyo3 0.27.2 / Windows 11**。
> 配套可运行代码：[examples/pyo3_lab.rs](../examples/pyo3_lab.rs)，跑一条命令就能看到全部招式：
>
> ```cmd
> cargo run --example pyo3_lab
> ```

---

## 0. 先看地图：PyO3 有两个方向

很多人说「PyO3 就是把 Rust 写成 Python 模块」，这只说对了一半。PyO3 是**双向**的：

| | 方向 A：Rust → Python | 方向 B：Python → Rust（嵌入） |
|---|---|---|
| 谁启动谁 | Python 启动，加载你的扩展模块 | 你的 exe 启动，再把 CPython 拉起来 |
| 产物 | `xxx.pyd`（Windows）/ `xxx.so`（Linux） | 一个普通 `.exe` |
| 入口写法 | `#[pymodule] fn xxx(...)` | `Python::attach(\|py\| { ... })` |
| 打包 | maturin 或手工改名 | 不需要 |
| 典型用途 | 给 Python 加性能（polars、pydantic-core 都是这么来的） | 给 Rust 程序加脚本层、插件、热重载 |
| 本项目 | 没用到 | **晶胞走的就是这条** |

一句话区分：

* **方向 A 是「Rust 给 Python 打工」** —— Python 是主人，Rust 是被 import 进来的加速器。
* **方向 B 是「Python 给 Rust 打工」** —— Rust 是主人，Python 是被请进来干灵活活儿的脚本层。

晶胞为什么选 B？热循环必须留在 Rust（60 Hz 跑 400×225 网格，0.15 ms 一步），
而元素定义希望**改完不用重新编译**（游戏里 F5 热重载 `.py`）。
于是边界划在：**数据与规则用 Python 写，每像素的热循环用 Rust 跑。**

---

## 1. 环境准备

三个前提：

1. **Rust 工具链**（`cargo` / `rustc`）。
2. **Python 解释器**。方向 B 还需要**开发文件**：`include/Python.h` 与 `libs/python314.lib`。
   python.org 官方安装包自带；Microsoft Store 版通常没有。
3. **告诉 PyO3 用哪个 Python**：设环境变量 `PYO3_PYTHON` 指向 `python.exe`。
   本项目写在 [.cargo/config.toml](../.cargo/config.toml)：

   ```toml
   [env]
   PYO3_PYTHON = "C:\\Users\\lenovo\\AppData\\Local\\Python\\pythoncore-3.14-64\\python.exe"
   ```

   这个 `PYO3_` 前缀是 **pyo3-build-config**（pyo3 的构建期助手 crate）的约定：
   编译时它据此找到 `Python.h` / `python314.lib`，把解释器版本、ABI、链接方式固化成 `cfg`，
   代码里的 `#[pyfunction]` 才知道该生成什么签名。

方向 A 还可选装 maturin（本项目当前**没装**，方向 B 也不需要它）：

```cmd
pip install maturin
```

---

## 2. 核心心智模型：三个概念吃掉 90% 的困惑

### 2.1 解释器是「借」来的：`Python::attach`

Python 的对象（list、dict、你定义的类实例）都住在 CPython 的解释器状态里。
操作它们之前，你必须**先拿出凭证**。PyO3 的凭证就是一个闭包参数：

```rust
Python::attach(|py| {
    // 只有在这个闭包内 py 存在；出了闭包，什么都碰不了
});
```

* `py` 的类型是 `Python<'py>`，可以理解成「当前线程持有解释器的证明」。
* 老教程里的 `Python::with_gil(...)` 是同一个东西的**旧名字**：0.26 起改名为 `attach` 并标记废弃。
  现在写 `with_gil` 编译器会警告；看到旧代码知道是一回事即可。
* `Python::initialize()` 负责初始化解释器。本项目开了 `auto-initialize` 特性，
  第一次 `attach` 会自动初始化，所以 `initialize()` 只是把它变成显式且幂等的一步
  （见 [src/script/mod.rs:60](../src/script/mod.rs#L60)）。

> 为什么这么设计？因为 CPython 传统上有个全局锁（GIL）。`attach` 既表达「我持有解释器」，
> 也表达「已获取/已附加到解释器」。在 free-threaded（无 GIL）的 Python 上概念依然成立，
> 只是语义变成「附加到解释器」。

### 2.2 两种句柄：`Bound<'py, T>` 与 `Py<T>`

新手最容易绕晕的地方。记住一句：**`Bound` 是借用，`Py` 是拥有。**

| | `Bound<'py, T>` | `Py<T>` |
|---|---|---|
| 生命周期 | 绑定在 `'py`，出了 `attach` 就失效 | `'static`，想存多久存多久 |
| 能存进 Rust 结构体吗 | 不能 | **能** |
| 引用计数 | 借用期间保证有效 | 持有一个强引用，Drop 时减计数 |
| 互相转换 | `bound.unbind()` → `Py<T>` | `p.bind(py)` → `&Bound<T>`；`p.clone_ref(py)` 复制一份 |

本项目的对照最直观：

* [src/script/mod.rs](../src/script/mod.rs#L170) 的 `Hooks { on_start: Vec<Py<PyAny>> }`
  —— 钩子函数要活到游戏结束，只能存 `Py`。
* [src/script/bindings.rs](../src/script/bindings.rs#L26) 的 `fn init_module(m: &Bound<'_, PyModule>)`
  —— 建模块是瞬时动作，借一下就够了。

### 2.3 类型转换表

PyO3 会自动转换这些类型，不用手写样板：

| Python | Rust（参数） | Rust（返回） |
|---|---|---|
| `int` | `i64` / `u32` / `usize` / `u16` … | 同左 |
| `float` | `f64` / `f32` | 同左 |
| `str` | `&str` / `String` | `String` / `&str` |
| `bool` | `bool` | `bool` |
| `None` | `Option<T>` = `None` | `()` 或 `Option<T>` |
| `list` | `Vec<T>` | `Vec<T>` |
| `dict` | `HashMap<K,V>`、`&Bound<'_, PyDict>` | 同左 |
| `tuple` | `(A, B)` | `(A, B)` |
| 任意对象 | `&Bound<'_, PyAny>` | `Bound<'_, PyAny>` |
| 你的 Rust 结构体 | `PyRef<T>` / `PyRefMut<T>` | `Bound<'_, T>` |

需要手工判断类型时用 `extract`：

```rust
if let Ok(i) = obj.extract::<i64>() { /* 是整数 */ }
else if let Ok(s) = obj.extract::<String>() { /* 是字符串 */ }
```

本项目 [bindings.rs](../src/script/bindings.rs#L272) 的 `resolve()` 就是干这个的：
元素参数既接受名字字符串，也接受 id 整数，两种都 `extract` 试一遍。

### 2.4 错误处理：Rust 的 `?` 就是 Python 的 `raise`

约定只有一条：**返回 `PyResult<T>`，`Err(PyErr)` 到 Python 侧就是一个异常。**

```rust
#[pyfunction]
fn divide(a: f64, b: f64) -> PyResult<f64> {
    if b == 0.0 {
        Err(PyValueError::new_err("除数不能为 0"))   // Python 侧: ValueError
    } else {
        Ok(a / b)                                   // 正常返回
    }
}
```

于是 Rust 的 `?` 和 Python 的 `raise` 是一条通道：`?` 一路把异常抛给调用者。
常见的异常构造器：`PyValueError::new_err` / `PyTypeError::new_err` / `PyRuntimeError::new_err` /
`PyIOError::new_err`，都在 `pyo3::exceptions` 里，名字和 Python 内置异常一一对应。

---

## 3. 方向 A：把 Rust 编译成 Python 模块

### 3.1 最小完整例子（本机实测通过）

新建一个 crate，`Cargo.toml` 的关键就两处：

```toml
[lib]
name = "demo"                  # 决定产物 demo.dll，也决定 Python 里 import 的名字
crate-type = ["cdylib"]        # 必须：产出动态库，而不是 Rust 的 rlib

[dependencies]
pyo3 = { version = "0.27.2", features = ["extension-module"] }
```

> 注意特性与方向 B 不同：方向 A 用 `extension-module`（不链接 libpython，符号留给宿主解释器提供），
> 方向 B 用 `auto-initialize`（自己启动解释器）。**别同时开**。

`src/lib.rs`：

```rust
use pyo3::prelude::*;

#[pyfunction]
fn add(a: i64, b: i64) -> i64 {
    a + b
}

#[pyfunction]
#[pyo3(signature = (who = "world"))]      // Rust 没有默认参数，得这样声明
fn greet(who: &str) -> String {
    format!("你好，{who}！这条字符串是 Rust 拼的。")
}

#[pyclass]
struct Counter {
    n: i64,
}

#[pymethods]
impl Counter {
    #[new]                                 // 对应 Python 的 __init__
    fn new() -> Self {
        Self { n: 0 }
    }

    fn bump(&mut self, by: i64) -> i64 {
        self.n += by;
        self.n
    }

    #[getter]                              // Python 侧写成 c.value，不是 c.value()
    fn value(&self) -> i64 {
        self.n
    }

    fn __repr__(&self) -> String {
        format!("<demo.Counter n={}>", self.n)
    }
}

/// 模块初始化函数。名字必须与 .pyd 文件名一致：demo.pyd -> PyInit_demo
#[pymodule]
fn demo(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__doc__", "PyO3 方向 A 最小例子")?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add_function(wrap_pyfunction!(add, m)?)?;
    m.add_function(wrap_pyfunction!(greet, m)?)?;
    m.add_class::<Counter>()?;
    Ok(())
}
```

`wrap_pyfunction!` 的第二个参数传的是「这个函数归属哪个模块」，PyO3 用它把函数的
`__module__` 等元信息填对（也可以直接传 `py`，两种写法都合法）。

### 3.2 maturin 到底做了什么

maturin 是官方推荐的打包工具，它自动做的事就是下面这两步。**不装 maturin 也能手工跑通**
（以下命令与输出为本机实测）：

```cmd
cargo build
copy target\debug\demo.dll demo.pyd
python -c "import demo; print(demo.add(2, 3))"
```

实测输出：

```text
__version__ = 0.1.0
add(2,3) = 5
greet() = 你好，world！这条字符串是 Rust 拼的。
greet(晶胞) = 你好，晶胞！这条字符串是 Rust 拼的。
bump(5) -> 5 | value = 5 | repr = <demo.Counter n=5>
```

可以看到：默认参数生效了，中文字符串从 Python 进、由 Rust 拼好、再回到 Python 也完全正确。

maturin 额外帮你处理的是：`.pyd`/`.so` 的命名规则（含 ABI 标签如 `demo.cpython-314-x86_64-linux-gnu.so`）、
交叉编译、wheel 打包、把模块装进虚拟环境（`maturin develop`）、发布到 PyPI。

### 3.3 方向 A 最经典的报错

```text
ImportError: dynamic module does not define module export function (PyInit_renamed)
```

原因：`.pyd` 文件名（`renamed`）与 `#[pymodule]` 的函数名（`demo`）不一致。
CPython 会去找 `PyInit_<文件名>` 这个符号。**改名，或者改函数名，二选一。**

其余常见坑：

* 忘了 `m.add_function(wrap_pyfunction!(f, m)?)?` —— 函数写了但 Python 里没有。
* `crate-type` 漏了 `cdylib` —— 产出 `.rlib`，根本没法 import。
* 特性误开 `auto-initialize` —— 扩展模块里嵌了第二份解释器，行为诡异。

---

## 4. 方向 B：在 Rust 里嵌入 Python（晶胞的路线）

这一节的每一条都对应本项目 `src/script/` 里的真实代码，可以对着看。

### 4.1 启动解释器之前必须做的事

顺序很重要：**先配环境，再碰 `attach`。**

```rust
fn prepare_python() {
    if std::env::var_os("PYTHONHOME").is_none() {
        if let Some(home) = option_env!("JINGBAO_PYTHON_HOME") {
            std::env::set_var("PYTHONHOME", home);
        }
    }
    Python::initialize();
}
```

`PYTHONHOME` 这一步**不能省**。实测把它去掉，程序直接被打死：

```text
Could not find platform independent libraries <prefix>
Fatal Python error: Failed to import encodings module
Python runtime state: core initialized
```

原因：CPython 要靠它去找 `Lib/encodings`；只把 `python314.dll` 放旁边是不够的。
本项目的做法是在 [build.rs](../build.rs#L39) 里用 `cargo:rustc-env=JINGBAO_PYTHON_HOME=...`
把解释器根目录**烧进二进制**，运行时用 `option_env!` 取出来——这样发布出去的 exe 不依赖外部配置。

### 4.2 跑 Python 代码的四种方式

| 你想干的事 | 用什么 | 本项目 |
|---|---|---|
| 算一个表达式 | `py.eval(c_str!("1 + 2"), None, None)` | — |
| 执行一段语句 | `py.run(code, Some(&globals), None)` | — |
| 执行一个 `.py` 文件 | `PyModule::from_code(py, code, file, name)` | [mod.rs:389](../src/script/mod.rs#L389) |
| import 一个已有模块 | `PyModule::import(py, "sys")` 或 `py.import("sys")` | [mod.rs:310](../src/script/mod.rs#L310) |

三个细节：

1. 这几个 API 收的是 **`&CStr` 而不是 `&str`**（0.27 的签名）。字面量用 `pyo3::ffi::c_str!` 宏最省事，
   运行期拼出来的字符串要 `CString::new(s)?.as_c_str()`。
2. **读返回值**：`py.eval(...)?.extract::<Vec<i64>>()?`；`py.run` 没有返回值，
   要从 `globals` 这个 `PyDict` 里把结果捞出来。
3. `PyModule::from_code` 会**顺便把模块注册进 `sys.modules`**（底层是 `PyImport_ExecCodeModuleEx`），
   所以脚本之间可以互相 `import`。本项目在 [mod.rs:398](../src/script/mod.rs#L398) 专门写了个
   `module_name()` 来决定每个脚本在 `sys.modules` 里叫什么名字——`engine.py` 必须叫 `engine`，
   否则元素脚本里 `from engine import powder` 会重新执行一遍，出现两份 SDK 对象。

### 4.3 把 Rust 的函数和类塞进 Python：`jingbao` 模块的来历

脚本里写的 `jingbao.define_element(...)`，就是这个模块。它没有用 `#[pymodule]` 宏，
而是手写一个装配函数，再手动注册进 `sys.modules`：

```rust
fn install_builtin_module(py: Python<'_>) -> PyResult<()> {
    let module = PyModule::new(py, "jingbao")?;   // 凭空造一个模块对象
    bindings::init_module(&module)?;              // 往里塞函数和类
    py.import("sys")?
        .getattr("modules")?
        .set_item("jingbao", &module)?;           // 注册，之后 import jingbao 就能拿到
    Ok(())
}
```

对应 [mod.rs:331](../src/script/mod.rs#L331)。`init_module` 里则是清一色的注册：

```rust
m.add_function(wrap_pyfunction!(define_element, m)?)?;
m.add_function(wrap_pyfunction!(define_reaction, m)?)?;
m.add_class::<PyWorld>()?;                        // Rust 结构体 → Python 类
```

几个新手会卡住的写法：

* **17 个参数的函数**：`#[pyo3(signature = (name, color = (255,0,255), state = "solid", ...))]`，
  Rust 侧老老实实写全参数。见 [bindings.rs:54](../src/script/bindings.rs#L54)。
  没有 `signature`，Python 侧就不能少传参数。
* **可选参数**：`tags: Option<Vec<String>>` 对应 Python 的「不传 / 传 None / 传列表」。
* **`#[pyclass(name = "World", module = "jingbao")]`**：把 Rust 的 `PyWorld` 改名成 Python 的 `World`。
  `#[getter]` 让方法变成属性（`world.width` 而不是 `world.width()`），
  `__repr__` 让 `print(world)` 好看。见 [bindings.rs:266](../src/script/bindings.rs#L266)。
* **访问全局加载状态**：`#[pyfunction]` 拿不到 `&mut self`，本项目的办法是
  [mod.rs:221](../src/script/mod.rs#L221) 的 `thread_local! + RefCell` + `with_load()`。
  好处是不需要 `unsafe`，也不会被别的线程看到。

### 4.4 反向调用：把 Python 函数存起来，之后由 Rust 调用

这是「双向」的另一半，也是脚本层真正有用的地方。

```rust
// 存：脚本注册时，函数以 Py<PyAny> 的形式留下
st.pyro.push(RawPyReaction { func, ... });

// 调用：Rust 在热循环里发现了条件，回头调 Python
r.func.call1(py, (pyworld.clone_ref(py), ax, ay, bx, by))?;
```

对应 [mod.rs:574](../src/script/mod.rs#L574)。三个要点：

1. 存的时候必须用 `Py<PyAny>`（拥有型，`'static`），`Bound` 存不下来。
2. 调用时要把 `Bound` 重新造出来：`clone_ref(py)` 或 `bind(py)`。
3. 调用**一定**要检查错误并打印（本项目 `e.print(py)`，等价于 Python 打印 traceback），
   否则脚本报错你会完全看不见。

### 4.5 把 Rust 数据递给 Python：每次回调造一个 `World`

```rust
pub fn make_world(py: Python<'_>, world: &SharedWorld) -> PyResult<Py<PyWorld>> {
    Py::new(py, PyWorld { inner: world.clone() })
}
```

Python 侧收到的 `World` 对象**不持有数据**，只拿一把锁去访问共享的 `EngineWorld`。
所以脚本改一格和 Rust 改一格走的是同一条路径，不会出现两份真相。
见 [bindings.rs:42](../src/script/bindings.rs#L42)。

---

## 5. 边界怎么划：可以直接抄的设计经验

跨语言调用是有成本的（每次都要过边界、做类型转换）。本项目踩出来的四条：

### 5.1 注册期传数据，运行期传句柄

`define_element` 有 17 个参数，全是数字和字符串——因为**只在启动时调用一次**，慢点无所谓。
而每帧都会走的 `World`，方法里只做「拿锁 → 读写一格」，尽量不转换。
**别把高频接口设计成「很多参数、每次新建对象」的样子。**

### 5.2 批量接口，而不是一格一格调

```rust
fn get_rect(&self, x0, y0, x1, y1) -> Vec<u16>      // 一次拿一整块
fn set_rect(&self, x0, y0, x1, y1, ids: Vec<u16>)   // 一次写一整块
```

同样是读 100 格，调 100 次 `get()` 要过 100 次语言边界；调一次 `get_rect()` 只过 1 次。
[bindings.rs:443](../src/script/bindings.rs#L443) 的注释写得很直白：「比一格一格调 get() 快得多」。
**这是 PyO3 最重要的性能经验。**

### 5.3 给 Python 回调上时间预算

```rust
pub struct Budget { deadline: Instant }
...
if !budget.ok() { out.skipped = reqs.len() - i; break; }
```

见 [mod.rs:520](../src/script/mod.rs#L520)。脚本是别人写的，一个 `while True` 就能让游戏卡死。
每帧给 Python 一个毫秒级预算，超了就跳过剩余回调，把帧时间还给渲染。

### 5.4 两阶段解析：名字先存，最后统一翻译

脚本可以正序、逆序任意引用别的元素，因为**加载期只存名字**，等全部加载完再统一解析成 id
（[mod.rs:415](../src/script/mod.rs#L415) 的 `finish`）。解析失败的只记 warning 不中断启动，
所以写错一个元素名不会让整个游戏起不来。

### 5.5 绝不在持有 Rust 锁的时候进 Python

[mod.rs:543](../src/script/mod.rs#L543) 的注释点明了顺序：**Rust 侧先完全退出对世界数据的借用（锁已释放），
才进入 Python 回调**。因为脚本回调里可能又去读写世界——如果锁还握着，就是死锁或别名冲突。

---

## 6. 坑清单（都是本机实测）

| # | 现象 | 原因与对策 |
|---|---|---|
| 1 | `Fatal Python error: Failed to import encodings module` | 没设 `PYTHONHOME`。见 4.1。 |
| 2 | 脚本里的 `print` **凭空消失** | 嵌入时 stdout 不是终端就是**块缓冲**，而 pyo3 默认不在退出时终结解释器，缓冲区没人 flush。对策：结尾 `sys.stdout.flush()`。 |
| 3 | Python 输出中文在管道/文件里乱码 | stdout 编码跟随控制台代码页（本机 GBK）。见下方「编码实测」。 |
| 4 | exe 双击没反应 / 退出码 1 且无输出 | Windows 只从 **exe 同级目录**找 `python314.dll`。本项目的 [build.rs](../build.rs) 会把它复制到 `target/<profile>/`，并（为了 `cargo run --example`）额外复制到 `target/<profile>/examples/`。 |
| 5 | Rust 代码 panic 了，进程却没死 | PyO3 把 panic 转成 `pyo3_runtime.PanicException`。注意它继承自 **`BaseException`** 而非 `Exception`，Python 里 `except Exception` 抓不住，得 `except BaseException`。stderr 上仍会打印一行 `thread 'main' panicked ...`，那是 panic hook 在打日志，不代表进程挂了。 |
| 6 | `ImportError: dynamic module does not define module export function (PyInit_xxx)` | 方向 A：`.pyd` 文件名与 `#[pymodule]` 函数名不一致。 |
| 7 | 照抄老教程的 `Python::with_gil` 有警告 | 0.26 起改名 `Python::attach`。 |
| 8 | `Bound<'py, T>` 存不进结构体 | 借用型句柄出了 `attach` 就失效，改用 `Py<T>`（`.unbind()`）。 |
| 9 | 明明 `python` 命令能跑，编译却找不到 `Python.h` | `PYO3_PYTHON` 指向了 Store 版或没有开发文件的解释器。 |

### 编码实测（第 3 条展开）

本项目 [mod.rs:52](../src/script/mod.rs#L52) 原本的想法是：启动前设 `PYTHONUTF8=1` 和
`PYTHONIOENCODING=utf-8` 来避免中文乱码。**实测发现进程内 `set_var` 对它俩没用。**

在 `Python::attach` 之前设好这两个变量，然后在 Python 里查：

```text
CPython 的 os.environ[PYTHONUTF8]       = '1'      ← 变量确实进了环境
CPython 的 os.environ[PYTHONIOENCODING] = 'utf-8'
sys.stdout.encoding = 'gbk'                        ← 但 stdio 配置没变
sys.flags.utf8_mode = 0
```

对照实验：

| 做法 | `sys.stdout.encoding` | 结论 |
|---|---|---|
| 进程内 `set_var`（本项目的写法） | `gbk` | 来不及，解释器初始化时就定好了 |
| 父进程/启动脚本里预设 `PYTHONIOENCODING=utf-8` | `utf-8` | 有效 |
| 纯 `python.exe` 加 `PYTHONUTF8=1` | `utf-8`，`utf8_mode=1` | 有效 |
| 嵌入 + `PYTHONUTF8=1` | `gbk`，`utf8_mode=0` | 走 PyO3 的 `Py_InitializeEx` 路径时无效 |
| Python 里 `sys.stdout.reconfigure(encoding="utf-8")` | `utf-8` | **嵌入场景最可靠** |

所以嵌入时的正确姿势是：

```python
import sys
if not sys.stdout.isatty():          # 真控制台里保持 GBK 才是对的（中文 Windows）
    sys.stdout.reconfigure(encoding="utf-8")
sys.stdout.flush()
```

顺带一提：本项目的游戏日志走的是 `jingbao.log()` → Bevy 日志（Rust 侧），
所以这条路不受影响；受影响的是脚本里直接 `print`。

---

## 7. 上手路线（照着做）

1. **先跑起来**：

   ```cmd
   cargo run --example pyo3_lab
   ```

   12 行输出，覆盖 `eval` / `run` / 内置模块 / 回调 / 异常 / panic / pyclass。

2. **改一改**：把 [examples/pyo3_lab.rs](../examples/pyo3_lab.rs) 里的 `add` 改成三个参数、
   给 `Counter` 加一个 `reset()`，重新跑。感受「Rust 改了要重编译，Python 改了不用」。

3. **体验本项目的价值**：新建 `scripts/elements/25_mud.txt`（一行 ASCII 就是一个元素）：

   ```text
   /mud/powder/5E4830/1500/12/1/0.85/0.3
   ```

   存盘 → 游戏里按 `F5` → 新元素可用。**这一路没有重新编译任何 Rust，
   连 Python 都没参与**（编码规范见 [ASCII元素规范.md](ASCII元素规范.md)；
   `jingbao.define_element` 的程序化路径仍然保留，见第 8 节速查表）。

4. **再学方向 A**：按第 3 节建一个 crate，手工产出 `.pyd` 并 `import`。
   跑通之后再用 `pip install maturin` + `maturin develop` 体验自动化。

---

## 8. 速查表

| Python 侧 | Rust 侧 |
|---|---|
| `import jingbao` | `PyModule::new` + `set_item("jingbao", ...)` 进 `sys.modules` |
| `jingbao.define_element(...)` | `#[pyfunction]` + `#[pyo3(signature = (...))]` |
| `world.set(x, y, "sand")` | `#[pymethods]` + `fn set(&self, ...)` |
| `world.width` | `#[getter] fn width(&self)` |
| `raise ValueError("...")` | `Err(PyValueError::new_err("..."))` |
| `try: ... except ValueError` | `match` 一个 `PyResult<T>` 的 `Err` |
| 脚本注册的回调 | `Vec<Py<PyAny>>` |
| Rust 回调脚本 | `func.call1(py, args)?` |
| 进 Python 世界 | `Python::attach(\|py\| { ... })` |
| 借一个对象 | `Bound<'py, T>` |
| 长期持有对象 | `Py<T>` |

### 本项目文件地图

| 文件 | 职责 | 读它的顺序 |
|---|---|---|
| [src/script/mod.rs](../src/script/mod.rs) | 解释器准备、脚本加载、回调调度 | ① `prepare_python` ② `bootstrap` ③ `run_requests` |
| [src/script/bindings.rs](../src/script/bindings.rs) | 暴露给 Python 的**全部**接口 | ① `init_module` ② `define_element` ③ `PyWorld` |
| [scripts/engine.py](../scripts/engine.py) | Python 侧 SDK，元素脚本用的 `powder()` 等 | 配合 `bindings.rs` 一起看 |
| [examples/pyo3_lab.rs](../examples/pyo3_lab.rs) | 本文所有招式的可运行版本 | 先跑，再读 |
| [build.rs](../build.rs) | 把解释器路径烧进二进制、部署运行时 DLL | 看 `cargo:rustc-env` 那几行 |

> 想知道「Python 侧到底有多大权限」？看 `bindings.rs` 一个文件就够了——
> 脚本能做的所有事情都在那里，没有别的入口。
