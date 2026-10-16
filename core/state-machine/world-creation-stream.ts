type StringToken = { text: string; end: number; complete: boolean };
type ReplyPreview = { text: string; complete: boolean };

const EMPTY: ReplyPreview = { text: "", complete: false };
const ESCAPES: Record<string, string> = { '"': '"', "\\": "\\", "/": "/", b: "\b", f: "\f", n: "\n", r: "\r", t: "\t" };

function whitespace(raw: string, start: number): number {
  let index = start;
  while (index < raw.length && /[ \t\r\n]/u.test(raw[index])) index++;
  return index;
}

/** Decode only a JSON string's contents; pending escapes never become raw text. */
function stringToken(raw: string, start: number): StringToken | null {
  if (raw[start] !== '"') return null;
  let text = "", index = start + 1;
  while (index < raw.length) {
    const character = raw[index++];
    if (character === '"') return { text, end: index, complete: true };
    if (character.charCodeAt(0) < 0x20) return null;
    if (character !== "\\") { text += character; continue; }
    if (index === raw.length) break;
    const escape = raw[index++];
    if (escape === "u") {
      const hex = raw.slice(index, index + 4);
      if (!/^[0-9a-fA-F]*$/u.test(hex)) return null;
      if (hex.length < 4) break;
      text += String.fromCharCode(parseInt(hex, 16)); index += 4;
    } else {
      if (!Object.hasOwn(ESCAPES, escape)) return null;
      text += ESCAPES[escape];
    }
  }
  return { text, end: raw.length, complete: false };
}

/** Find a completed preceding value without treating nested keys or quoted
 * braces/commas as outer fields. JSON.parse rejects malformed prefixes. */
function valueEnd(raw: string, start: number): number | null {
  let depth = 0, quoted = false, escaped = false;
  for (let index = start; index < raw.length; index++) {
    const character = raw[index];
    if (quoted) {
      if (escaped) escaped = false;
      else if (character === "\\") escaped = true;
      else if (character === '"') quoted = false;
    } else if (character === '"') quoted = true;
    else if (depth === 0 && (character === "," || character === "}")) {
      try { JSON.parse(raw.slice(start, index)); return index; } catch { return null; }
    } else if (character === "{" || character === "[") depth++;
    else if (character === "}" || character === "]") depth--;
  }
  return null;
}

/** Only the root assistantReply string is public during co-creation. Never
 * preview raw responses, Markdown wrappers, nested draft fields or secret text
 * that merely contains an assistantReply-shaped substring. */
export function extractWorldCreationReply(raw: string): ReplyPreview {
  let index = whitespace(raw, 0);
  if (raw[index++] !== "{") return EMPTY;
  while (index < raw.length) {
    index = whitespace(raw, index);
    const key = stringToken(raw, index);
    if (!key?.complete) return EMPTY;
    index = whitespace(raw, key.end);
    if (raw[index++] !== ":") return EMPTY;
    index = whitespace(raw, index);
    if (key.text === "assistantReply") {
      const value = stringToken(raw, index);
      return value ? { text: value.text, complete: value.complete } : EMPTY;
    }
    const end = valueEnd(raw, index);
    if (end === null || raw[end] !== ",") return EMPTY;
    index = end + 1;
  }
  return EMPTY;
}
