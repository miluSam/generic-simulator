import { describe, expect, it } from "vitest";
import { proseSections } from "../../core/state-machine/prose-sections";

const toolChapter = [
  "你在标签台使用检验灯完成了本次调查。",
  "本次行动的变化：\n检验灯电量：20 → 18",
  "调查发现：褪色标签\n检验灯照在标签上，能看清褪色字迹写着：HF-1998-047。",
  "阶段结局：用检验灯读到完整入库编号 HF-1998-047，寄存人姓名仍然未知。\n后续线索（待验证）：去登记柜按编号翻登记页。",
  "材料中的部分解答：\n完整入库编号：HF-1998-047\n仍待确认：登记寄存人姓名尚未取得。",
].join("\n\n");

describe("prose sections", () => {
  it("keeps the narration and discovery, folds the bookkeeping away", () => {
    const { story, hook } = proseSections(toolChapter);
    expect(story).toBe([
      "你在标签台使用检验灯完成了本次调查。",
      "检验灯照在标签上，能看清褪色字迹写着：HF-1998-047。",
      "用检验灯读到完整入库编号 HF-1998-047，寄存人姓名仍然未知。",
    ].join("\n\n"));
    expect(hook).toBe("去登记柜按编号翻登记页。");
    for (const label of ["本次行动的变化", "调查发现：", "阶段结局：", "后续线索", "材料中的", "20 → 18"]) {
      expect(story).not.toContain(label);
    }
  });

  it("leaves ordinary model prose untouched", () => {
    const prose = "你推开门。\n\n风从缝里钻进来，纸页轻轻翻动。";
    expect(proseSections(prose)).toEqual({ story: prose, hook: null });
  });

  it("drops resolution sentences that only repeat the finding just shown", () => {
    const prose = [
      "你在登记柜仔细查看了一番。",
      "调查发现：借出登记卡\n格板后面夹着一张硬纸卡。卡面印着“借出登记卡”，编号栏手写着 HF-1998-047，归还日期栏空着，没有划销。",
      "阶段结局：那张卡片是一张硬纸卡，卡面印着“借出登记卡”，编号栏写着 HF-1998-047，归还日期栏空着、没有划销。卡片本身写的是借出登记，不能据此判断这盒带子是否已经归还。\n后续线索（待验证）：归还日期栏为什么空着。",
    ].join("\n\n");
    const { story, hook } = proseSections(prose);
    expect(story).toBe([
      "你在登记柜仔细查看了一番。",
      "格板后面夹着一张硬纸卡。卡面印着“借出登记卡”，编号栏手写着 HF-1998-047，归还日期栏空着，没有划销。",
      "卡片本身写的是借出登记，不能据此判断这盒带子是否已经归还。",
    ].join("\n\n"));
    expect(hook).toBe("归还日期栏为什么空着。");
  });

  it("handles a finding without a chapter resolution", () => {
    const { story, hook } = proseSections("你在登记柜仔细查看眼前的痕迹。\n\n调查发现：登记页\n寄存人栏写着林素芬。");
    expect(story).toBe("你在登记柜仔细查看眼前的痕迹。\n\n寄存人栏写着林素芬。");
    expect(hook).toBeNull();
  });
});
