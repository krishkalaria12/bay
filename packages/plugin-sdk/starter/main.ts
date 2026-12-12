// Commands accept JSON from the CLI and can also run without input from the palette.
bay.commands.on("hello", async (args) => {
  const input = args && typeof args === "object" && !Array.isArray(args) ? args.input : null;
  const name = typeof input === "string" ? input : "Bay";
  const previous = await bay.storage.get({ key: "count" });
  const count = typeof previous === "number" ? previous + 1 : 1;
  await bay.storage.set({ key: "count", value: count });
  return { message: "Hello, " + name + "!", count };
});
