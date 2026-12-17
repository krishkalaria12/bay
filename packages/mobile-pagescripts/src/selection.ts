// Run in Bay’s isolated world. Editing controls keep the system selection menu.
// Only a deliberate action in native UI ever opens a page or sends a search.
export const WATCH_SELECTION_SCRIPT = `
const key = Symbol.for("bay.selection");
if (window[key]) return true;
window[key] = true;
let timer;
let last = "";
const editable = node => {
  const element = node?.nodeType === 1 ? node : node?.parentElement;
  return element?.isContentEditable || !!element?.closest("input, textarea, [contenteditable]");
};
const report = () => {
  const selection = document.getSelection();
  let text = "";
  if (selection && !selection.isCollapsed && !editable(document.activeElement) &&
      !editable(selection.anchorNode) && !editable(selection.focusNode)) {
    const value = selection.toString();
    if (value.length <= 8192 && new TextEncoder().encode(value).length <= 8192 && value.trim()) text = value;
  }
  if (last === text) return;
  last = text;
  post({ type: "selection", text });
};
document.addEventListener("selectionchange", () => {
  clearTimeout(timer);
  timer = setTimeout(report, 120);
});
return true;
`;
