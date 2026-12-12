import type { NativeView } from "../../../packages/plugin-sdk/index";

type Task = { key: string; label: string; done: boolean };
let next = 0;
const tasks: Task[] = [];
const add = (label: string) => {
  const text = label.trim().slice(0, 100);
  if (text && tasks.length < 32) tasks.push({ key: "task-" + ++next, label: text, done: false });
};
add("Pick one priority");
add("Clear the inbox");
add("Plan a break");

function Progress({ count }: { count: number }): NativeView {
  return (
    <text color="accent">
      {count} of {tasks.length} complete
    </text>
  );
}

async function show() {
  const count = tasks.filter((task) => task.done).length;
  await bay.ui.mount({
    slot: "right",
    mode: "append",
    view: (
      <column>
        <markdown># Today</markdown>
        <Progress count={count} />
        <input
          key={"draft-" + next}
          label="New task"
          placeholder="Press Enter to add a task"
          action={async (value) => {
            add(value);
            await show();
          }}
        />
        <list>
          {tasks.map((task) => (
            <toggle
              key={task.key}
              label={task.label}
              checked={task.done}
              action={async (checked) => {
                task.done = checked;
                await show();
              }}
            />
          ))}
        </list>
        <row>
          <button
            action={async () => {
              tasks.splice(0, tasks.length, ...tasks.filter((task) => !task.done));
              await show();
            }}
          >
            Clear completed
          </button>
          <button action={hide}>Close</button>
        </row>
      </column>
    ),
  });
}
async function hide() {
  await bay.ui.unmount({ slot: "right" });
}
bay.commands.on("show", show);
bay.commands.on("hide", hide);
