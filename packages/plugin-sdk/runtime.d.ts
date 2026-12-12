// Desktop globals installed by bay-script-engine. Import this file for types only.
export type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
export type Settings = Readonly<Record<string, string | boolean>>;
type Disconnect = () => void;
type Handler<T> = (input: T) => Json | void | Promise<Json | void>;
type Orientation = "horizontal" | "vertical";

export interface BrowserSnapshot {
  window: { id: string; spaceId: string; activeTabId: string | null };
  profile: { id: string };
  spaces: { id: string; name: string }[];
  tabs: { id: string; spaceId: string; title: string; url: string; pinned: boolean }[];
  groups: { id: string; spaceId: string; name: string; tabIds: string[]; pinned: boolean }[];
  splits: { id: string; tabIds: string[]; orientation: Orientation; sizes: number[] }[];
}

export type Mutation = { windowId: string; profileId: string } & (
  | { action: "open"; url: string; background?: boolean }
  | { action: "navigate"; tabId: string; url: string }
  | { action: "activate" | "close"; tabId: string }
  | { action: "pin"; tabId: string; pinned: boolean }
  | { action: "move"; tabId: string; index: number }
  | { action: "moveToSpace"; tabId: string; spaceId: string }
  | { action: "group"; tabIds: string[]; name?: string }
  | { action: "ungroup"; groupId: string }
  | { action: "split"; tabIds: string[]; orientation: Orientation; sizes?: number[] }
  | { action: "unsplit"; splitId: string }
  | { action: "switchSpace"; spaceId: string }
  | { action: "createSpace" | "createProfile"; name: string }
  | { action: "renameSpace"; spaceId: string; name: string }
);

type Session = { tabId: string; session: string };
export interface Page {
  control(action: { action: "attach"; tabId: string }): Promise<{ session: string }>;
  control(action: Session & { action: "snapshot" }): Promise<{ url: string; title: string; text: string }>;
  control(action: Session & { action: "screenshot" }): Promise<{ mimeType: "image/jpeg"; data: string }>;
  control(action: Session & ({ action: "scroll"; deltaY: number } | { action: "click"; selector: string } | { action: "detach" })): Promise<true>;
}

export type Change = { name: "browser.changed"; cursor: string };

export interface BayPlugin {
  browser: {
    snapshot(): Promise<BrowserSnapshot>;
    mutate(action: Mutation): Promise<{ id: string }>;
  };
  page: Page;
  commands: { on(id: string, handler: Handler<Json>): Disconnect };
  events: {
    on(name: Change["name"], handler: Handler<Change>): Disconnect;
    since(cursor?: string): Promise<{ cursor: string; resync: boolean; events: Change[] }>;
  };
  hooks: { on(name: string, handler: Handler<Json>): Disconnect };
  tools: {
    register(name: string, handler: Handler<Json>): Disconnect;
    call(plugin: string, name: string, args?: Json): Promise<Json>;
  };
  settings: {
    get(): Promise<Settings>;
    onChange(handler: Handler<Settings>): Disconnect;
  };
  liveSources: { on(id: string, handler: Handler<Json>): Disconnect };
  views: { onSelect(id: string, handler: Handler<Json>): Disconnect };
  links: { decide(handler: Handler<Json>): Disconnect };
}

declare global {
  const bay: BayPlugin;
}
