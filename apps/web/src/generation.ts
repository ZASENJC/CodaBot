import { resolveModelChoice } from "@coda/contracts/modelCatalog";
import type { Card } from "./board";
import type { Model } from "./types";

// 生成表单与「在本地 Coda 中打开」共用，带到桌面的内容与网页提交的一致。

// 没选过模型时用目录里的第一个。
export function modelOf({ kind, params }: Card, models: Model[]) {
  const choices = models.filter(item => item.kind === kind);
  return params.modelId ? resolveModelChoice(params.modelId, choices) : choices[0];
}

// 有些音乐模型只支持自定义模式，不看用户上次选的是哪种。
export function usesCustom({ kind, params }: Card, model?: Model) {
  return kind === "music" && (!!params.custom || !!model?.music?.customOnly || model?.music?.simpleMode === false);
}

// 连接的文本排在自己填写的内容前面。
export function withTexts(own: string | undefined, sources: Card[]) {
  return [...sources.filter(item => item.kind === "text").map(item => item.params.prompt), own].filter(Boolean).join("\n");
}
