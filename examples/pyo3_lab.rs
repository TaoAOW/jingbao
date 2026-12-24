//! PyO3 入门实验 —— 一个程序跑完 PyO3 的基本招式。
//!
//! 运行：
//! ```cmd
//! cargo run --example pyo3_lab
//! ```
//!
//! 配套讲解：[docs/PyO3入门.md](../docs/PyO3入门.md)
//!
//! 这里演示的是 **「Rust 里嵌入 Python」**（本项目的路线）：
//! Rust 是主人，Python 是被请进来的客人。
//! 另一条路「把 Rust 编译成 Python 模块给人 import」见文档第 3 节。

use pyo3::exceptions::PyValueError;
use pyo3::ffi::c_str;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyModule};

// ===========================================================================
// 第一组：`#[pyfunction]` —— 把一个 Rust 函数变成 Python 函数
// ===========================================================================

/// 最朴素的一个：参数、返回值都是普通类型，PyO3 自动做类型转换。
#[pyfunction]
fn add(a: i64, b: i64) -> i64 {
    a + b
}

/// 带默认值：**必须**用 `signature` 显式声明，因为 Rust 没有默认参数。
/// `tags = None` 对应 Python 侧的可选参数。
#[pyfunction]
#[pyo3(signature = (name, hp = 100, tags = None))]
fn make_hero(name: &str, hp: u32, tags: Option<Vec<String>>) -> String {
    format!("{name}(hp={hp}, tags={:?})", tags.unwrap_or_default())
}

/// 会失败的函数：返回 `PyResult<T>`，`Err` 到 Python 侧就变成**异常**。
/// 这是 PyO3 最重要的约定：Rust 的 `?` 与 Python 的 `raise` 是同一个东西。
#[pyfunction]
fn divide(a: f64, b: f64) -> PyResult<f64> {
    if b == 0.0 {
        Err(PyValueError::new_err("除数不能为 0"))
    } else {
        Ok(a / b)
    }
}

/// 参数类型写成 `&Bound<'_, PyAny>` 就等于 Python 里的「任意对象」，
/// 在 Rust 里手工判断它到底是什么类型。
#[pyfunction]
fn describe(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(i) = obj.extract::<i64>() {
        Ok(format!("整数 {i}"))
    } else if let Ok(s) = obj.extract::<String>() {
        Ok(format!("字符串 {s:?}"))
    } else {
        Ok(format!("其它类型：{}", obj.get_type().name()?.to_str()?))
    }
}

/// Rust 侧 panic 不会打死进程：PyO3 会把它转成
/// `pyo3_runtime.PanicException`，而且它继承自 `BaseException`，
/// 所以 `except Exception` 抓不住，得用 `except BaseException`。
#[pyfunction]
fn boom() -> i64 {
    panic!("Rust 侧炸了");
}

// ===========================================================================
// 第二组：`#[pyclass]` —— 把一个 Rust 结构体变成 Python 类
// ===========================================================================

/// Python 侧看到的名字叫 `Counter`，定义它的模块叫 `lab`。
#[pyclass(name = "Counter", module = "lab")]
struct Counter {
    n: i64,
    label: String,
}

#[pymethods]
impl Counter {
    /// `#[new]` 对应 Python 的 `__init__`。
    #[new]
    #[pyo3(signature = (label = String::from("counter")))]
    fn new(label: String) -> Self {
        Self { n: 0, label }
    }

    /// `#[getter]`：Python 侧写成 `c.value`（属性），不是 `c.value()`。
    #[getter]
    fn value(&self) -> i64 {
        self.n
    }

    #[getter]
    fn label(&self) -> &str {
        &self.label
    }

    /// 收 `&mut self` 就够了，PyO3 会在运行期做借用检查
    /// （同一个对象同时被两处可变借用时，抛 Python 异常而不是 UB）。
    fn bump(&mut self, by: i64) -> i64 {
        self.n += by;
        self.n
    }

    fn __repr__(&self) -> String {
        format!("<Counter {} = {}>", self.label, self.n)
    }
}

// ===========================================================================
// 第三组：装配模块
// ===========================================================================

/// 把上面那些函数和类塞进一个 Python 模块对象。
///
/// 晶胞项目里对应 `src/script/bindings.rs` 的 `init_module`——
/// 它没有用 `#[pymodule]` 宏，而是手写的这个函数，然后再把模块
/// 手动塞进 `sys.modules`，效果完全一样。
fn init_lab(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__doc__", "PyO3 入门实验模块")?;
    m.add("VERSION", env!("CARGO_PKG_VERSION"))?;
    m.add_function(wrap_pyfunction!(add, m)?)?;
    m.add_function(wrap_pyfunction!(make_hero, m)?)?;
    m.add_function(wrap_pyfunction!(divide, m)?)?;
    m.add_function(wrap_pyfunction!(describe, m)?)?;
    m.add_function(wrap_pyfunction!(boom, m)?)?;
    m.add_class::<Counter>()?;
    Ok(())
}

/// 启动 CPython 之前必须先做的准备。
///
/// 晶胞项目里对应 `src/script/mod.rs` 的 `prepare_python`：
/// 解释器根目录由 `build.rs` 在编译期烧进二进制（`rustc-env`），
/// 这里再把它写进环境变量。`PYTHONHOME` 不设，CPython 会去 exe 同级
/// 目录找 `Lib/encodings`，找不到就直接打死进程：
///
/// ```text
/// Fatal Python error: Failed to import encodings module
/// ```
///
/// **注意（实测结论）**：`PYTHONUTF8` / `PYTHONIOENCODING` 这两个在这里
/// `set_var` 是**来不及**的 —— CPython 的 stdio 配置在解释器初始化时就定好了，
/// 虽然 `os.environ` 里能看到这两个变量，`sys.stdout.encoding` 依然是 `gbk`。
/// 它们只在「启动本进程之前就存在于环境里」时才有效。
/// 进程内想改，只能到 Python 里 `sys.stdout.reconfigure(...)`，见下面。
fn prepare_python() {
    if std::env::var_os("PYTHONHOME").is_none() {
        if let Some(home) = option_env!("JINGBAO_PYTHON_HOME") {
            std::env::set_var("PYTHONHOME", home);
        }
    }
    // 对「子进程」有效（Python 脚本里再开 python 子进程时能继承到）
    if std::env::var_os("PYTHONUTF8").is_none() {
        std::env::set_var("PYTHONUTF8", "1");
    }
    if std::env::var_os("PYTHONIOENCODING").is_none() {
        std::env::set_var("PYTHONIOENCODING", "utf-8");
    }
}

fn main() -> PyResult<()> {
    prepare_python();

    // `Python::attach` 是进入 Python 世界的**唯一入口**。
    // 它的参数 `py` 是一张「我现在持有解释器」的凭证，
    // 所有碰 Python 对象的操作都只能在它的生命周期内做。
    // （0.26 之前这个函数叫 `Python::with_gil`，老教程里看到的就是它。）
    Python::attach(|py| {
        println!("== 0. CPython 版本：{}", py.version());

        // ---- 1. 直接跑一段 Python 表达式 ----
        let squares: Vec<i64> = py
            .eval(c_str!("[i * i for i in range(6)]"), None, None)?
            .extract()?;
        println!("== 1. eval 的结果：{squares:?}");

        // ---- 2. 把 Rust 写的模块装进 sys.modules ----
        // 这一步之后，Python 代码里就能 `import lab` 了。
        let lab = PyModule::new(py, "lab")?;
        init_lab(&lab)?;
        py.import("sys")?
            .getattr("modules")?
            .set_item("lab", &lab)?;

        // ---- 3. 执行一段 Python 源码（等价于执行一个 .py 文件）----
        let source = c_str!(r#"
import sys

# 嵌入式 Python 的两个输出坑，在这一段里一次性说清：
#   1) stdout 的编码跟随**控制台代码页**（本机是 GBK）。被重定向到文件或管道时，
#      再按 GBK 吐字节就会乱码，所以「不是终端」时显式切成 UTF-8。
#   2) stdout 不是终端时是**块缓冲**的，而 pyo3 默认不会在退出时终结解释器，
#      缓冲区没人 flush —— 所有 print 会凭空消失。结尾必须 flush。
if not sys.stdout.isatty():
    sys.stdout.reconfigure(encoding="utf-8")

import lab

print("== 2. Python 侧 import lab 成功，VERSION =", lab.VERSION)
print("== 3. lab.add(2, 3) =", lab.add(2, 3))
print("== 4. 默认参数 lab.make_hero('阿豆') =", lab.make_hero("阿豆"))
print("== 5. 关键字参数 lab.make_hero('阿豆', hp=999) =", lab.make_hero("阿豆", hp=999))

c = lab.Counter("小计")          # 调用 Rust 的 #[new]
c.bump(5); c.bump(2)             # 调用 Rust 的方法
print("== 6. Rust 的类：", c, "-> c.value =", c.value)   # #[getter] 是属性

print("== 7. describe:", lab.describe(42), "/", lab.describe("hi"), "/", lab.describe([1, 2]))

# Rust 返回 Err 的，在 Python 侧就是普通异常，正常 try/except
try:
    lab.divide(1, 0)
except ValueError as e:
    print("== 8. 捕获到 Rust 抛的 ValueError:", e)

# Rust 侧 panic -> PanicException，它继承自 BaseException 而非 Exception
try:
    lab.boom()
except BaseException as e:
    print("== 9. Rust panic 变成了:", type(e).__name__, "-", e)

# 把 Python 函数交给 Rust，稍后由 Rust 反向调用
def python_side(x):
    return x * 100

callback = python_side

sys.stdout.flush()   # 见上面第 2 条：不 flush，这一整段输出都不会出现
"#);
        // 用一个 dict 当 globals，跑完就能从 Rust 侧把它里面的东西捞出来
        let globals = PyDict::new(py);
        py.run(source, Some(&globals), None)?;

        // ---- 4. Rust 反向调用 Python：回调 ----
        // 从 Python 的命名空间里取出函数，存成 `Py<PyAny>`。
        // `Py<T>` 是「拥有型」句柄，可以存进 Rust 结构体、跨调用长期持有
        // （晶胞就是把脚本里的 behavior/hook 存成 `Py<PyAny>` 的）。
        let callback: Py<PyAny> = globals.get_item("callback")?.unwrap().unbind();
        let out: i64 = callback.call1(py, (7,))?.extract(py)?;
        println!("== 10. Rust 回调 Python 函数 python_side(7) = {out}");

        // ---- 5. 在 Rust 里直接造一个 Python 对象 ----
        let counter = Bound::new(
            py,
            Counter {
                n: 41,
                label: "Rust 直接造的".into(),
            },
        )?;
        let after: i64 = counter.call_method1("bump", (1,))?.extract()?;
        println!("== 11. Rust 里的对象 {} bump(1) -> {after}", counter.repr()?);

        // 再把它当普通 Rust 值借用回来读（`PyRef` = 只读借用）
        let view: PyRef<Counter> = counter.extract()?;
        println!(
            "     Rust 侧读回字段：n = {}, label = {:?}",
            view.n, view.label
        );

        Ok(())
    })
}
