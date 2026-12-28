export function signalState(target, signal = (to, sig) => process.kill(to, sig)) {
  try {
    signal(target, 0);
    return "running";
  } catch (error) {
    return error?.code === "EPERM" ? "unsignalable" : "gone";
  }
}

const validPid = (pid) => Number.isSafeInteger(pid) && pid > 0 && pid <= 0x7fffffff;

export const isAlive = (pid) => validPid(pid) && signalState(pid) !== "gone";
