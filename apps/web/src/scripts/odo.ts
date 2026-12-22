/** Roll an odometer (see components/Odo.astro) to a new value, rebuilding its columns when the shape changes. */
export function setOdo(el: HTMLElement, value: string) {
  if (el.dataset.odo === value) return;
  const chars = [...value];
  const shape = (v: string) => [...v].map((c) => (/\d/.test(c) ? "d" : c)).join("");
  if (shape(el.dataset.odo ?? "") !== shape(value)) {
    el.replaceChildren(
      ...chars.map((c, i) => {
        if (!/\d/.test(c)) {
          const s = document.createElement("span");
          s.setAttribute("aria-hidden", "true");
          s.textContent = c;
          return s;
        }
        const col = document.createElement("span");
        col.className = "odo__col";
        col.setAttribute("aria-hidden", "true");
        const reel = document.createElement("span");
        reel.className = "odo__reel";
        reel.style.setProperty("--i", String(i));
        reel.style.setProperty("--n", "0");
        for (let d = 0; d < 10; d++) {
          const n = document.createElement("span");
          n.textContent = String(d);
          reel.append(n);
        }
        col.append(reel);
        return col;
      }),
    );
    void el.offsetWidth;
  }
  const reels = el.querySelectorAll<HTMLElement>(".odo__reel");
  let r = 0;
  for (const c of chars) if (/\d/.test(c)) reels[r++]?.style.setProperty("--n", c);
  el.dataset.odo = value;
  el.setAttribute("aria-label", value);
}
