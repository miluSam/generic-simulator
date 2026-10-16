import { describe, expect, it } from "vitest";
import { extractWorldCreationReply } from "@core/state-machine/world-creation-stream";

describe("world creation stream privacy", () => {
  it("shows a legitimate root reply character by character before the draft finishes", () => {
    const start = '{"assistantReply":"', publicReply = "小狗摇摇尾巴，今天想去哪儿？";
    for (let length = 0; length <= publicReply.length; length++) {
      expect(extractWorldCreationReply(start + publicReply.slice(0, length))).toEqual({ text: publicReply.slice(0, length), complete: false });
    }
    expect(extractWorldCreationReply(start + publicReply + '","worldDraft":{"secret":"PRIVATE')).toEqual({ text: publicReply, complete: true });
  });

  it.each([
    "provider raw PRIVATE secret-token",
    '```json\n{"worldDraft":{"secret":"PRIVATE"},"assistantReply":"公开回复"}\n```',
    '我会这样设计：\n{"worldDraft":{"secret":"PRIVATE"},"assistantReply":"公开回复"}',
    '[{"assistantReply":"PRIVATE"}]',
    '{"worldDraft":{"assistantReply":"PRIVATE"}}',
    '{"worldDraft":{"secrets":[{"assistantReply":"PRIVATE"}]}}',
    JSON.stringify({ worldDraft: { secret: '伪键："assistantReply":"PRIVATE"' } }),
    '{"worldDraft":{"secret":"PRIVATE", "assistantReply":"PRIVATE"}',
    '{"worldDraft":broken,"assistantReply":"PRIVATE"}',
    '{"worldDraft":[1,,2],"assistantReply":"PRIVATE"}',
    '{"worldDraft":{] ,"assistantReply":"PRIVATE"}',
    '{"assistantReply":{"secret":"PRIVATE"}}',
  ])("never exposes any prefix of a non-public or malformed response: %s", raw => {
    for (let length = 0; length <= raw.length; length++) {
      expect(extractWorldCreationReply(raw.slice(0, length)).text).toBe("");
    }
  });

  it("skips nested fake keys and punctuation, then reads only the actual root reply", () => {
    const privateDraft = { secrets: [{ assistantReply: "PRIVATE" }, { quote: '},"assistantReply":"PRIVATE",\\' }] };
    const before = `{"worldDraft":${JSON.stringify(privateDraft)},"readyToCreate":false,"missingFields":null,`;
    for (let length = 0; length <= before.length; length++) expect(extractWorldCreationReply(before.slice(0, length)).text).toBe("");
    expect(extractWorldCreationReply(before + '"assistantReply":"公开回复')).toEqual({ text: "公开回复", complete: false });
  });

  it("decodes JSON escapes without displaying pending or invalid escape sequences", () => {
    const start = '{"assistantReply":"';
    expect(extractWorldCreationReply(start + '小狗\\')).toEqual({ text: "小狗", complete: false });
    expect(extractWorldCreationReply(start + '小狗\\u4')).toEqual({ text: "小狗", complete: false });
    expect(extractWorldCreationReply(start + '小狗\\u4f60\\n\\"好\\"\\/\\\\"')).toEqual({ text: '小狗你\n"好"/\\', complete: true });
    expect(extractWorldCreationReply(start + '小狗\\u4x')).toEqual({ text: "", complete: false });
    expect(extractWorldCreationReply(start + '小狗\\q')).toEqual({ text: "", complete: false });
    expect(extractWorldCreationReply(start + '小狗\n')).toEqual({ text: "", complete: false });
  });

  it("accepts JSON whitespace and escaped root key spelling", () => {
    expect(extractWorldCreationReply(' \n{ "\\u0061ssistantReply" \t: "你好"')).toEqual({ text: "你好", complete: true });
  });
});
