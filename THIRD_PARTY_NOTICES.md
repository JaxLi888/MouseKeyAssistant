# 第三方依赖与许可声明

本文件只列**直接依赖**及其中需要特别说明的项；完整依赖树（548 个包，含多版本）见 `Cargo.lock`。

## 直接依赖

| 包 | 版本 | 许可 | 用途 |
|---|---|---|---|
| slint | 1.19.1 | GPL-3.0-only 或 Slint Royalty-free 2.0 或 Slint Commercial | 主程序与播放器界面（软件渲染后端） |
| slint-build | 1.19.1 | 同上 | 编译 `.slint` 界面 |
| windows | 0.101.0 | MIT OR Apache-2.0 | Win32 API（热键、钩子、输入注入、定时器、PE 资源、DPI） |
| serde | 1.0.230 | MIT OR Apache-2.0 | 序列化框架 |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | `.mka` 与设置文件、播放器数据包载荷 |
| thiserror | 2.0.21 | MIT OR Apache-2.0 | 错误类型（另有一个 1.0.69 由依赖间接引入） |
| anyhow | 1.0.105 | MIT OR Apache-2.0 | 应用入口的错误上下文 |
| crossbeam-channel | 0.5.17 | MIT OR Apache-2.0 | 线程间带界/无界消息通道 |
| rfd | 0.18.0 | MIT | 原生文件对话框与确认对话框 |
| winit | 0.30.13 | Apache-2.0 OR MIT | Slint 的窗口后端（间接必需） |
| softbuffer | 0.4.8 | MIT OR Apache-2.0 | 软件渲染的呈现路径（间接必需） |
| tiny-skia | 0.11.4 / 0.12.0 | BSD-3-Clause | Slint 软件渲染的光栅化（间接必需） |

## Slint 许可说明（重要）

Slint 采用**三重许可**，分发前必须选定一种：

| 方式 | 适用 | 义务 |
|---|---|---|
| GPLv3 | 开源分发 | 必须公开源码、署名 |
| Slint Royalty-free | 闭源桌面应用 | 必须署名 “Powered by Slint”；每年设备额度等条款 |
| Slint Commercial | 商业闭源 | 按商业合同付费 |

本程序界面显示 `Powered by Slint · https://slint.dev`，以兼容免版税许可；`mka-player` 界面同样显示该署名，因为导出的播放器也是再分发物。

**本项目选择 GPLv3 路径**：仓库以 GPL-3.0-only 发布（见 `LICENSE`），与 Slint 的 GPLv3 许可一致，因此源码与再分发物都按 GPL-3.0 处理。若需闭源分发，须另行取得 Slint 商业许可，或改用 Slint Royalty-free 并遵守其署名与设备额度条款。

## 自研部分

`mka-format` / `mka-core` / `mka-win` / `mka-export` / `mka-app` / `mka-player` 为本项目源码，随仓库提供，不含第三方闭源组件。

## 数据与隐私

- 程序不联网：没有遥测、没有更新检查、没有云同步。
- 录制只写入用户自己选择的 `.mka`；设置写在 `%LOCALAPPDATA%\MouseKeyAssistant\settings.json`。
- 文件里只保存物理扫描码、坐标与相对时间，不含还原后的文本。
