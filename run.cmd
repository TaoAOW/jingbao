@echo off
rem ---------------------------------------------------------------------------
rem  晶胞 / Jingbao —— 一键构建并运行
rem
rem  为什么是 .cmd 而不是 .ps1：Windows 默认执行策略会拦下 .ps1 脚本，
rem  双击 .cmd 没有任何限制。
rem
rem  正常情况下不需要设置任何环境变量：
rem    * PYTHONHOME 由 src/script/mod.rs 从 build.rs 烧进二进制的路径推导；
rem    * python314.dll 由 build.rs 复制到 target\debug\ 下 exe 旁边。
rem ---------------------------------------------------------------------------
chcp 65001 >nul
cd /d "%~dp0"

where cargo >nul 2>nul
if errorlevel 1 (
    echo [错误] 找不到 cargo，请先安装 Rust 工具链：https://rustup.rs
    pause
    exit /b 1
)

echo 正在构建（首次需要几分钟）...
cargo build %*
if errorlevel 1 (
    echo.
    echo [错误] 构建失败。若是 pyo3 找不到解释器，请检查 .cargo\config.toml
    echo        里的 PYO3_PYTHON 是否指向正确的 python.exe。
    pause
    exit /b 1
)

echo.
echo 启动中...（游戏窗口里的 F5 可以热重载 scripts\ 下的 Python 脚本）
cargo run
pause
