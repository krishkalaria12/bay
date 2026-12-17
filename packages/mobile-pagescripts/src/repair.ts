/**
 * Android's engine only exposes native clearing for an entire profile. Run inside the main
 * frame's isolated world instead. Check the confirmed address again before changing any storage.
 * HttpOnly cookies stay private to the server. Never guess a parent cookie domain.
 */
export const CLEAR_SITE_DATA_SCRIPT = `
if (location.href !== args.url || !/^https?:$/.test(location.protocol)) return null;
const operations = [
  async () => localStorage.clear(),
  async () => sessionStorage.clear(),
  async () => {
    const names = document.cookie.split(";").map(pair => pair.split("=")[0].trim()).filter(Boolean);
    for (const name of names) {
      document.cookie = name + "=; Max-Age=0; Path=/";
      document.cookie = name + "=; Max-Age=0";
    }
    if (document.cookie) throw new Error();
  },
  async () => {
    if (!("caches" in window)) return;
    await Promise.all((await caches.keys()).map(key => caches.delete(key)));
  },
  async () => {
    if (!("serviceWorker" in navigator)) return;
    await Promise.all((await navigator.serviceWorker.getRegistrations()).map(registration => registration.unregister()));
  },
  async () => {
    if (!("indexedDB" in window)) return;
    await Promise.all((await indexedDB.databases()).map(({ name }) => new Promise((resolve, reject) => {
      const request = indexedDB.deleteDatabase(name);
      request.onsuccess = resolve;
      request.onerror = request.onblocked = reject;
    })));
  }
];
return (await Promise.allSettled(operations.map(operation => operation()))).every(result => result.status === "fulfilled");
`;
