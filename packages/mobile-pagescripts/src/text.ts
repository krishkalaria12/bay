// Match bay_core::js::slice. Repair lone surrogates supplied by the DOM before JSON transport.
export function boundedText(value: string, limit: number): string {
  const end = value.length > limit && /[\uD800-\uDBFF]/.test(value.charAt(limit - 1)) && /[\uDC00-\uDFFF]/.test(value.charAt(limit)) ? limit - 1 : limit;
  return value.slice(0, end).replace(/[\uD800-\uDFFF]/gu, "\uFFFD");
}
