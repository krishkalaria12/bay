// Desktop globals installed by bay-script-engine. Import this file for types only.
export type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
/** Secret entries are null. Read a separately granted value through bay.secrets. */
export type Settings = Readonly<Record<string, string | boolean | null>>;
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

/** Standard padded Base64, including for text carried in binary stream chunks. */
type Base64 = string;
type Named = { name: string };
type Store = { scope?: "plugin" | "profile" };
type FilePath = { root: string; path: string };
type ProcessId = { id: number };
type TerminalSize = { cols: number; rows: number };
type Stream = { handle: number };
export type NetworkChunk = { pending: true } | { status: number; url: string } | { data: Base64; text?: boolean } | { done: true };
export type ProcessChunk = { stream: "stdout" | "stderr"; data: Base64 } | { exit: number | null } | null;
export type TimerEvent = { name: string; id: number };
export type FolderChoice = { name: string; granted: boolean };

export interface Resources {
  storage: {
    get(options: Store & { key: string }): Promise<Json>;
    set(options: Store & { key: string; value: Json }): Promise<true>;
    delete(options: Store & { key: string }): Promise<true>;
    version(options?: Store): Promise<number>;
    migrate(options: Store & { from: number; values: Record<string, Json> }): Promise<number>;
    rollback(options?: Store): Promise<number>;
    append(options: Store & { line: string }): Promise<true>;
    log(options?: Store): Promise<string>;
  };
  files: {
    /** Opens the chooser. Use onPicked for the user's decision. */
    pick(options: Named): Promise<true>;
    onPicked(handler: Handler<FolderChoice>): Disconnect;
    read(options: FilePath): Promise<Base64>;
    write(options: FilePath & { data: Base64 }): Promise<true>;
    watch(options: FilePath & { cursor?: string }): Promise<{ cursor: string; changed: boolean }>;
  };
  clipboard: {
    read(): Promise<string | null>;
    write(options: { text: string }): Promise<true>;
  };
  secrets: {
    get(options: Named): Promise<string | null>;
    set(options: Named & { value: string }): Promise<true>;
    delete(options: Named): Promise<true>;
  };
  network: {
    fetch(options: {
      url: string;
      method?: "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE";
      headers?: Record<string, string>;
      data?: Base64;
    }): Promise<Stream>;
    websocket(options: { url: string }): Promise<Stream>;
    tcp(options: { address: string }): Promise<Stream>;
    local(options: { path: string }): Promise<Stream>;
    read(options: Stream): Promise<NetworkChunk>;
    write(options: Stream & { data: Base64; text?: boolean }): Promise<true>;
    cancel(options: Stream): Promise<true>;
  };
  process: {
    spawn(options: { path: string; args?: string[]; pty?: TerminalSize }): Promise<ProcessId>;
    read(options: ProcessId): Promise<ProcessChunk>;
    write(options: ProcessId & { data: Base64 }): Promise<true>;
    closeStdin(options: ProcessId): Promise<true>;
    resize(options: ProcessId & TerminalSize): Promise<true>;
    kill(options: ProcessId): Promise<true>;
  };
  workers: {
    run(options: Named & { source: string; input?: Json }): Promise<Json>;
  };
  timers: {
    sleep(options: Named & { ms: number }): Promise<true>;
    set(options: Named & { ms: number }): Promise<number>;
    cancel(options: TimerEvent): Promise<boolean>;
    on(handler: Handler<TimerEvent>): Disconnect;
  };
}

export interface BayPlugin extends Resources {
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
