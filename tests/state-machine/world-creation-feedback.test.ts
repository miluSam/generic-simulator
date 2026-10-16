import { describe, expect, it } from "vitest";
import { worldCreationErrorMessage } from "@core/state-machine/world-creation-feedback";

const providerError = (detail: string, blueprint = false) => `${blueprint ? "设计玩法未完成：" : ""}世界共创模型调用失败（${detail}）；正文和用量仅记录实际可得值，未自动重试。`;

describe("world creation failure feedback", () => {
  it("identifies blueprint validation after a successful response without exposing validator details", () => {
    const message = worldCreationErrorMessage("玩法蓝图未通过结构检查：private-draft-item has invalid effect secret-token。原始响应已记录，尚未开始构建世界。");
    expect(message).toContain("模型已返回，但玩法蓝图未通过结构检查");
    expect(message).toContain("尚未开始构建世界");
    expect(message).toContain("运行观测");
    expect(message).toContain("草案与输入已保留");
    expect(message).toContain("不会自动重试");
    expect(message).not.toMatch(/连接|private-draft-item|secret-token|invalid effect/);
  });

  it.each([
    ["连接失败", "检查 API 地址、网络及代理"],
    ["HTTP 401", "认证失败或无模型访问权限"],
    ["HTTP 403", "认证失败或无模型访问权限"],
    ["HTTP 402", "账户余额或计费额度不足"],
    ["HTTP 404", "接口地址或模型 ID 不存在"],
    ["HTTP 429", "服务限流或额度不足"],
    ["HTTP 503", "模型服务暂时不可用"],
    ["HTTP 400", "模型服务拒绝请求"],
    ["请求超时", "模型请求超时"],
    ["输出达到长度上限", "提高模型输出上限"],
    ["模型返回空正文", "模型返回空正文"],
    ["流式响应意外结束，未收到结束标记", "模型流式响应中断"],
    ["服务响应不是有效 JSON", "模型服务响应格式无效"],
  ])("preserves safe provider classification for both stages: %s", (detail, explanation) => {
    for (const blueprint of [false, true]) {
      const message = worldCreationErrorMessage(new Error(providerError(detail, blueprint)));
      expect(message).toContain(`${blueprint ? "设计玩法" : "构建世界"}未完成`);
      expect(message).toContain(explanation);
      expect(message).toContain("不会自动重试");
      if (detail.startsWith("HTTP ")) expect(message).toContain(detail);
    }
  });

  it.each([
    "HTTP 402 private-draft secret-token", "constructor", "toString", "HTTP 999", "raw provider secret-token",
  ])("rejects unknown provider detail without echoing it: %s", detail => {
    expect(worldCreationErrorMessage(providerError(detail))).toBe(worldCreationErrorMessage(null));
  });

  it.each(["\n", " secret-token", "\nprivate-draft", "\r\n"])("rejects a valid provider envelope with an arbitrary suffix: %j", suffix => {
    expect(worldCreationErrorMessage(providerError("HTTP 401") + suffix)).toBe(worldCreationErrorMessage(null));
  });

  it("does not infer connection failure from unknown text or coerce error objects", () => {
    const unknown = worldCreationErrorMessage({ message: "HTTP 401", toString: () => "private-draft" });
    expect(unknown).toContain("原因暂未识别");
    expect(unknown).not.toMatch(/连接|401|private-draft/);
    expect(worldCreationErrorMessage("raw provider private-draft secret-token")).toBe(unknown);
    expect(worldCreationErrorMessage("prefix " + providerError("HTTP 402"))).toBe(unknown);
  });

  it("keeps authoring review, missing model and audit persistence guidance", () => {
    expect(worldCreationErrorMessage("AUTHORING_REVIEW_UNAVAILABLE")).toContain("作者预案审核未完成");
    expect(worldCreationErrorMessage("AUTHORING_REVIEW_REJECTED:IDENTITY_UNSUPPORTED")).toContain("材料不足以确定人物身份");
    expect(worldCreationErrorMessage("未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。")).toContain("配置可用的对话模型");
    expect(worldCreationErrorMessage("保存世界共创调用审计失败；请先查看运行观测，勿自动重复请求")).toContain("模型可能已返回");
  });
});
