# 应用主目录（`apps`）

本目录存放桌面、独立 Web、原生移动应用和官网。独立部署的后端与自建协作空间见[服务目录](../services/readme.md)。客户端架构见[开发白皮书](../docs/developerWhitepaper.md)。

## 目录索引与边界

| 目录 | 定位 | 运行时与职责 | 说明文档 |
| --- | --- | --- | --- |
| `desktop/` | 客户端核心 | Tauri 2 单 Rust 桌面外壳和桌面与设备互联的 Vue 3 界面 | [desktop/readme.md](./desktop/readme.md) |
| `ios/` | 原生 iOS / iPadOS | Swift / UIKit、Rust 本机 Bot、四个接力模块、独立签名和本地导出 | [ios/readme.md](./ios/readme.md) |
| `web/` | 独立 Web 客户端 | 浏览器媒体画布、同源登录与图片、音乐和视频生成服务 | [web/readme.md](./web/readme.md) |
| `site/` | 官网与下载分发 | Cloudflare Worker（静态页、语言分流、只读 R2 更新包下载） | [site/readme.md](./site/readme.md) |

独立客户端预留目录见 [Android](./android/readme.md)。维护范围见[设备支持](../docs/rules/products.md#设备支持)。

## 硬性边界摘要

- 应用与服务的源码边界见[应用与服务](../docs/rules/products.md#应用与服务)。跨端类型放在[共享契约](../packages/contracts/readme.md)。
- 桌面业务运行在 [Rust 宿主](../crates/readme.md)。官网随页面交付的 Worker 使用[统一配置](../services/readme.md#边缘-cloudflare-worker-统一约定)。
- **修改规范**：变更任一应用前先阅读对应子目录 `readme.md` 与 [`docs/docMap.md`](../docs/docMap.md)，修改完成后实时同步更新对应文档。
