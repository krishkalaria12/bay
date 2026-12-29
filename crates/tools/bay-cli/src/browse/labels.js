// A document query sees neither shadow labels nor detached trees. Keep the
// first match (even an empty or hidden one) for this one evaluation only.
let labelsById;
const _labelFor = (id) => {
  if (!labelsById) {
    labelsById = new Map();
    for (const label of document.querySelectorAll("label[for]")) {
      const key = label.getAttribute("for");
      if (!labelsById.has(key)) labelsById.set(key, label);
    }
  }
  // CSS.escape replaces NUL in the old attribute selector.
  return labelsById.get(String(id).replace(/\0/g, "\uFFFD"));
};
