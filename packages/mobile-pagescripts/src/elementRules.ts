// Also included by bay-runtime's Boosts picker. Keep this a single raw string.
// A rule is data, never executable CSS. Recheck the unique node before applying
// it, including when a framework recycles a DOM node without changing its path.
export const ELEMENT_RULES = String.raw`
const elements = (window[Symbol.for("bay.elements")] ??= (() => {
  const site = () => /^https?:$/.test(location.protocol) ? location.hostname.replace(/^www\./, "").replace(/\.$/, "") : "";
  const viewport = () => innerWidth > innerHeight ? "landscape" : "portrait";
  const fields = "input,textarea,select,option,output,[contenteditable],[role=textbox],[role=combobox]";
  const kinds = { a:"Link", aside:"Sidebar", button:"Button", img:"Image", nav:"Navigation", header:"Header",
    footer:"Footer", article:"Article", section:"Section", div:"Block", li:"List item", p:"Paragraph", iframe:"Frame" };
  const identity = el => {
    const tag = el.localName;
    const role = el.getAttribute("role") || "";
    // Never read value, placeholder, editable text, or a parent's aggregate
    // text when that would include a control or an editable descendant.
    const sensitive = el.closest(fields) || el.querySelector(fields);
    const compact = s => (s || "").replace(/\s+/g, " ").trim().slice(0, 256);
    const text = sensitive ? "" : compact(el.textContent);
    const words = sensitive ? "" : compact(el.getAttribute("aria-label") || el.getAttribute("alt") ||
      el.getAttribute("title")) || text;
    const title = kinds[tag] || (tag.charAt(0).toUpperCase() + tag.slice(1, 24));
    const label = words ? title + " “" + Array.from(words).slice(0, 42).join("") + "”" : title;
    const parent = el.parentElement;
    const key = node => node && [node.localName, node.id, Array.from(node.classList).sort()];
    const children = Array.from({length:Math.min(el.children.length, 12)}, (_,i) => key(el.children[i]));
    const detail = JSON.stringify([key(el), key(parent), role, words, text, children, el.childElementCount]);
    // Two independent 32-bit rolling hashes. Keep only a local comparison token.
    let a = 2166136261, b = 5381;
    for (let i = 0; i < detail.length; i++) {
      a = Math.imul(a ^ detail.charCodeAt(i), 16777619);
      b = Math.imul(b, 33) ^ detail.charCodeAt(i);
    }
    const hex = n => (n >>> 0).toString(16).padStart(8, "0");
    if (!el.id && !el.classList.length && !role && !words && !children.some(c => c[1] || c[2].length)) return null;
    return { fingerprint: hex(a) + hex(b), label };
  };
  const unique = selector => {
    try {
      const nodes = document.querySelectorAll(selector);
      const el = nodes[0];
      return nodes.length === 1 && el && document.body?.contains(el) && el !== document.body ? el : null;
    } catch { return null; }
  };
  const capture = (el, selector) => {
    if (!el?.isConnected || !site()) return null;
    if (el.id && unique("#" + CSS.escape(el.id)) === el) selector = "#" + CSS.escape(el.id);
    if (!selector || selector.length > 2000 || unique(selector) !== el) return null;
    const info = identity(el);
    return info && { version: 1, host: site(), selector, ...info };
  };
  const parse = raw => {
    if (typeof raw !== "string" || raw.length > 8192) return null;
    // An old rule has no fingerprint. Only an explicit, unique ID is usable.
    if (/^#[a-zA-Z_][\w-]*$/.test(raw)) return { selector: raw, legacy: true };
    try {
      const r = JSON.parse(raw);
      if (r.version !== 1 || r.host !== site() || !site() || typeof r.selector !== "string" ||
          !/^[a-f0-9]{16}$/.test(r.fingerprint)) return null;
      if ("layout" in r) {
        const l = r.layout;
        if (!["portrait","landscape"].includes(l.viewport) || l.width < 1 || l.height < 1 ||
            ![l.x,l.y,l.width,l.height].every(v => Number.isInteger(v) && Math.abs(v) <= 16384)) return null;
      }
      return r;
    } catch { return null; }
  };
  const resolve = r => {
    if (!r || (r.layout && r.layout.viewport !== viewport())) return null;
    const el = unique(r.selector);
    return el && (r.legacy || identity(el)?.fingerprint === r.fingerprint) ? el : null;
  };
  // Only restore properties we still own. Preserve site changes made during editing.
  const paint = (el, styles) => {
    const saved = Object.entries(styles).map(([prop, value]) => {
      const old = el.style.getPropertyValue(prop), priority = el.style.getPropertyPriority(prop);
      el.style.setProperty(prop, value, "important");
      return [prop, old, priority, el.style.getPropertyValue(prop)];
    });
    return () => {
      for (const [prop, old, priority, value] of saved) {
        if (el.style.getPropertyValue(prop) === value && el.style.getPropertyPriority(prop) === "important")
          el.style.setProperty(prop, old, priority);
      }
    };
  };
  const fits = el => {
    const rect = el.getBoundingClientRect();
    return rect.width > 0 && rect.height > 0 && rect.left >= -0.5 && rect.top >= -0.5 &&
      rect.right <= innerWidth + 0.5 && rect.bottom <= innerHeight + 0.5;
  };
  const apply = (el, l) => {
    if (!l) return paint(el, {display: "none"});
    if (!("translate" in el.style) || l.viewport !== viewport() || l.width < 1 || l.height < 1 || l.width > innerWidth || l.height > innerHeight) return null;
    const undo = paint(el, {
      "box-sizing": "border-box", width: l.width + "px", height: l.height + "px",
      translate: l.x + "px " + l.y + "px"
    });
    const rect = el.getBoundingClientRect();
    if (fits(el) && Math.abs(rect.width - l.width) <= 1 && Math.abs(rect.height - l.height) <= 1) return undo;
    undo();
    return null;
  };
  let rules = [], preview = null, draft = null;
  const applied = new Map();
  const refresh = (resize = false) => {
    observer.disconnect();
    const matches = new Map();
    for (const [raw, rule] of rules) {
      const el = resolve(rule);
      if (!el || raw === preview || (draft?.el === el && rule.layout)) continue;
      if (!matches.has(el) || !rule.layout) matches.set(el, [raw,rule]);
    }
    for (const [el, edit] of applied) {
      if (matches.get(el)?.[0] !== edit.raw || (edit.layout && (resize || !fits(el)))) {
        edit.undo();
        applied.delete(el);
      }
    }
    for (const [el, [raw,rule]] of matches) {
      if (applied.has(el)) continue;
      const undo = apply(el, rule.layout);
      if (undo) applied.set(el, {raw, layout: rule.layout, undo});
    }
    if (rules.length || draft) observer.observe(document.documentElement, {
      subtree:true, childList:true, characterData:true, attributes:true,
      attributeFilter:["class","id","role","aria-label","title","alt","contenteditable"]
    });
  };
  const observer = new MutationObserver(() => {
    draft?.check();
    refresh();
  });
  let removeOutline = null;
  const inspect = raw => {
    removeOutline?.();
    removeOutline = null;
    preview = null;
    refresh();
    if (!raw) return false;
    const rule = parse(raw), el = resolve(rule);
    if (!el || applied.get(el)?.raw !== raw) return false;
    preview = raw;
    refresh();
    removeOutline = paint(el, {outline:"3px dashed #ff5f57", "outline-offset":"2px"});
    el.scrollIntoView?.({block:"nearest", inline:"nearest"});
    return true;
  };
  const close = () => {
    draft?.dispose();
    draft = null;
    inspect(null);
  };
  const resize = () => refresh(true);
  const install = list => {
    if (rules.length && rules.length === list.length && rules.every(([raw],i) => raw === list[i])) {
      refresh();
      return applied.size;
    }
    const next = list.slice(0,300).map(raw => [raw, parse(raw)]).filter(([,rule]) => rule);
    if (preview && !next.some(([raw]) => raw === preview)) inspect(null);
    rules = next;
    window.removeEventListener("resize", resize);
    if (rules.length) window.addEventListener("resize", resize);
    refresh(true);
    return applied.size;
  };
  const begin = (el, selector, root, changed, labels) => {
    close();
    const rule = capture(el, selector);
    if (!rule) return false;
    const previous = applied.get(el)?.layout;
    const rect = el.getBoundingClientRect();
    let layout = previous || {viewport:viewport(), x:0, y:0, width:Math.round(rect.width), height:Math.round(rect.height)};
    let undo, drag;
    const frame = document.createElement("div");
    frame.style.cssText = "position:fixed;pointer-events:none;outline:2px solid #4F7BE8;box-sizing:border-box";
    root.append(frame);
    const place = () => {
      const r = el.getBoundingClientRect();
      frame.style.display = undo ? "block" : "none";
      Object.assign(frame.style, {left:r.left+"px",top:r.top+"px",width:r.width+"px",height:r.height+"px"});
      changed(layout, !!undo);
    };
    const redraw = () => {
      undo?.();
      undo = resolve(rule) === el ? apply(el, layout) : null;
      place();
    };
    const step = (key, delta) => {
      const old = layout;
      layout = {...layout, [key]: layout[key] + delta};
      redraw();
      if (!undo) { layout = old; redraw(); }
    };
    labels.forEach((label,index) => {
      const button = document.createElement("button");
      button.type = "button";
      button.setAttribute("aria-label", label);
      button.textContent = index ? "⤡" : "✥";
      button.style.cssText = "all:initial;display:grid;place-items:center;position:absolute;width:40px;height:40px;pointer-events:auto;touch-action:none;background:#2656c7;color:white;border-radius:12px;font:23px system-ui;" +
        (index ? "right:0;bottom:0;cursor:nwse-resize" : "left:0;top:0;cursor:move");
      button.onpointerdown = e => {
        e.preventDefault();
        drag = {x:e.clientX, y:e.clientY, start:layout};
        button.setPointerCapture(e.pointerId);
      };
      button.onpointermove = e => {
        if (!drag) return;
        const dx = Math.round(e.clientX - drag.x), dy = Math.round(e.clientY - drag.y);
        const {start} = drag;
        const last = layout;
        layout = index ? {...start,width:start.width+dx,height:start.height+dy} : {...start,x:start.x+dx,y:start.y+dy};
        redraw();
        if (!undo) { layout = last; redraw(); }
      };
      button.onlostpointercapture = () => { drag = null; };
      button.onkeydown = e => {
        if (!["ArrowLeft","ArrowRight","ArrowUp","ArrowDown"].includes(e.key)) return;
        e.preventDefault();
        const horizontal = /Left|Right/.test(e.key);
        step(index ? (horizontal ? "width" : "height") : (horizontal ? "x" : "y"), /Left|Up/.test(e.key) ? -1 : 1);
      };
      frame.append(button);
    });
    window.addEventListener("scroll",place,true);
    window.addEventListener("resize",redraw);
    draft = {el, step, check: () => {
      if (resolve(rule) !== el || !fits(el)) {
        undo?.();
        undo = null;
        place();
      }
    }, save: () => {
      if (!undo || resolve(rule) !== el || layout.viewport !== viewport() || !fits(el)) return null;
      return {...rule, layout, label:rule.label + " · " + layout.viewport};
    }, dispose: () => {
      undo?.();
      frame.remove();
      window.removeEventListener("scroll",place,true);
      window.removeEventListener("resize",redraw);
    }};
    refresh();
    redraw();
    return true;
  };
  return {capture, install, inspect, close, begin, step:(key, delta) => draft?.step(key, delta), save:() => draft?.save()};
})());
`;
