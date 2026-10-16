import { authoringReviewMessage } from "./authoring-review";

const PRESERVED = "草案与输入已保留，不会自动重试。";

const providerReasons: Record<string, string> = {
  "连接失败": "无法连接模型服务，请在「模型」页面检查 API 地址、网络及代理。",
  "请求超时": "模型请求超时，请检查模型服务响应速度，或切换可用模型后明确再发送。",
  "HTTP 请求或响应读取失败": "模型请求或响应读取失败，请检查接口协议与服务状态。",
  "输出达到长度上限": "模型输出达到长度上限，请提高模型输出上限，或切换可用模型后明确再发送。",
  "正文未正常完成：可能为长度限制、工具调用或内容过滤，当前响应无法区分": "模型正文未正常完成，当前记录无法区分长度限制、工具调用或内容过滤；请在「运行观测」核对记录与模型配置。",
  "正文被内容过滤终止": "模型服务因内容过滤终止输出，请核对服务商限制与本次创作方向。",
  "服务返回工具调用，文字回答未完成": "模型返回工具调用，未完成所需文字结果，请检查模型与接口配置。",
  "服务返回未识别的结束原因": "模型返回未识别的结束原因，请检查模型与接口兼容性。",
  "模型返回空正文": "模型返回空正文，请检查所选模型是否支持当前文字输出协议。",
  "流式响应意外结束，未收到结束标记": "模型流式响应中断，请检查网络、代理与模型服务状态。",
  "流式事件不是有效 JSON": "模型流式响应格式无效，请检查模型与接口兼容性。",
  "流式响应包含无效 UTF-8 字节": "模型流式响应编码无效，请检查模型与接口兼容性。",
  "服务端返回流式错误事件": "模型服务在输出过程中报错，请核对服务状态与「运行观测」中的调用记录。",
  "服务端返回错误响应": "模型服务返回错误，请核对服务状态与「运行观测」中的调用记录。",
  "服务响应不是有效 JSON": "模型服务响应格式无效，请检查模型与接口兼容性。",
  "请求或响应协议未成功": "模型请求或响应协议未成功，请核对模型配置与「运行观测」中的调用记录。",
};

function httpReason(status: number): string {
  if (status === 401 || status === 403) return "认证失败或无模型访问权限，请在「模型」页面检查 API Key 与模型权限。";
  if (status === 402) return "账户余额或计费额度不足，请检查服务商账户，或切换可用模型。";
  if (status === 404) return "接口地址或模型 ID 不存在，请在「模型」页面核对配置。";
  if (status === 429) return "服务限流或额度不足，请检查服务商额度，稍后明确再发送。";
  if (status >= 500) return "模型服务暂时不可用，请检查服务状态，稍后明确再发送。";
  return "模型服务拒绝请求，请检查接口协议与参数配置。";
}

/** Render only host-owned categories. Blueprint validator details can contain
 * authored fields; provider bodies, endpoints and arbitrary suffixes stay hidden. */
export function worldCreationErrorMessage(error: unknown): string {
  const review = authoringReviewMessage(error);
  if (review) return review;
  const message = error instanceof Error ? error.message : typeof error === "string" ? error : "";
  if (message.startsWith("玩法蓝图未通过结构检查：")) {
    return `设计玩法未完成：模型已返回，但玩法蓝图未通过结构检查，尚未开始构建世界。请在「运行观测」查看本次失败记录，核对后明确再发送。${PRESERVED}`;
  }
  const provider = /^(设计玩法未完成：)?世界共创模型调用失败（([^\r\n]+)）；正文和用量仅记录实际可得值，未自动重试。$/u.exec(message);
  if (provider && provider[0] === message) {
    const detail = provider[2];
    const status = /^HTTP ([1-5][0-9]{2})$/u.exec(detail);
    const reason = status ? `HTTP ${status[1]}：${httpReason(Number(status[1]))}`
      : Object.hasOwn(providerReasons, detail) ? providerReasons[detail] : null;
    if (reason) return `${provider[1] ? "设计玩法" : "构建世界"}未完成：${reason}${PRESERVED}`;
  }
  if (message === "未检测到可用的对话模型。请先在「模型」页面配置至少一个 CHAT 模型。") {
    return `尚未开始世界共创：请先在「模型」页面配置可用的对话模型。${PRESERVED}`;
  }
  if (message === "保存世界共创调用审计失败；请先查看运行观测，勿自动重复请求") {
    return `世界共创调用记录保存失败。模型可能已返回，请先在「运行观测」核对本次记录，再决定是否重新发送。${PRESERVED}`;
  }
  return `世界共创未完成，原因暂未识别。请在「运行观测」查看本次记录，再决定是否重新发送。${PRESERVED}`;
}
