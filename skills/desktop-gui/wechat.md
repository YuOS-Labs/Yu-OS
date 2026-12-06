---
name: wechat
description: "微信 (WeChat / Weixin) 桌面端操作指南：搜索联系人、打开聊天窗口、发送消息。"
triggers:
  - 微信
  - WeChat
  - Weixin
  - 微信发消息
  - 发微信
---

# 微信 (WeChat) 桌面端操作

- 微信客户端（Qt/XWayland）**无无障碍树**，不要浪费轮次调用 `snapshot`，直接用 `observe` 截图。
- 推荐流程：
  1. `yu_open_app` 打开/聚焦微信。
  2. `yu_desktop_vision` `observe`（`region: {x:0, y:0, width:640, height:640}`）查看左侧会话列表。
  3. 若目标联系人已在左侧列表可见，直接 `click` 其头像/名称行（无需传 `observation_id`）。
  4. 若不可见：`press` `ctrl+f` → `type` 输入联系人名 → `observe` 确认第一条搜索结果就是目标联系人后，直接 `click` 该条目或 `press` `Return`（**绝不要多余按 `Down`，否则会切到下一个联系人**）。
  5. `observe` 确认顶部聊天标题确实是目标联系人后，点击下方输入框（或若光标已在输入框直接继续）→ `type` 输入消息 → `press` `Return` 发送（若未发出再试 `ctrl+Return`）。
