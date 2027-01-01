# QuickAgent Flutter App (`mobile-flutter`)

QuickAgent 移动端（Android / iOS / Web 预览），复刻 `desktop-iced` 的 **Pure-Paper** 纸张视觉风格并直接复用桌面端真实 2.5D 图标与头像。

## 本地环境
- Flutter SDK 已安装于：`E:\flutter`
- 国内镜像环境变量：
  - `PUB_HOSTED_URL=https://pub.flutter-io.cn`
  - `FLUTTER_STORAGE_BASE_URL=https://storage.flutter-io.cn`

## 快速预览（无需 Android Studio）
```powershell
.\mobile-flutter\run-preview.ps1 -Device chrome
```
或仅启动本地热重载服务后用任意浏览器打开 `http://127.0.0.1:8765`：
```powershell
.\mobile-flutter\run-preview.ps1 -Device web-server -Port 8765
```

## 当前已实现（一期首版）
- **01 登录与多服切换**：内置 `192.168.99.122:41201`（OpenVPN 内网直连免代理）与 `144.202.117.184` 预设，支持记住服务器地址与密码，也支持一键进入离线演示模式先看全部界面。
- **02 / 03 AI 工作（云端 + 远程控电脑）**：Pure-Paper 纸面排版、新月星光背景、顶部云端/远程电脑切换、`已编辑文件 + Diff` 列表、远程命令审批卡片、复刻桌面端输入框。
- **04 / 05 远程看代码**：单栏 Unified Diff 审阅 + 按需远程工作区文件树与只读源码（点选代码行一键引用给电脑端 AI 修改）。
- **06 Hub（聊天与云盘合一）**：接入真实 Hub v2 API（登录、增量同步、发消息、群/私密云盘列表、HTTP `Range` 断点续传下载与暂停）。
- **07 内置 Markdown 阅读器**：支持目录抽屉、字体缩放与一键交给 AI 总结；PDF / Word / Excel / PPT 下载后调用手机外部应用打开。
- **08 我的**：三套纸张主题实时切换（纯白纸 / 暖棉纸 / 深松墨）、在线桌面节点、二期复古游戏机占位入口。
