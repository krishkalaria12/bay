// Desktop passes null and reads this synchronously during a sleep probe.
// Phone bridges receive changes only. Values, labels, filenames and URLs never leave the page.
// oxlint-disable-next-line no-unused-vars -- called by the host appended in reading.rs or activity.ts
function watchPageActivity(reportActivity) {
  if (typeof window.__bayActivity?.refresh === "function") {
    window.__bayActivity.refresh();
    return;
  }
  const mobile = typeof reportActivity === "function";
  const frame = mobile ? crypto.getRandomValues(new Uint32Array(4)).join("-") : null;
  let away = false;
  const edits = new WeakSet();
  const sent = new WeakSet();
  // A slow load can leave the page interactive before the host attaches. Compare
  // existing controls with their native reset values, including implicit defaults.
  // Contenteditable has no defaultValue, so preserve already populated editors.
  let probeForm = null;
  for (const field of document.querySelectorAll('select,input[type=range],input[type=color],[contenteditable]:not([contenteditable="false"])')) {
    if (field.hasAttribute("contenteditable")) {
      if (field.textContent.trim()) edits.add(field);
      continue;
    }
    if (field.tagName === "SELECT") {
      const options = field.options;
      if (field.multiple) {
        for (let i = 0; i < options.length; i++) {
          if (options[i].selected !== options[i].defaultSelected) {
            edits.add(field);
            break;
          }
        }
      } else {
        let initialIndex = -1;
        for (let i = 0; i < options.length; i++) {
          if (options[i].defaultSelected) initialIndex = i;
        }
        if (initialIndex < 0 && field.size <= 1) {
          for (let i = 0; i < options.length; i++) {
            const option = options[i];
            if (!option.disabled && !(option.parentElement?.tagName === "OPTGROUP" && option.parentElement.disabled)) {
              initialIndex = i;
              break;
            }
          }
        }
        if (field.selectedIndex !== initialIndex) edits.add(field);
      }
      continue;
    }
    if (field.type === "color" && !field.hasAttribute("alpha") && !field.hasAttribute("colorspace")) {
      const def = field.defaultValue || "#000000";
      if (/^#[0-9a-f]{6}$/i.test(def)) {
        if (field.value !== def.toLowerCase()) edits.add(field);
        continue;
      }
      // The browser decides which CSS colors it accepts and how they reset.
    }
    if (field.defaultValue && field.value === field.defaultValue) continue;
    probeForm ||= document.createElement("form");
    const initial = field.cloneNode(false);
    initial.removeAttribute("form");
    probeForm.append(initial);
    HTMLFormElement.prototype.reset.call(probeForm);
    const initialValue = initial.value;
    initial.remove();
    if (field.value !== initialValue) edits.add(field);
  }
  // The reading observer can arrive after the user has already interacted during a slow load.
  const entry = () => window.navigation?.currentEntry?.key || location.href;
  let touched;
  const interact = () => {
    touched = entry();
  };
  const reset = () => {
    touched = undefined;
  };
  for (const type of ["touchstart", "pointerdown", "wheel", "keydown"]) addEventListener(type, interact, { passive: true, capture: true });
  addEventListener("popstate", reset);
  addEventListener("pagehide", reset);
  let submitted = false;
  let last;
  const dirty = (field) => {
    if (sent.has(field) || field.disabled || field.readOnly) return false;
    if (field.isContentEditable || field.matches('[contenteditable]:not([contenteditable="false"])')) return edits.has(field);
    if (field.matches("select")) return edits.has(field) && Array.from(field.options).some((option) => option.selected !== option.defaultSelected);
    if (field.type === "range" || field.type === "color") return edits.has(field);
    if (field.type === "checkbox" || field.type === "radio") return field.checked !== field.defaultChecked;
    if (field.matches("input:is([type=hidden],[type=submit],[type=reset],[type=button],[type=image],[type=file])")) return false;
    return field.value !== field.defaultValue;
  };
  const read = () => {
    let draft = false;
    let transfer = false;
    let call = false;
    let pip = !!document.pictureInPictureElement;
    let playing = false;
    for (const field of document.querySelectorAll("input,textarea,select,[contenteditable]")) {
      if (field.type === "file" && field.files?.length) transfer = true;
      else if (dirty(field)) draft = true;
    }
    for (const media of document.querySelectorAll("audio,video")) {
      if (media.srcObject?.active) call = true;
      if (!media.paused && !media.ended && !media.muted && media.volume > 0) playing = true;
      if (media.webkitPresentationMode === "picture-in-picture") pip = true;
    }
    return { draft, transfer, call, pip, media: playing, submit: submitted };
  };
  const publish = (state, force = false) => {
    if (!force && last && Object.keys(state).every((key) => state[key] === last[key])) return;
    last = state;
    if (mobile) reportActivity({ type: "activity", frame, ...state });
  };
  // Desktop polls read() immediately before sleeping. Skip background scans on its busy pages.
  const refresh = () => {
    if (mobile && !away) publish(read(), true);
  };
  const update = () => {
    if (mobile && !away) publish(read());
  };
  window.__bayActivity = { read, refresh, interacted: () => touched === entry() };
  const change = (event) => {
    const field = event.target.closest?.("input,textarea,select,[contenteditable]");
    if (!field) return;
    sent.delete(field);
    edits.add(field);
    // Do not scan the document for every character of an existing draft.
    if (last?.draft && dirty(field) && event.type === "input") return;
    update();
  };
  for (const type of ["input", "change"]) document.addEventListener(type, change, true);
  document.addEventListener(
    "submit",
    (event) => {
      submitted = true;
      update();
      // Only a successful submit can release this form's draft. Keep any selected upload protected.
      queueMicrotask(() => {
        if (!event.defaultPrevented) {
          for (const field of event.target.elements || []) sent.add(field);
          for (const editor of event.target.querySelectorAll("[contenteditable]")) sent.add(editor);
        }
        update();
      });
    },
    true,
  );
  document.addEventListener(
    "reset",
    (event) =>
      queueMicrotask(() => {
        if (event.defaultPrevented) return;
        for (const field of event.target.elements || []) edits.delete(field);
        update();
      }),
    true,
  );
  if (!mobile) return;
  for (const type of [
    "DOMContentLoaded",
    "visibilitychange",
    "play",
    "playing",
    "volumechange",
    "pause",
    "loadedmetadata",
    "ended",
    "emptied",
    "enterpictureinpicture",
    "leavepictureinpicture",
    "webkitpresentationmodechanged",
  ]) {
    document.addEventListener(type, update, true);
  }
  addEventListener("pagehide", () => {
    away = true;
    publish({ draft: false, transfer: false, call: false, pip: false, media: false, submit: false }, true);
  });
  addEventListener("pageshow", () => {
    away = false;
    refresh();
  });
  refresh();
}
