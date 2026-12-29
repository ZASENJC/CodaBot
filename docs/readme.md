# Coda Bot 文档目录

[项目介绍与下载](../README.md) · [使用教程](https://qcn7xdsqgc4z.feishu.cn/docx/RXFqdgR2Xo0dXZxGfd0cZCGgnwf) · [参与贡献](../CONTRIBUTING.md)

## 从任务开始

| 想做什么 | 入口 |
| --- | --- |
| 在本机运行或构建 | [开发指南](./development.md#本地开发) · [常用命令](./development.md#常用命令) · [原生 iOS](../apps/ios/readme.md) |
| 修改现有功能 | 先按[文档地图](./docMap.md)选读[总纲](../AGENTS.md)和领域细则，再查[功能地图](./featureMap.md) |
| 确定代码归属 | [工程目录与平台共享](./platformLayoutDesign.md)说明目录与共享范围，[产品系列](./productFamily.md#5-代码归属)列出各产品的实现 |
| 从页面追踪到执行设备 | [项目全景](./projectMap.md) · [浏览器接力](./cloudRuntime.md) · [跨端交接](./crossDeviceHandoff.md) |
| 修改跨端接口或开发插件 | [开发白皮书](./developerWhitepaper.md) · [共享契约](../packages/contracts/readme.md) · [插件入口](../plugins/readme.md) |
| 核对实现进度与待验项 | [产品状态表](./productFamily.md#7-后续工作路线) · [各领域设计](./docMap.md#业务入口与立项) · [工作连续性与用量](./productReliabilityPlan.md) |
| 查安装包和更新文件 | [构建与更新](./development.md#发布与更新链路) · [本地更新服务](../scripts/updateServer/readme.md) · [交付规则](./rules/release.md) |

## 按目录浏览

- [应用](../apps/readme.md)含桌面、原生 iOS、官网及预留平台。[产品模块](../modules/readme.md)含 Work、Harness、Science、News 的桌面前端。
- [Rust 核心](../crates/readme.md)承载客户端业务。[共享包](../packages/readme.md)提供契约、通用界面与基础库。[插件](../plugins/readme.md)包含扩展实现和脚手架。
- [独立服务](../services/readme.md)按交付单元组织。[仓库工具](../scripts/readme.md)、[自部署模板](../deploy/readme.md)与[品牌资源](../brand/readme.md)各有独立入口。

移动或删除文档时，同步更新全仓 Markdown 相对链接。
