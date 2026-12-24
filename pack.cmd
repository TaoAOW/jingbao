@echo off
rem ---------------------------------------------------------------------------
rem  晶胞 / Jingbao —— 打包成免安装应用
rem
rem  双击本文件即可：默认做 release 构建，然后在 dist\ 下产出
rem      dist\Jingbao\            免安装应用目录（自带 Python 运行时）
rem      dist\Jingbao-win64.zip   可直接分发的压缩包
rem
rem  可选参数（在命令行里加）：
rem      -Profile debug   用已编译好的 debug 版打包，跳过 release 编译
rem      -NoBuild         完全不编译，直接用现有产物打包
rem      -NoZip           不生成 zip
rem      -FullStdlib      不裁剪标准库（体积大很多）
rem ---------------------------------------------------------------------------
chcp 65001 >nul
cd /d "%~dp0"

powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0pack.ps1" %*
set RC=%ERRORLEVEL%

echo.
if %RC% neq 0 (
    echo [失败] 打包未完成，退出码 %RC%
) else (
    echo [完成] 产物在 dist\ 下。分发时整个 Jingbao 文件夹要一起给。
)
pause
exit /b %RC%
