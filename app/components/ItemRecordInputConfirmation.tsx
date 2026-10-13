import type { ItemRecordInputOption } from "@core/state-machine/play-feedback";

export function ItemRecordInputConfirmation({ option }: {
  option: ItemRecordInputOption;
}) {
  return <div className="min-w-0 space-y-2 rounded-lg border border-[var(--glass-border)] bg-[var(--play-soft)] px-3 py-3" aria-label="确认查看已有物品资料">
    <p className="leading-5 text-[var(--text-primary)]">可以直接查看{option.wholeInventory ? "整个背包" : option.group.targetName}的已有资料。
      只列出已记录的信息，不代表使用、检测或修理物品，也不会完成调查目标。</p>
    {option.wholeInventory && option.itemNames.length > 1 ? <p className="leading-5 text-[var(--text-secondary)]">包含你提到的：{option.itemNames.join("、")}。一次查看完整背包，不只处理其中一件。</p> : null}
    <p className="text-[11px] leading-5 text-[var(--text-secondary)]">点击下方“{option.wholeInventory ? "查看背包资料" : "查看已有资料"}”或按 Enter 确认，保留这段输入中的限制。若想操作物品，请修改输入或选择相应行动。</p>
  </div>;
}
