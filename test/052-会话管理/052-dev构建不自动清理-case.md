# 052 dev 构建不自动清理验收用例：debug 实例不做破坏性回收（pi-flash-0caq）

> 2026-12-01；用户报障「昨晚 pin 的会话，今天重新打开都没有 pin」复盘落地。
> 根源链：dev/release 两个实例**共用** pi 的 sessions 目录（`~/.pi/agent/sessions`），
> 052 自动清理（两 home 均开启，15/20 天）的保护名单只有**本 home** 的 pin 清单 →
> dev 实例清一轮就把 release 置顶的老会话扔进回收站，反之亦然——两 home 合计
> 10 条被 pin 会话文件实锤消失，成死 pin（渲染层静默跳过 →「pin 没了」）。
>
> 定案（用户拍板）：不改存储形态（跨 home 共享台账方案因复杂度否决——该问题
> 仅存在于开发机，普通用户单 home 单实例无此问题），改为 **dev 构建默认不做
> 052 自动清理**：debug 实例不做破坏性回收，release 侧行为完全不变。

## 机制

- 新 dev-flag `session_auto_clean`（`pi-link::dev_flags::KNOWN`），默认值
  **随构建档位**：release = 开（用户机器照旧按设置清理）；debug = 关。
  `PI_FLASH_SESSION_AUTO_CLEAN=1/0`（env）或 dev-flags.json 键双向翻转。
- 消费点：`Chat::spawn_session_auto_clean` 入口一行 gate——旗标关直接 return，
  不扫不删。
- 顺带收益：HEAD 实验代码（dev 实例）不再自动删真实会话数据——052 是全应用
  唯一的自动删除器，关掉它 = 实验室默认只读不删。

## 断言（真机）

1. **debug 默认关**：`cargo run -p app`（dev home，auto_clean_days > 0）→ 启动
   stderr `[startup] dev-flags:` 行含 `session_auto_clean=off`；超过清理窗口的
   老会话文件**存活**。
2. **dev 强开仍可测**：`PI_FLASH_SESSION_AUTO_CLEAN=1` 启动 debug 实例 →
   清理照跑（日志/状态栏 toast 可见），052 本身的测试路径不受影响。
3. **release 默认开**：正式包（release home，auto_clean_days=15）→ 过期会话
   照常清理，行为与升级前一致；用户机器无 dev-flags.json，无感。
4. **release 可强关**（逃生口）：`PI_FLASH_SESSION_AUTO_CLEAN=0` 启动正式包 →
   不清理。
5. **pi-link 单测**：`cargo test -p pi-link dev_flags`——`from_file("session_auto_clean")`
   默认值 = `!cfg!(debug_assertions)`（test profile 下即 false）。

## 已知边界（接受，不修）

- dev home 里 pin 的会话仍可能被 **release** 实例清理（release 只护自己的
  清单）——沙箱侧、回收站可捞；日常置顶应落在 release 实例。
- 升级窗口/多实例同 home 并发的同款容忍度不变（与 workspace.json 一致）。
