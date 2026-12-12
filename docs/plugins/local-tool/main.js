// A pipe stays open across turns. Read at most one bounded chunk per timer event.
let tool;
let timer;
let finishing = false;
const schedule = async () => {
  timer = await bay.timers.set({ name: "read", ms: 100 });
};

bay.timers.on(async ({ id }) => {
  if (!tool || id !== timer) return;
  timer = undefined;
  const chunk = await bay.process.read(tool);
  if (chunk && "exit" in chunk) {
    console.log("Exited", chunk.exit);
    tool = undefined;
    finishing = false;
    return;
  }
  if (chunk) console.log(chunk.stream, chunk.data);
  if (!chunk || finishing) await schedule();
});

bay.commands.on("start", async () => {
  if (tool) return;
  tool = await bay.process.spawn({ path: "/bin/cat" });
  await bay.process.write({ ...tool, data: "SGVsbG8K" }); // Hello
  await schedule();
});

bay.commands.on("finish", async () => {
  if (!tool || finishing) return;
  finishing = true;
  await bay.process.write({ ...tool, data: "QnllCg==" }); // Bye
  await bay.process.closeStdin(tool);
  if (!timer) await schedule();
});

bay.commands.on("cancel", async () => {
  if (!tool) return;
  await bay.process.kill(tool);
  tool = undefined;
  finishing = false;
  if (timer) await bay.timers.cancel({ name: "read", id: timer });
  timer = undefined;
  console.log("Cancelled");
});
