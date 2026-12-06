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

- 微信客户端无无障碍树，不要调用 `snapshot`。
- 调用 `observe` 时**不要传 `region`**，直接截取整个微信窗口（单张全窗图就能同时看到左侧联系人列表、顶部聊天对象名和底部输入框，且直接可 `click`）。
- 推荐流程（5–6 步完成）：
  1. `yu_open_app` 打开/聚焦微信。
  2. `yu_desktop_vision` `observe`（不传 `region`）查看整个窗口。
  3. 若目标联系人已在左侧列表可见，直接 `click` 其名称行打开聊天；否则 `press` `ctrl+f` → `type` 输入联系人名 → `observe`（不传 `region`）确认首项就是目标联系人后直接 `press` `Return`（**绝不要多余按 `Down`**）。
  4. 做**一次**全窗 `observe`（不传 `region`）确认顶部聊天标题是目标联系人（若光标未在底部输入框，直接 `click` 底部空白输入区域）。
  5. `type` 输入消息内容 → `press` `Return` 发送（若未发出再试 `ctrl+Return`），完成后直接回复用户。
