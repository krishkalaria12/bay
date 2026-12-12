const answer = await Promise.resolve(6 * 7);
if (answer !== 42) throw new Error("Unexpected answer");
console.log("Answer", answer);
