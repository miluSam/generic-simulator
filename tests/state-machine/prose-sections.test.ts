import { describe, expect, it } from "vitest";
import { proseSections, recheckNote } from "../../core/state-machine/prose-sections";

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


  it("drops a sentence that points back at resolution sentences already dropped", () => {
    // 真实白鸥角灯塔第二章：发现上一轮已读过，结局只剩「这些只说明……」挂在鲁伯的话后面
    const earlier = "工作台上摊着一块洗得发白的擦镜布，一角浸着洗不掉的旧油渍，摸上去还有点潮。旁边木匣里放着灯油罐，壶嘴下垫着一小块布；罐身刻着一道浅横痕，油面正好停在痕的位置。";
    const prose = [
      "点灯时间和天气，两样都别落下。",
      "阶段结局：擦镜布摊在工作台上，洗得发白，一角浸着洗不掉的旧油渍，摸上去还有点潮；灯油罐收在旁边的木匣里，壶嘴下垫着一小块布，罐身刻着一道浅横痕，油面正好停在痕的位置。这些只说明家什现在放在哪、看着怎样，还看不出这罐油今晚够点几次。",
    ].join("\n\n");
    expect(proseSections(prose, earlier).story).toBe("点灯时间和天气，两样都别落下。");
    // 前一句还在时照常显示
    expect(proseSections(prose).story).toContain("这些只说明");
  });

  it("skips the generic look lead when the player wrote how they looked", () => {
    // 真实白鸥角灯塔第三章：玩家写「我拉开工作台的抽屉，看看里面有什么」，正文却以「你在工具间仔细查看了一番。」开头
    const prose = "你在工具间仔细查看了一番。\n\n工作台抽屉里放着几截削短的铅笔。";
    expect(proseSections(prose, "", "我拉开工作台的抽屉，看看里面有什么").story).toBe("工作台抽屉里放着几截削短的铅笔。");
    // 点按钮「观察工具间」、没有输入、或只有开头一段时照常
    expect(proseSections(prose, "", "观察工具间").story).toBe(prose);
    expect(proseSections(prose).story).toBe(prose);
    expect(proseSections("你在工具间仔细查看了一番。", "", "我看看").story).toBe("你在工具间仔细查看了一番。");
    // 结构化正文也一样
    const structured = "你在工具间仔细查看了一番。\n\n调查发现：抽屉\n抽屉里有铅笔。";
    expect(proseSections(structured, "", "我拉开抽屉看看").story).toBe("抽屉里有铅笔。");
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

  it("drops resolution sentences that repeat a finding shown in an earlier turn", () => {
    // 真实草原世界：上一轮察看营地刚读到地面，下一轮和老周交谈后结局又抄一遍
    const earlier = "你在营地仔细查看了一番。\n\n营地东边靠来路的那片地，草被踩得贴地，泥地上有羊蹄印，也有鞋底踩的坑，几处印子叠在一起，看不出哪一处是今天新添的。靠北的一头草叶压伏得多些，朝河湾那一头的土是干的。";
    const prose = "东边那条道上倒是清静，没碰上什么事。\n\n阶段结局：营地东边靠来路的那片地，草被踩贴，泥地上有羊蹄印，也有鞋底踩的坑，几处印子叠在一起，看不出哪一处是今天新添的；靠北的一头草叶压伏得多些，朝河湾那一头的土是干的。老周走的是东边的路。";
    expect(proseSections(prose, earlier).story).toBe("东边那条道上倒是清静，没碰上什么事。\n\n老周走的是东边的路。");
    expect(proseSections(prose).story).toContain("草被踩贴");
  });

  it("drops a resolution that only abbreviates the finding just shown", () => {
    // 真实茶馆世界第二章：结局把茶库门的发现缩写一遍
    const prose = [
      "你在天井仔细查看了一番。",
      "调查发现：茶库门\n茶库门上的锁是旧铜锁，锁身有新的擦痕，门框下沿的木头上有一道浅浅的划痕，像是被什么东西别过。门缝里透出一股陈茶和樟木混着的味道。划痕是不是新近留下的，从门框上看不出来。",
      "阶段结局：陈老先生说前几天早上他来得早，看见茶库那边门开着一条缝。你到天井看了茶库门，门框下沿有一道浅划痕，门缝里有陈茶和樟木的味道。两道痕迹是谁弄的，眼下都没有凭据。",
    ].join("\n\n");
    expect(proseSections(prose).story.split("\n\n").at(-1))
      .toBe("陈老先生说前几天早上他来得早，看见茶库那边门开着一条缝。两道痕迹是谁弄的，眼下都没有凭据。");
  });

  it("drops long clauses that copy the previous turn's finding", () => {
    // 真实茶馆世界第六章：结局把上一轮的簸箕发现又抄一遍
    const earlier = "你在前堂仔细查看了一番。\n\n前堂门后的墙角靠着竹扫帚和一只旧簸箕，簸箕底剩着一小撮碎茶梗和几片干叶，梗子干得发脆；簸箕沿上积着一层薄灰。扫帚的竹柄被手磨得发亮，帚梢上还夹着一小截干茶梗。";
    const prose = "你在天井仔细查看了一番。\n\n调查发现：气窗\n茶库门上方有一扇小气窗，横档上灰被蹭掉了一道。\n\n阶段结局：前堂门后墙角的旧簸箕里，还剩一小撮干得发脆的碎茶梗和几片干叶，扫帚的帚梢上也夹着一小截干茶梗。气窗上的蹭痕是谁留下的，还不知道。";
    expect(proseSections(prose, earlier).story.split("\n\n").at(-1)).toBe("气窗上的蹭痕是谁留下的，还不知道。");
  });

  it("keeps clauses that state what is still unknown", () => {
    // 真实矮丘：只按小句比时「窄道是什么踩出来的」被当成重复，留下半截「这点还看不出来。」
    const prose = "你在矮丘仔细查看了一番。\n\n调查发现：矮丘坡上的窄道\n坡的西南面有一条被踩出来的窄道，顺着坡往西边去。\n\n阶段结局：窄道是什么踩出来的，这点还看不出来。";
    const earlier = "那是什么留下的、狼还在不在附近，这会儿看不出来。";
    expect(proseSections(prose, earlier).story).toBe("你在矮丘仔细查看了一番。\n\n坡的西南面有一条被踩出来的窄道，顺着坡往西边去。\n\n窄道是什么踩出来的，这点还看不出来。");
  });

  it("splits the recheck notice from the story, including old saves", () => {
    expect(recheckNote("重新核对了与巴图的对话，已满足「弄清北坡的痕迹」这一步的交谈目标。"))
      .toEqual({ note: "重新核对了与巴图的对话，已满足「弄清北坡的痕迹」这一步的交谈目标。", rest: "" });
    const old = recheckNote("【原话复核】重新核对了与乌日娜交谈时保存的原话，确认其满足「决定今天往哪儿赶羊」中的当前交谈目标。本次没有重新对话，也没有重放人物或资源变化。\n\n阶段结局：羊往南边赶。");
    expect(old.note).toBe("重新核对了与乌日娜交谈时保存的原话，确认其满足「决定今天往哪儿赶羊」中的当前交谈目标。");
    expect(proseSections(old.rest).story).toBe("羊往南边赶。");
  });
});
