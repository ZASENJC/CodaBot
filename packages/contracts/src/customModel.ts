// 桌面自定义供应商模型在模型目录中的标识：`custom:<供应商 ID>:<上游模型 ID>`。
// 网关模型直接使用上游 ID，两套命名互不重叠：选中即决定路由与计费来源，同名模型不会互相顶替。
const customModelKeyPattern = /^custom:([^:\s]{1,64}):([^,\s]+)$/;
const legacyUuidSuffixPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export function customModelKey(providerId: string, modelId: string): string {
  return `custom:${providerId}:${modelId}`;
}

export function parseCustomModelKey(value: string): { providerId: string; modelId: string } | null {
  const matched = customModelKeyPattern.exec(value);
  return matched ? { providerId: matched[1]!, modelId: matched[2]! } : null;
}

function decodeGroup(value: string): string {
  try {
    return decodeURIComponent(value).trim();
  } catch {
    return value;
  }
}

/**
 * 拆开条目编号。网关把主分组之外的条目编成 `<模型>@<URL 编码的分组>`，`group` 是解码后的分组。
 * 旧版 `@<UUID>` 认不出分组，留空；后缀全是数字（如 `@20240620`）的是模型名的一部分；自定义供应商的模型 ID 原样保留。
 */
export function splitModelId(value: string): { modelId: string; group: string } {
  const custom = parseCustomModelKey(value);
  if (custom) return { modelId: custom.modelId, group: "" };
  const at = value.lastIndexOf("@");
  const suffix = value.slice(at + 1);
  if (at <= 0 || !suffix || /^\d+$/.test(suffix)) return { modelId: value, group: "" };
  return { modelId: value.slice(0, at), group: legacyUuidSuffixPattern.test(suffix) ? "" : decodeGroup(suffix) };
}

/** 旧版 `<模型 ID>@<UUID>` 计费分组条目，返回 `@` 前的模型 ID；不是这种写法返回 undefined。 */
export function parseLegacyUuidModelId(entryId: string): string | undefined {
  const { modelId, group } = splitModelId(entryId.trim());
  return !group && modelId !== entryId.trim() && !parseCustomModelKey(entryId.trim()) ? modelId : undefined;
}

// 目录里查不到名称时的写法：只显示模型 ID，带分组的写成「模型 · 分组」。
export function displayModelId(value: string): string {
  const { modelId, group } = splitModelId(value);
  return group ? `${modelId} · ${group}` : modelId;
}
