/** IME candidate confirmation is input editing, not a request to send. Some
 * WebViews report keyCode 229 while finishing composition even when the flag
 * has already cleared, so both signals must be checked. */
export function shouldSubmitTextOnEnter(event: {
  key: string;
  shiftKey: boolean;
  isComposing?: boolean;
  keyCode?: number;
  repeat?: boolean;
}): boolean {
  return event.key === "Enter" && !event.shiftKey && !event.isComposing && event.keyCode !== 229 && !event.repeat;
}
