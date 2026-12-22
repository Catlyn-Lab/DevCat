/** `s` without control characters (line breaks and tabs stay), so text can't carry terminal keys. */
export const stripControls = (s: string): string =>
  // eslint-disable-next-line no-control-regex
  s.replace(/\r\n?/g, "\n").replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/g, "");
