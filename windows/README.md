# Windows x64：启动、画质和打包

Windows 不运行 Linux AppImage。本目录提供原生引擎的构建方法、无控制台的 EXE 启动器和离线素材分档脚本。下述文件名描述打包布局，不代表上游已经发布 Windows Release。

## 玩家：只下载一档
选择 **2x、4x 或 8x**：需要 Windows 运行包、公共素材分卷、所选倍率的分卷。按发布清单验证 SHA-256，把这些**独立 ZIP 全部解压到同一个可写目录**（不是只解第一个分卷，也不要嵌套三个目录）。双击对应 EXE，不需要 Python、Rust、WSL 或代理。公共包只需下载一次，不需要另两档的图片。

例如选择 4x：
    WA2-4x.exe
    runtime/wa2-native.exe
    runtime/SDL2.dll, freetype.dll, ffmpeg.exe, ffprobe.exe, fonts/ ...
    data/script_cn/, voice/, movie/, bg_4x/, bg_cn_4x/, sprite_4x/ ...
    profile/                 # 首次运行后生成，可完整备份

同目录下各倍率共享进度；分开解压则是不同存档。不要同时运行多个版本。日志在启动器旁的 Last-4x.log 等文件中。4x/8x 指素材和剧情图像解码，不是把文字拉大四倍八倍。字体应按当前显示区域的物理像素绘制；原本已烘进图片中的小字不会凭空恢复细节。

## 维护者：构建源码
1. x64 Windows，安装 Stable Rust（项目要求 1.90+）和 MSVC C++ 构建工具，运行 `cargo build --locked --release`。
2. `windows/build-launchers.ps1 -OutDir C:\build\wa2-launchers` 编译三个 .NET Framework 4.x WinForms 启动器。不调用 PowerShell 启动游戏，也不改系统 PATH。
3. 在独立目录准备同架构 SDL2（推荐 2.24+）、FreeType、FFmpeg/ffprobe，以及这些构建需要的 DLL。游戏加载来自上游的 fonts/ 字体包。可选放入 dwebp 或下述原生解码桥；两者皆无时仍可用 FFmpeg。
4. 可选高效 WebP 解码：用有 WebP CMake 配置包的工具链（如 vcpkg 的 libwebp）运行 `cmake -S windows -B build-webp -A x64`（按需提供 toolchain file），`cmake --build build-webp --config Release`。将 wa2-webp-bridge.dll 和匹配的依赖放在引擎旁；只用 libwebp 的公开 C 接口。
5. 用 `windows/package-runtime.ps1 -Engine target/release/wa2-native.exe -Dependencies <已核对的依赖目录> -Notices <对应许可及来源说明目录> -OutDir <新目录>` 生成便携布局。单档发行只需保留目标倍率启动器（runtime 相同）。`WA2-4x.exe --check` 不打开游戏，不写存档，检查所需的目录和主要运行组件。
6. [公共包、分档 ZIP 与校验清单](packs/README.md)。构建不自动建 Release 或上传任何文件；公开分发前需核实引擎、素材、字体及所选第三方运行库的授权与分发要求（尤其 FFmpeg 的具体构建）。源码 PR 不需要提交游戏素材、现有存档或外部 DLL。
