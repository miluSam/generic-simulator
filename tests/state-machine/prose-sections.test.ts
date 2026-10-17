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

  it("drops resolution clauses that merge several finding sentences into one", () => {
    // 草原世界第一章：结局把三句发现并成一句、只多了「你自己上坡看了」「看样子」
    const prose = [
      "你在北坡仔细查看了一番。",
      "调查发现：石头堆旁的压痕\n石头堆背风的一侧有一片草被压倒了，压痕顺着坡往北去。压痕边缘的草叶还带着一点湿气，不像放了好几天的样子。压痕里能看出不止一处落脚的地方，但分不清是几只牲口走过的。",
      "阶段结局：巴图说他在北坡没看见狼，只看见草被压过。你自己上坡看了，石头堆背风一侧的草被压倒，压痕顺着坡往北去，边缘草叶还带着一点湿气，看样子不像放了好几天的。那是什么留下的、狼还在不在附近，这会儿看不出来。",
    ].join("\n\n");
    expect(proseSections(prose).story.split("\n\n").at(-1)).toBe("巴图说他在北坡没看见狼，只看见草被压过。那是什么留下的、狼还在不在附近，这会儿看不出来。");
    // 新判断占了大半句时只去掉重复的小句
    const mixed = "调查发现：纸卡\n编号栏写着 HF-1998-047。\n\n阶段结局：编号栏写着 HF-1998-047，这说明卡片属于同一批借出记录，还要再对照登记簿。";
    expect(proseSections(mixed).story.split("\n\n").at(-1)).toBe("这说明卡片属于同一批借出记录，还要再对照登记簿。");
  });

  it("handles a finding without a chapter resolution", () => {
    const { story, hook } = proseSections("你在登记柜仔细查看眼前的痕迹。\n\n调查发现：登记页\n寄存人栏写着林素芬。");
    expect(story).toBe("你在登记柜仔细查看眼前的痕迹。\n\n寄存人栏写着林素芬。");
    expect(hook).toBeNull();
  });
});
