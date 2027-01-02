import vm from "node:vm";
import { JSDOM } from "jsdom";
import { withArgs } from "../src/args.ts";
import { READABILITY_SCRIPT } from "../src/article.ts";
import { OPEN_READER_SCRIPT, UPDATE_READER_SCRIPT } from "../src/reader.ts";

export const openReaderScript = (size = 19) => withArgs(`${READABILITY_SCRIPT}\n${OPEN_READER_SCRIPT}`, { variables: { "--bay-size": size + "px" } });
export const updateReaderScript = (size = 19) => withArgs(UPDATE_READER_SCRIPT, { variables: { "--bay-size": size + "px" } });

export function page(html: string, url: string, checkDisplay = false) {
  const dom = new JSDOM(html, { url, runScripts: "outside-only" });
  const { window } = dom;
  const jumps: Element[] = [];
  Object.defineProperties(window.Element.prototype, {
    getClientRects: {
      value() {
        return checkDisplay && this.style.display === "none" ? [] : [{}];
      },
    },
    scrollIntoView: {
      value() {
        jumps.push(this);
      },
    },
  });
  const run = (script: string) => JSON.parse(vm.runInContext(`JSON.stringify((() => { ${script} })())`, dom.getInternalVMContext()));
  return { window, jumps, run };
}
