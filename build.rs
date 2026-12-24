//! 构建脚本：把「内嵌 CPython」的运行期依赖安排妥当。
//!
//! 做两件事：
//!   1. 由 `PYO3_PYTHON`（定义在 `.cargo/config.toml`）推导出解释器根目录，
//!      并以编译期环境变量的形式烧进二进制——运行时用它设置 `PYTHONHOME`。
//!      这一步是必须的：只把 `python314.dll` 放旁边而不告诉 CPython 根目录，
//!      它会去 exe 同级目录找 `Lib/`，找不到 `encodings` 就直接初始化失败。
//!   2. 把 `python3xx.dll` / `vcruntime*.dll` 复制到可执行文件旁边，
//!      这样直接双击 exe 也能启动，不依赖 PATH。

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=PYO3_PYTHON");

    let python_exe = match std::env::var("PYO3_PYTHON") {
        Ok(v) if !v.trim().is_empty() => v,
        _ => {
            println!(
                "cargo:warning=未设置 PYO3_PYTHON；跳过 CPython 运行时部署，\
                 将退回依赖系统 PATH 与已存在的 PYTHONHOME。"
            );
            return;
        }
    };

    let exe_path = PathBuf::from(python_exe.trim());
    let Some(home) = exe_path.parent().map(Path::to_path_buf) else {
        println!("cargo:warning=PYO3_PYTHON 没有父目录，忽略。");
        return;
    };
    if !home.is_dir() {
        println!("cargo:warning=解释器目录不存在：{}", home.display());
        return;
    }

    // 编译期环境变量 → 运行时可读（见 src/script/mod.rs 的 prepare_python）
    println!("cargo:rustc-env=JINGBAO_PYTHON_HOME={}", home.display());
    println!("cargo:rustc-env=JINGBAO_PYTHON_EXE={}", exe_path.display());

    // 部署运行时 DLL 到 target/<profile>/ 下
    let Ok(out_dir) = std::env::var("OUT_DIR") else {
        return;
    };
    // OUT_DIR = <target>/<profile>/build/<pkg>-<hash>/out  →  上溯 3 层
    let Some(profile_dir) = PathBuf::from(out_dir).ancestors().nth(3).map(Path::to_path_buf) else {
        return;
    };

    let Ok(entries) = std::fs::read_dir(&home) else {
        return;
    };
    let mut copied = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        let wanted = lower.ends_with(".dll")
            && (lower.starts_with("python3") || lower.starts_with("vcruntime"));
        if !wanted {
            continue;
        }
        if copy_if_changed(&path, &profile_dir.join(name)) {
            copied += 1;
        }
    }
    println!(
        "cargo:warning=已把 {copied} 个 CPython 运行时 DLL 部署到 {}",
        profile_dir.display()
    );
}

/// 只在目标缺失或内容长度不同时复制，避免每次构建都触碰文件（影响增量编译）。
fn copy_if_changed(src: &Path, dst: &Path) -> bool {
    let same = match (std::fs::metadata(src), std::fs::metadata(dst)) {
        (Ok(a), Ok(b)) => a.len() == b.len(),
        _ => false,
    };
    if same {
        return false;
    }
    if let Some(parent) = dst.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::copy(src, dst).is_ok()
}
