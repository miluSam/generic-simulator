export type ActorStatusAttribute = {
  key: string;
  name: string;
  type: "number" | "text" | "enum" | "boolean";
  value: string | number | boolean | null;
  min?: number | null;
  max?: number | null;
  values?: string[];
  source: "CURRENT" | "LEGACY" | "UNRECORDED";
};

export type ActorStatusItem = {
  key: string;
  name: string;
  quantity?: number | null;
  description?: string | null;
  status: string;
  attributes: ActorStatusAttribute[];
};

export type ActorStatusDisplay = {
  worldbookId: number;
  branchId: number;
  worldbookVersionId: number | null;
  name: string;
  role: string;
  attributes: ActorStatusAttribute[];
  inventorySource: "CURRENT" | "LEGACY" | "UNAVAILABLE";
  items: ActorStatusItem[];
  warnings: string[];
};

export type ActorStatusScope = { worldbookId: number; branchId: number | null };

function record(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null;
}

function finiteNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

function positiveId(value: unknown): value is number {
  return finiteNumber(value) && Number.isSafeInteger(value) && value > 0;
}

function text(value: unknown): string | null {
  return typeof value === "string" && value.trim() ? value.trim() : null;
}

function attributes(value: unknown, warnings: string[]): ActorStatusAttribute[] {
  if (!Array.isArray(value)) return [];
  const result: ActorStatusAttribute[] = [];
  const keys = new Set<string>();
  for (const raw of value) {
    const item = record(raw);
    const key = text(item?.key), name = text(item?.name);
    if (!item || !key || !name || keys.has(key)
      || !["number", "text", "enum", "boolean"].includes(String(item.type))) continue;
    keys.add(key);
    const type = item.type as ActorStatusAttribute["type"];
    const source = ["CURRENT", "LEGACY", "UNRECORDED"].includes(String(item.source))
      ? item.source as ActorStatusAttribute["source"]
      : "UNRECORDED";
    let current: ActorStatusAttribute["value"] = null;
    if (source !== "UNRECORDED") {
      if (type === "number" && finiteNumber(item.value)) current = item.value;
      else if (type === "boolean" && typeof item.value === "boolean") current = item.value;
      else if ((type === "text" || type === "enum") && typeof item.value === "string") current = text(item.value);
    }
    if (current === null && item.value != null) warnings.push(`${name}暂时没有可展示的记录。`);
    let min = finiteNumber(item.min) ? item.min : null;
    let max = finiteNumber(item.max) ? item.max : null;
    if (min !== null && max !== null && min > max) {
      warnings.push(`${name}的范围定义需要检查。`);
      min = null;
      max = null;
    }
    const values = Array.isArray(item.values) ? item.values.filter((value): value is string => typeof value === "string") : [];
    if (type === "enum" && typeof current === "string" && values.length > 0 && !values.includes(current)) {
      warnings.push(`${name}当前记录不在这个世界的已定义选项中。`);
    }
    result.push({ key, name, type, value: current,
      min: type === "number" ? min : null, max: type === "number" ? max : null,
      values: type === "enum" ? values : [], source: current === null ? "UNRECORDED" : source });
  }
  return result;
}

/** Consume only the backend's safe display projection. Raw profiles, payloads and
 * template resources are never a fallback, including when the current bag is empty. */
export function actorStatusDisplay(status: unknown, scope?: ActorStatusScope): ActorStatusDisplay | null {
  const display = record(record(status)?.display);
  if (!display || !positiveId(display.worldbookId) || !positiveId(display.branchId)
    || !(display.worldbookVersionId === null || positiveId(display.worldbookVersionId))) return null;
  if (scope && (display.worldbookId !== scope.worldbookId
    || (scope.branchId !== null && display.branchId !== scope.branchId))) return null;
  const warnings = Array.isArray(display.warnings)
    ? display.warnings.filter((warning): warning is string => typeof warning === "string" && Boolean(warning.trim()))
    : [];
  const actorAttributes = attributes(display.attributes, warnings);
  const inventorySource = ["CURRENT", "LEGACY", "UNAVAILABLE"].includes(String(display.inventorySource))
    ? display.inventorySource as ActorStatusDisplay["inventorySource"]
    : "UNAVAILABLE";
  const items: ActorStatusItem[] = [];
  const keys = new Set<string>();
  if (inventorySource !== "UNAVAILABLE" && Array.isArray(display.items)) {
    for (const raw of display.items) {
      const item = record(raw);
      const key = text(item?.key), name = text(item?.name);
      if (!item || !key || !name || keys.has(key)) continue;
      keys.add(key);
      items.push({ key, name,
        quantity: finiteNumber(item.quantity) && item.quantity >= 0 ? item.quantity : null,
        description: text(item.description), status: text(item.status) ?? "",
        // ITEM definitions are shared across different kinds of objects. Show
        // only this item's recorded characteristics; an absent optional field
        // does not make every tool a partially documented oxygen bottle.
        attributes: attributes(item.attributes, warnings)
          .filter((attribute) => attribute.source !== "UNRECORDED" && attribute.value !== null) });
    }
  }
  return { worldbookId: display.worldbookId, branchId: display.branchId,
    worldbookVersionId: display.worldbookVersionId,
    name: text(display.name) ?? "主控角色", role: text(display.role) ?? "",
    attributes: actorAttributes, inventorySource, items, warnings: [...new Set(warnings)] };
}

export function formatActorAttribute(attribute: ActorStatusAttribute): string {
  if (attribute.value === null) return "未记录";
  if (typeof attribute.value === "boolean") return attribute.value ? "是" : "否";
  return typeof attribute.value === "number" ? formatActorNumber(attribute.value) : attribute.value;
}

export function formatActorNumber(value: number): string {
  return Number.isInteger(value) ? value.toLocaleString("zh-CN") : String(value);
}

export function actorAttributeRange(attribute: ActorStatusAttribute): string | null {
  if (attribute.type !== "number") return null;
  const { min, max } = attribute;
  if (min != null && max != null) return `范围 ${formatActorNumber(min)}–${formatActorNumber(max)}`;
  if (min != null) return `最低 ${formatActorNumber(min)}`;
  if (max != null) return `最高 ${formatActorNumber(max)}`;
  return null;
}

export function actorAttributeOutsideRange(attribute: ActorStatusAttribute): boolean {
  return attribute.type === "number" && typeof attribute.value === "number"
    && ((attribute.min != null && attribute.value < attribute.min)
      || (attribute.max != null && attribute.value > attribute.max));
}

export function actorItemStatusLabel(status: string): string | null {
  return ({ EQUIPPED: "已装备", BROKEN: "损坏", CONSUMED: "已用尽" } as Record<string, string>)[status]
    ?? (/[\u3400-\u9fff]/u.test(status) ? status : null);
}
