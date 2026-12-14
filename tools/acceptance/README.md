# 实机验收脚本（v0.4）

这些脚本是 v0.4 阶段实际跑出 TEST_REPORT 数据的脚本，保留下来用于复现。

前提：

- 已用 `pwsh -NoProfile -File ./tools/release.ps1` 生成 `dist/MouseKeyAssistant.exe`；
- 测试会**真实控制鼠标键盘**，只能在无人使用的机器上跑，且只在脚本自建的“MKA 测试窗口（专用）”里操作；
- 需要 `MKA_SKIP_TARGET_CHECK=1`（本机安全软件会拦截新构建物的注入后前台查询，脚本内部已设置）。

| 脚本 | 对应用收项 | 用法 |
|---|---|---|
| `probe.ps1` | 对照窗口：记录收到的鼠标/键盘事件到 CSV | 被下面脚本自动启动 |
| `mka-auto.ps1` | 公共函数：窗口定位/激活、按键、点击、移动、滚轮、截图 | 被 `dot-source` |
| `scenario-a04.ps1` | A04 全动作录制 + GUI 保存 | `pwsh -NoProfile -File ./tools/acceptance/scenario-a04.ps1` |
| `lab-play.ps1` | 播放实验（倍率/次数），输出 `RESULT|...` 一行 | `pwsh -File lab-play.ps1 -Tag 2x -SpeedP 2 -SpeedQ 1 -Count 1` |
| `scenario-a02.ps1` | A02 连点精疲 60 s×3×2 模式 | `pwsh -NoProfile -File ./tools/acceptance/scenario-a02.ps1 -Seconds 60 -Rounds 3` |
| `scenario-a08.ps1` | A08 急停 30 次 + 延迟统计 | `pwsh -NoProfile -File ./tools/acceptance/scenario-a08.ps1` |
| `scenario-a11.ps1` | A11 长稳（默认 60 分钟，每 5 分钟采样） | `pwsh -NoProfile -File ./tools/acceptance/scenario-a11.ps1 -Minutes 60` |
| `scenario-shots.ps1` | 生成 8 张界面截图到 `dist/截图` | `pwsh -NoProfile -File ./tools/acceptance/scenario-shots.ps1` |

说明：

- 脚本按**客户区比例**点击（不用屏幕绝对坐标），因此在 100%–200% 缩放下都能用；
- 脚本自身会先检查热键是否空闲，避免上一个实例占着 F6/F8/F9；
- 录制的自动化依赖 `MKA_RECORD_INJECTED=1`（否则钩子会忽略合成输入，这是生产环境的保护行为）。
