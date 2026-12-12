(function () {
  var __bay_modules = {
    "./main.tsx": function (module, _exports, __bay_require) {
      "use strict";
      var __bay_exports = module.exports;
      let next = 0;
      const tasks = [];
      const add = (label) => {
        const text = label.trim().slice(0, 100);
        if (text && tasks.length < 32)
          tasks.push({
            key: "task-" + ++next,
            label: text,
            done: false,
          });
      };
      add("Pick one priority");
      add("Clear the inbox");
      add("Plan a break");
      function Progress({ count }) {
        return /* @__PURE__ */ bay.ui.element("text", { color: "accent" }, count, " of ", tasks.length, " complete");
      }
      async function show() {
        const count = tasks.filter((task) => task.done).length;
        await bay.ui.mount({
          slot: "right",
          mode: "append",
          view: /* @__PURE__ */ bay.ui.element(
            "column",
            null,
            /* @__PURE__ */ bay.ui.element("markdown", null, "# Today"),
            /* @__PURE__ */ bay.ui.element(Progress, { count }),
            /* @__PURE__ */ bay.ui.element("input", {
              key: "draft-" + next,
              label: "New task",
              placeholder: "Press Enter to add a task",
              action: async (value) => {
                add(value);
                await show();
              },
            }),
            /* @__PURE__ */ bay.ui.element(
              "list",
              null,
              tasks.map((task) =>
                /* @__PURE__ */ bay.ui.element("toggle", {
                  key: task.key,
                  label: task.label,
                  checked: task.done,
                  action: async (checked) => {
                    task.done = checked;
                    await show();
                  },
                }),
              ),
            ),
            /* @__PURE__ */ bay.ui.element(
              "row",
              null,
              /* @__PURE__ */ bay.ui.element(
                "button",
                {
                  action: async () => {
                    tasks.splice(0, tasks.length, ...tasks.filter((task) => !task.done));
                    await show();
                  },
                },
                "Clear completed",
              ),
              /* @__PURE__ */ bay.ui.element("button", { action: hide }, "Close"),
            ),
          ),
        });
      }
      async function hide() {
        await bay.ui.unmount({ slot: "right" });
      }
      bay.commands.on("show", show);
      bay.commands.on("hide", hide);
    },
  };
  var __bay_cache = {};
  function __bay_require(id) {
    var cached = __bay_cache[id];
    if (cached) return cached.exports;
    var module = { exports: {} };
    __bay_cache[id] = module;
    __bay_modules[id](module, module.exports, __bay_require);
    return module.exports;
  }
  __bay_require("./main.tsx");
})();
